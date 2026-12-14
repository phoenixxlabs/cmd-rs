//! Live rankings. Subscribe before walking, so writes during the first scan
//! are still delivered. No persistent index, elevated privileges or service.
use super::*;
use std::cell::UnsafeCell;
use std::collections::BTreeMap;
use std::ffi::{c_void, OsString};
use std::fs::{File, OpenOptions};
use std::io as sys;
use std::os::windows::{
    ffi::OsStringExt,
    fs::OpenOptionsExt,
    io::{AsRawHandle, RawHandle},
};
use std::path::Component;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    high: usize,
    offset: [u32; 2],
    event: usize,
}
#[link(name = "kernel32")]
extern "system" {
    fn ReadDirectoryChangesW(
        h: RawHandle,
        buf: *mut c_void,
        len: u32,
        tree: i32,
        filter: u32,
        returned: *mut u32,
        overlap: *mut Overlapped,
        callback: *mut c_void,
    ) -> i32;
    fn GetOverlappedResult(h: RawHandle, overlap: *mut Overlapped, bytes: *mut u32, wait: i32) -> i32;
    fn CancelIoEx(h: RawHandle, overlap: *mut Overlapped) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const RawHandle, all: i32, ms: u32) -> u32;
}

const WORDS: usize = 16384;
struct Subscription {
    root: PathBuf,
    dir: File,
    // Windows owns these two stable allocations until completion. One
    // outstanding request per handle lets us wait on the directory itself.
    overlap: Box<UnsafeCell<Overlapped>>,
    buffer: Box<UnsafeCell<[u32; WORDS]>>,
    pending: bool,
}
impl Subscription {
    fn same_root(&self) -> bool {
        use crate::win::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS};
        let identity = |f: &File| {
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            if unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) } == 0
                || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
                // Some filesystems assign ID zero to the drive root. The root
                // can't be renamed within the volume. Still compare its serial.
                || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0
                    && (self.root.parent().is_some() || info.dwVolumeSerialNumber == 0))
            {
                return None;
            }
            Some((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
        };
        let Ok(current) = OpenOptions::new().access_mode(1).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | 0x00200000).open(&self.root) else {
            return false;
        };
        identity(&current).is_some_and(|key| Some(key) == identity(&self.dir))
    }
    fn start(root: &Path) -> sys::Result<Self> {
        use crate::win::FILE_FLAG_BACKUP_SEMANTICS;
        let m = fs::symlink_metadata(root)?;
        if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(sys::Error::other("watching changes requires a directory that is not a reparse point"));
        }
        // LIST_DIRECTORY | SYNCHRONIZE so we can wait on the outstanding read.
        let dir = OpenOptions::new().access_mode(0x100001).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | 0x40000000 | 0x00200000).open(root)?;
        let mut sub = Self {
            root: root.to_owned(),
            dir,
            overlap: Box::new(UnsafeCell::new(Overlapped::default())),
            buffer: Box::new(UnsafeCell::new([0; WORDS])),
            pending: false,
        };
        sub.arm()?;
        Ok(sub)
    }
    fn arm(&mut self) -> sys::Result<()> {
        // Names, attributes, size and last write. Never subscribe to reads.
        let filter = 1 | 2 | 4 | 8 | 16;
        *self.overlap.get_mut() = Overlapped::default();
        if unsafe {
            ReadDirectoryChangesW(
                self.dir.as_raw_handle(),
                self.buffer.get().cast(),
                (WORDS * 4) as u32,
                1,
                filter,
                null_mut(),
                self.overlap.get(),
                null_mut(),
            )
        } == 0
        {
            return Err(sys::Error::last_os_error());
        }
        self.pending = true;
        Ok(())
    }
    fn poll(&mut self, changes: &mut Changes) -> sys::Result<bool> {
        let mut bytes = 0;
        let ok = unsafe { GetOverlappedResult(self.dir.as_raw_handle(), self.overlap.get(), &mut bytes, 0) };
        if ok == 0 {
            let error = sys::Error::last_os_error();
            match error.raw_os_error() {
                Some(996) => return Ok(true), // ERROR_IO_INCOMPLETE
                Some(1022) => bytes = 0,      // ERROR_NOTIFY_ENUM_DIR
                _ => return Err(error),
            }
        }
        self.pending = false;
        let valid = decode(self.buffer.get_mut(), bytes as usize, &self.root, changes).is_some();
        self.arm()?;
        Ok(valid)
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        if self.pending {
            // Cancellation is asynchronous. Drain it before freeing the buffer.
            unsafe {
                CancelIoEx(self.dir.as_raw_handle(), self.overlap.get());
                GetOverlappedResult(self.dir.as_raw_handle(), self.overlap.get(), &mut 0, 1);
            }
        }
    }
}

// true means a name appeared/disappeared, so its whole subtree may differ.
type Changes = BTreeMap<PathBuf, bool>;
fn decode(data: &[u32], mut bytes: usize, root: &Path, changes: &mut Changes) -> Option<()> {
    let mut words = data;
    loop {
        if bytes < 12 || bytes > words.len() * 4 {
            return None;
        }
        let next = words[0] as usize;
        let action = words[1];
        let len = words[2] as usize;
        if !(1..=5).contains(&action) || len == 0 || !len.is_multiple_of(2) || len > bytes - 12 {
            return None;
        }
        let name = unsafe { std::slice::from_raw_parts(words.as_ptr().add(3).cast::<u16>(), len / 2) };
        let path = PathBuf::from(OsString::from_wide(name));
        if path.as_os_str().is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        *changes.entry(root.join(path)).or_default() |= action != 3;
        if next == 0 {
            return Some(());
        }
        if next < 12 + len || next >= bytes || !next.is_multiple_of(4) {
            return None;
        }
        words = &words[next / 4..];
        bytes -= next;
    }
}

type Key = (Reverse<u64>, PathBuf);
struct Index {
    incomplete: bool,
    best: Ranked,
    // No unseen entry can outrank this key. If too many leaders disappear,
    // a new walk replenishes the reserve, including ties at the boundary.
    bound: Option<Key>,
}
impl Index {
    fn new(best: Ranked, limit: usize) -> Self {
        let bound = if best.len() == limit { best.last().cloned() } else { None };
        Self { best, bound, incomplete: false }
    }
    fn merge(&mut self, items: Ranked, limit: usize, needed: usize) -> bool {
        self.best.extend(items);
        if self.best.len() >= limit {
            while self.best.len() > limit {
                self.best.pop_last();
            }
            let last = self.best.last().unwrap();
            if self.bound.as_ref().is_none_or(|old| last < old) {
                self.bound = Some(last.clone())
            }
        }
        self.bound.as_ref().is_none_or(|bound| self.best.iter().nth(needed - 1).is_some_and(|key| key <= bound))
    }
}

fn update(index: &mut Index, changes: Changes, o: &Options, limit: usize) -> bool {
    let mut dirty = BTreeSet::new();
    let mut roots = Vec::new();
    let changed = State::default();
    changed.cutoff.store(o.min, Relaxed);
    for (path, structural) in changes {
        if interrupted() {
            return true;
        }
        if path.ancestors().skip(1).any(|p| dirty.contains(p)) {
            continue;
        }
        // Never follow a changed parent through a junction.
        let mut linked = false;
        for parent in path.ancestors().skip(1).take_while(|p| !o.roots.iter().any(|r| r == p)) {
            match fs::symlink_metadata(parent) {
                Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => (),
                _ => {
                    linked = true;
                    break;
                }
            }
        }
        if linked {
            continue;
        }
        match fs::symlink_metadata(&path) {
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => (),
            Ok(m) if m.is_dir() && !structural => continue,
            Ok(m) if m.is_file() => {
                // Invalidate old rows even when a write shrank every name below --min.
                changed.consider_path(o, m.file_attributes(), m.len(), None, path.clone(), |alias| {
                    dirty.insert(alias.to_owned());
                });
            }
            Ok(_) => roots.push(path.clone()),
            Err(e) if e.kind() == sys::ErrorKind::NotFound => (),
            Err(e) => changed.problem(&path, e),
        }
        dirty.insert(path);
    }
    index.incomplete |= changed.errors.load(Relaxed) != 0;
    if dirty.is_empty() {
        return index.merge(Ranked::new(), o.limit, limit);
    }
    index.best.retain(|(_, p)| !p.ancestors().any(|a| dirty.contains(a)));
    let mut fresh = changed.best.into_inner().unwrap();
    if !roots.is_empty() {
        let mut partial = o.clone();
        partial.roots = roots;
        partial.progress = false;
        partial.watch = false;
        partial.mft = false;
        let result = measure(&partial);
        // A file can disappear or become inaccessible between the notification
        // and the metadata read. Keep other changes and drop the stale entry.
        index.incomplete |= result.errors.load(Relaxed) != 0;
        fresh.extend(result.best.into_inner().unwrap());
    }
    index.merge(fresh, o.limit, limit)
}

fn collect(subs: &mut [Subscription], changes: &mut Changes) -> sys::Result<bool> {
    let mut valid = true;
    for sub in subs {
        valid &= sub.poll(changes)?;
    }
    Ok(valid && changes.len() <= 16384)
}

// One opt-in ranking per shell. Keep notifications armed between commands.
// No worker, persistent file or shared state survives outside this shell.
pub(crate) struct Cache {
    subs: Vec<Subscription>,
    index: Index,
    options: Options,
}

impl Cache {
    fn compatible(&self, o: &Options) -> bool {
        let old = &self.options;
        old.min == o.min
            && old.name == o.name
            && old.allocated == o.allocated
            && old.roots == o.roots
            && old.limit >= o.limit
            && self.subs.iter().all(Subscription::same_root)
    }

    fn refresh(&mut self, needed: usize, mut changes: Changes) -> bool {
        // First drain the outstanding read, then the changes that accumulated
        // while it awaited collection. Leave later writes for the next command
        // so a busy system drive can't force an endless series of full scans.
        for _ in 0..2 {
            if interrupted() || !matches!(collect(&mut self.subs, &mut changes), Ok(true)) {
                return false;
            }
        }
        if changes.is_empty() {
            return self.index.merge(Ranked::new(), self.options.limit, needed);
        }
        update(&mut self.index, changes, &self.options, needed)
    }
}

pub(super) fn reuse(slot: &mut Option<Cache>, o: Options) -> sys::Result<i32> {
    let start = Instant::now();
    let mut cache = slot.take();
    let hit = cache.as_mut().is_some_and(|c| c.compatible(&o) && c.refresh(o.limit, Changes::new()));
    if !hit && !interrupted() {
        drop(cache);
        let mut subs = match o.roots.iter().map(|p| Subscription::start(p)).collect::<sys::Result<Vec<_>>>() {
            Ok(subs) => subs,
            Err(e) => {
                if o.progress {
                    io::errln(&format!("largest: cannot monitor roots ({e}), taking a fresh snapshot"));
                }
                return Ok(super::snapshot(&o));
            }
        };
        let mut reserve = o.clone();
        reserve.preview_limit = o.limit.min(50);
        reserve.limit = (2 * o.limit).max(256);
        reserve.watch = true;
        let mut changes = Changes::new();
        let mut valid = true;
        let result = measure_with(&reserve, || {
            if valid {
                valid = matches!(collect(&mut subs, &mut changes), Ok(true));
            }
        });
        let incomplete = result.errors.load(Relaxed) != 0;
        let mut index = Index::new(result.best.into_inner().unwrap(), reserve.limit);
        index.incomplete = incomplete;
        let mut c = Cache { index, options: reserve, subs };
        if !valid || !c.refresh(o.limit, changes) {
            drop(c);
            if interrupted() {
                return Ok(fail("largest", "cancelled"));
            }
            if o.progress {
                io::errln("largest: changes exceeded the reserve, taking a fresh snapshot");
            }
            return Ok(super::snapshot(&o));
        }
        cache = Some(c);
    }
    if interrupted() {
        return Ok(fail("largest", "cancelled"));
    }
    let c = cache.as_ref().unwrap();
    if o.progress && hit {
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if o.session {
            io::write_bytes(io::stdout(), b"largest: refreshed\n");
        } else if view::style(&o) {
            io::errln(&format!("  \x1b[96mSession updated\x1b[0m  {ms:.2} ms"));
        } else {
            io::errln(&format!("largest: updated session ranking in {ms:.2} ms"));
        }
    }
    print_results(&c.index.best, &o, &mut Out::new());
    let incomplete = c.index.incomplete;
    *slot = cache;
    if incomplete && !o.session {
        view::warn(&o, "Some paths were skipped. Run a fresh scan to retry.");
    }
    Ok(i32::from(incomplete))
}

pub(super) fn run(mut o: Options) -> sys::Result<i32> {
    let mut subscriptions = Vec::new();
    for p in &o.roots {
        subscriptions.push(Subscription::start(p).map_err(|e| sys::Error::other(format!("{}: {e}", p.display())))?);
    }
    // Each handle has exactly one outstanding read. The handles stay alive
    // until subscriptions drop. Windows accepts at most 64 in one wait.
    let handles: Vec<_> = subscriptions.iter().map(|s| s.dir.as_raw_handle()).collect();
    // Keep extra entries so ordinary removals rarely need another full scan.
    let needed = o.limit;
    o.limit = (needed * 2).max(256);
    let mut previous = None;
    let mut out = Out::new();
    let mut warned = false;
    'rebuild: while !interrupted() {
        // Drain during long scans so the first write cannot fill the
        // notification buffer while millions of other files are enumerated.
        let mut changes = Changes::new();
        let mut valid = Ok(true);
        let result = measure_with(&o, || {
            if matches!(valid, Ok(true)) {
                valid = collect(&mut subscriptions, &mut changes);
            }
        });
        let mut synced = valid?;
        if interrupted() {
            break;
        }
        let incomplete = result.errors.load(Relaxed) != 0;
        let mut index = Index::new(result.best.into_inner().unwrap(), o.limit);
        index.incomplete = incomplete;
        if o.progress && previous.is_none() {
            io::errln("largest: watching for changes (Ctrl+C to stop)")
        }
        let mut publish = synced && changes.is_empty();
        loop {
            if interrupted() {
                break 'rebuild;
            }
            // Access-denied notifications can recur many times a second. Warn
            // once per watch, even across full refreshes or alternating paths.
            if index.incomplete && !warned {
                view::warn(&o, "Some paths were skipped. Watching accessible files.");
                warned = true;
            }
            if publish {
                let top: Ranked = index.best.iter().take(needed).cloned().collect();
                if previous.as_ref() != Some(&top) {
                    if previous.is_some() {
                        out.line("")
                    }
                    if top.is_empty() && !view::table(&o) {
                        out.line("(no matches)")
                    }
                    print_results(&top, &o, &mut out);
                    previous = Some(top);
                }
                if out.stop() {
                    break 'rebuild;
                }
                publish = false;
            }
            if synced && changes.is_empty() {
                if handles.len() <= 64 {
                    match unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, 100) } {
                        258 => continue, // timeout lets Ctrl+C end an idle watch
                        u32::MAX => return Err(sys::Error::last_os_error()),
                        _ => (),
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            synced &= collect(&mut subscriptions, &mut changes)?;
            if synced && changes.is_empty() {
                continue;
            }
            // A rename and the final size of a write can arrive in separate
            // completions. Merge the queued notifications before publishing.
            std::thread::sleep(Duration::from_millis(2));
            synced &= collect(&mut subscriptions, &mut changes)?;
            if !synced || !update(&mut index, std::mem::take(&mut changes), &o, needed) {
                if o.progress {
                    io::errln("largest: refreshing full ranking")
                }
                continue 'rebuild;
            }
            publish = true;
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lost_or_truncated_records_require_refresh() {
        let mut changes = Changes::new();
        let root = Path::new(r"C:\sample");
        assert!(decode(&[], 0, root, &mut changes).is_none());
        assert!(decode(&[0, 1, 6, 65], 16, root, &mut changes).is_none());
        assert!(decode(&[0, 1, 4, 0x002e002e], 16, root, &mut changes).is_none());
        assert!(decode(&[16, 4, 2, 65, 0, 5, 2, 66], 30, root, &mut changes).is_some());
        assert_eq!(changes.len(), 2);
        assert!(changes[&root.join("A")] && changes[&root.join("B")]);
    }
    #[test]
    fn exhausted_reserve_cannot_promote_unknown_ties() {
        let mut index = Index::new([(Reverse(50), "A".into()), (Reverse(50), "B".into())].into_iter().collect(), 2);
        index.best.pop_first();
        assert!(index.merge(Ranked::new(), 2, 1));
        index.best.clear();
        assert!(!index.merge([(Reverse(50), "D".into())].into_iter().collect(), 2, 1));
    }
}
