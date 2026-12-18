//! Keep the top N while traversing. Workers never print or call the shell.
mod links;
#[cfg(target_arch = "x86_64")]
mod locality;
mod mft;
mod raw;
mod view;
mod walk;
mod watch;
use super::{fail, interrupted, io, size, split, to_windows, Out, Shell};
use crate::win::{w, GetDriveTypeW, GetLogicalDrives, FILE_ATTRIBUTE_REPARSE_POINT};
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use walk::Job;
pub(crate) use watch::Cache;
const FOLDER_TRASH: &str = ".explorer-trash";

#[derive(Clone)]
struct Options {
    plain: bool,
    reuse: bool,
    watch: bool,
    limit: usize,
    jobs: usize,
    min: u64,
    bytes: bool,
    allocated: bool,
    progress: bool,
    stream: bool,
    preview_limit: usize,
    session: bool,
    name: Option<String>,
    // None preserves the storage analyser's all-files traversal. Explorer
    // search passes an explicit visibility policy for both directory walkers.
    search_hidden: Option<bool>,
    mft: bool,
    raw: bool,
    roots: Vec<PathBuf>,
}

pub(super) fn wants_help(args: &[super::Arg]) -> bool {
    args.iter()
        .take_while(|a| a.quoted || a.text != "--")
        .enumerate()
        .any(|(i, a)| !a.quoted && (matches!(a.text.as_str(), "-h" | "-help" | "--help" | "/?") || (i == 0 && a.text == "help")))
}

fn defaults() -> Options {
    Options {
        plain: false,
        reuse: false,
        limit: 10,
        watch: false,
        jobs: std::thread::available_parallelism().map_or(4, usize::from).clamp(2, 32),
        min: 0,
        bytes: false,
        allocated: false,
        stream: false,
        preview_limit: 50,
        session: false,
        name: None,
        search_hidden: None,
        progress: io::is_console(io::stderr()) && io::is_console(io::stdout()),
        mft: false,
        raw: false,
        roots: vec![],
    }
}

fn options(tail: &str) -> Result<Options, String> {
    let mut o = defaults();
    let mut args = split(tail).into_iter().enumerate();
    let (mut all, mut flags) = (false, true);
    while let Some((i, token)) = args.next() {
        let arg = token.text;
        let option = if !flags || token.quoted {
            ""
        } else if i == 0 && arg == "all" {
            "--all"
        } else {
            &arg
        };
        match option {
            "--" => flags = false,
            "-all" | "--all" => all = true,
            "-plain" | "--plain" => o.plain = true,
            "-watch" | "--watch" => o.watch = true,
            "-reuse" | "--reuse" => o.reuse = true,
            "-mft" | "--mft" => o.mft = true,
            "-raw" | "--raw" => {
                o.mft = true;
                o.raw = true;
            }
            "-b" | "-bytes" | "--bytes" => o.bytes = true,
            "-allocated" | "--allocated" => o.allocated = true,
            "-progress" | "--progress" => o.progress = true,
            "-stream" | "--stream" => o.stream = true,
            "-session" | "--session" => o.session = true,
            "-quiet" | "--quiet" | "-q" => o.progress = false,
            "-n" | "-top" | "--top" => {
                o.limit = args
                    .next()
                    .and_then(|(_, v)| v.text.parse().ok())
                    .filter(|n| (1..=10000).contains(n))
                    .ok_or("expected a count from 1 to 10000")?
            }
            "-j" | "-threads" | "--threads" => {
                o.jobs =
                    args.next().and_then(|(_, v)| v.text.parse().ok()).filter(|n| (1..=32).contains(n)).ok_or("expected 1 to 32 threads")?
            }
            "-min" | "--min" => o.min = args.next().and_then(|(_, v)| size(&v.text)).ok_or("expected bytes or a size like 500M")?,
            a if a.starts_with('-') => return Err(format!("unknown option {a}. Try largest -h")),
            _ => {
                let mut p = to_windows(&arg);
                if p.len() == 2 && p.ends_with(':') {
                    p.push('\\');
                }
                if p.is_empty() {
                    return Err("empty path".into());
                }
                let p = std::path::absolute(&p).map_err(|e| e.to_string())?;
                if !o.roots.contains(&p) {
                    o.roots.push(p);
                }
            }
        }
    }
    if o.session && (!o.stream || io::is_console(io::stdin()) || io::is_console(io::stdout())) {
        return Err("--session requires --stream and redirected input and output".into());
    }
    if o.stream {
        if o.watch || o.reuse || o.mft || !o.bytes || !o.progress {
            return Err("use --stream with -b --progress for directory snapshots only".into());
        }
        o.name = std::env::var("CMDRS_LARGEST_NAME").ok().filter(|n| !n.is_empty()).map(|n| n.to_lowercase());
    }
    if o.reuse && (o.watch || o.mft) {
        return Err("use --reuse with directory scans only, without --watch, --mft or --raw".into());
    }
    if all {
        if !o.roots.is_empty() {
            return Err("use --all or explicit paths".into());
        }
        fixed_drives(&mut o)?;
    } else if o.roots.is_empty() {
        o.roots.push(std::env::current_dir().map_err(|e| e.to_string())?);
    }
    Ok(o)
}

fn fixed_drives(o: &mut Options) -> Result<(), String> {
    let mask = unsafe { GetLogicalDrives() };
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if mask & (1 << (letter - b'A')) != 0 && unsafe { GetDriveTypeW(w(&root).as_ptr()) } == 3 {
            o.roots.push(root.into());
        }
    }
    if o.roots.is_empty() {
        return Err("no fixed drives found".into());
    }
    Ok(())
}

// This interface takes OS arguments directly. Never pass them to the shell,
// expand variables or search PATH for a program named "largest".
fn scanner_options(args: &[std::ffi::OsString]) -> Result<Options, &'static str> {
    let mut o = Options { bytes: true, progress: true, stream: true, session: true, plain: true, ..defaults() };
    let mut args = args.iter();
    let mut all = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--root") => {
                let path = PathBuf::from(args.next().ok_or("missing root")?);
                if !path.is_absolute() || path.to_str().is_none_or(|s| s.contains(['\n', '\r', '\t'])) {
                    return Err("expected an absolute directory path");
                }
                if !o.roots.contains(&path) {
                    o.roots.push(path)
                }
            }
            Some("--all") => all = true,
            Some("--allocated") => o.allocated = true,
            Some("--file-search") if o.search_hidden.is_none() => {
                o.search_hidden = Some(match args.next().and_then(|v| v.to_str()) {
                    Some("visible") => false,
                    Some("hidden") => true,
                    _ => return Err("expected --file-search visible or hidden"),
                })
            }
            Some("--top") => {
                o.limit = args
                    .next()
                    .and_then(|n| n.to_str()?.parse().ok())
                    .filter(|n| (1..=10000).contains(n))
                    .ok_or("expected --top 1 to 10000")?
            }
            Some("--threads") => {
                o.jobs = args
                    .next()
                    .and_then(|n| n.to_str()?.parse().ok())
                    .filter(|n| (1..=32).contains(n))
                    .ok_or("expected --threads 1 to 32")?
            }
            Some("--min") => o.min = args.next().and_then(|n| size(n.to_str()?)).ok_or("invalid minimum size")?,
            _ => return Err("unknown scanner option"),
        }
    }
    if all {
        if !o.roots.is_empty() {
            return Err("use --all or --root");
        }
        fixed_drives(&mut o).map_err(|_| "no fixed drives found")?;
    } else if o.roots.is_empty() {
        o.roots.push(std::env::current_dir().map_err(|_| "unavailable working directory")?);
    }
    o.name = std::env::var("CMDRS_LARGEST_NAME").ok().filter(|n| !n.is_empty()).map(|n| n.to_lowercase());
    Ok(o)
}

pub(crate) fn scanner(args: &[std::ffi::OsString]) -> i32 {
    use crate::win::{GetFileType, FILE_TYPE_PIPE};
    if unsafe { GetFileType(io::stdin()) != FILE_TYPE_PIPE || GetFileType(io::stdout()) != FILE_TYPE_PIPE } {
        io::errln("cmd-rs scanner v1 requires piped input and output");
        return 2;
    }
    match scanner_options(args) {
        Ok(o) => {
            if !io::write_bytes(io::stdout(), b"cmd-rs scanner 1\n") {
                return 1;
            }
            session(o)
        }
        Err(e) => {
            io::errln(e);
            2
        }
    }
}

impl Options {
    fn skip(&self, attr: u32) -> bool {
        use crate::win::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_SYSTEM};
        if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
        self.search_hidden.is_some_and(|hidden| {
            attr & (FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_OFFLINE) != 0 || (!hidden && attr & FILE_ATTRIBUTE_HIDDEN != 0)
        })
    }

    fn skip_folder(&self, name: &std::ffi::OsStr) -> bool {
        self.search_hidden.is_some() && name.eq_ignore_ascii_case(FOLDER_TRASH)
    }

    fn matches(&self, path: &Path) -> bool {
        self.name.as_ref().is_none_or(|q| path.file_name().is_some_and(|s| s.to_string_lossy().to_lowercase().contains(q)))
    }
}

type Ranked = BTreeSet<(Reverse<u64>, PathBuf)>;

fn display_size(bytes: u64) -> String {
    for (shift, unit) in [(60, "EiB"), (50, "PiB"), (40, "TiB"), (30, "GiB"), (20, "MiB"), (10, "KiB")] {
        let scale = 1u64 << shift;
        if bytes >= scale {
            return format!("{:.2} {unit}", bytes as f64 / scale as f64);
        }
    }
    format!("{bytes} B")
}

#[derive(Default)]
struct State {
    best: Mutex<Ranked>,
    cutoff: AtomicU64,
    files: AtomicU64,
    dirs: AtomicU64,
    errors: AtomicU64,
    first: Mutex<Option<String>>,
}
impl State {
    // A directory entry normally has both sizes. Sparse and compressed
    // streams need an explicit query, as do fallback listings without allocation.
    fn consider(&self, o: &Options, attr: u32, logical: u64, allocated: Option<u64>, path: impl FnOnce() -> PathBuf) {
        let estimate = if o.allocated { allocated.filter(|_| attr & walk::SPECIAL == 0) } else { Some(logical) };
        if estimate.is_some_and(|n| n < self.cutoff.load(Relaxed)) {
            return;
        }
        self.consider_path(o, attr, logical, estimate, path(), |_| {});
    }
    fn consider_path(&self, o: &Options, attr: u32, logical: u64, estimate: Option<u64>, p: PathBuf, mut invalidate: impl FnMut(&Path)) {
        let mut aliases = Vec::new();
        let current = links::inspect(&p, o, |other| {
            invalidate(&other);
            if o.matches(&other) {
                aliases.push(other)
            }
        });
        let bytes = if o.allocated {
            match walk::allocated(&p, attr) {
                Ok(n) => n,
                Err(err) => match estimate {
                    Some(n) => n,
                    None => return self.problem(&p, err),
                },
            }
        } else {
            current.unwrap_or(logical)
        };
        if o.matches(&p) {
            self.offer(o.limit, bytes, || p);
        }
        for other in aliases {
            self.offer(o.limit, bytes, || other);
        }
    }
    fn problem(&self, p: &Path, e: std::io::Error) {
        if self.errors.fetch_add(1, Relaxed) == 0 {
            *self.first.lock().unwrap() = Some(format!("{}: {e}", p.display()));
        }
    }
    fn offer(&self, limit: usize, n: u64, path: impl FnOnce() -> PathBuf) {
        if n < self.cutoff.load(Relaxed) {
            return;
        }
        let mut best = self.best.lock().unwrap();
        let key = (Reverse(n), path());
        if best.len() == limit && best.last().is_some_and(|last| last <= &key) {
            return;
        }
        best.insert(key);
        if best.len() > limit {
            best.pop_last();
        }
        if best.len() == limit {
            let (Reverse(smallest), _) = best.last().unwrap();
            self.cutoff.store(*smallest, Relaxed);
        }
    }
    fn report(&self, o: &Options, start: Instant, done: bool) {
        if view::status(o, self, start, done) {
            return;
        }
        let status = if done { "finished in" } else { "scanning" };
        let mut msg = format!(
            "largest: {status} {:.2}s | {} files | {} folders | {} errors",
            start.elapsed().as_secs_f64(),
            self.files.load(Relaxed),
            self.dirs.load(Relaxed),
            self.errors.load(Relaxed)
        );
        if !done && o.stream {
            // Keep the lock off the pipe. Only the final snapshot goes to stdout.
            let leaders: Vec<_> = self.best.lock().unwrap().iter().take(o.limit.min(o.preview_limit)).cloned().collect();
            msg.push_str("\r\nlargest: preview");
            for (Reverse(n), path) in leaders {
                msg.push_str(&format!("\r\n{n}\t{}", path.display()));
            }
            msg.push_str("\r\nlargest: end preview");
        } else if !done {
            let leaders: Vec<_> = self.best.lock().unwrap().iter().take(3).cloned().collect();
            for (Reverse(n), path) in leaders {
                msg.push_str(&format!("\r\n  {}\t{}", display_size(n), path.display()));
            }
        }
        if o.session {
            msg.push('\n');
            io::write_bytes(io::stdout(), msg.as_bytes());
        } else {
            io::errln(&msg);
        }
    }
}

// An empty queue is final only when no worker is still discovering subfolders.
struct Queue {
    pending: Vec<Job>,
    active: usize,
}
struct Work {
    queue: Mutex<Queue>,
    ready: Condvar,
    spare: AtomicUsize,
}
impl Work {
    fn take(&self) -> Option<Job> {
        let mut q = self.queue.lock().unwrap();
        loop {
            if interrupted() {
                return None;
            }
            if let Some(p) = q.pending.pop() {
                q.active += 1;
                self.spare.store(q.pending.len(), Relaxed);
                return Some(p);
            }
            if q.active == 0 {
                return None;
            }
            q = self.ready.wait(q).unwrap();
        }
    }
    // Keep a depth-first stack per worker. Share siblings only when the
    // common queue runs low. The atomic is a hint, never a completion signal.
    fn share(&self, local: &mut Vec<Job>, jobs: usize) {
        if jobs == 1 || local.len() < 2 || self.spare.load(Relaxed) >= jobs {
            return;
        }
        let mut q = self.queue.lock().unwrap();
        if q.pending.len() >= jobs {
            return;
        }
        let n = (local.len() / 2).min(jobs);
        q.pending.extend(local.drain(local.len() - n..));
        self.spare.store(q.pending.len(), Relaxed);
        if n == 1 {
            self.ready.notify_one()
        } else {
            self.ready.notify_all()
        }
    }
    fn finish(&self) {
        let mut q = self.queue.lock().unwrap();
        q.active -= 1;
        if q.active == 0 {
            self.ready.notify_all()
        }
    }
}

fn worker(work: &Work, state: &State, o: &Options) {
    let mut local = Vec::new();
    let mut reader = walk::Reader::new();
    let (mut dirs, mut seen) = (0, 0);
    while let Some(first) = work.take() {
        local.push(first);
        while let Some(job) = local.pop() {
            if interrupted() {
                break;
            }
            if dirs == 128 {
                state.dirs.fetch_add(dirs, Relaxed);
                state.files.fetch_add(seen, Relaxed);
                (dirs, seen) = (0, 0);
            }
            dirs += 1;
            let before = local.len();
            if let Some(files) = reader.read(&job, &mut local, state, o) {
                seen += files;
                work.share(&mut local, o.jobs);
                continue;
            }
            local.truncate(before);
            let dir = job.path();
            match fs::read_dir(&dir) {
                Err(e) => state.problem(&dir, e),
                Ok(entries) => {
                    let mut files = 0;
                    for item in entries {
                        if interrupted() {
                            break;
                        }
                        let entry = match item {
                            Ok(v) => v,
                            Err(e) => {
                                state.problem(&dir, e);
                                break;
                            }
                        };
                        // On Windows DirEntry metadata comes from the directory listing.
                        let m = match entry.metadata() {
                            Ok(v) => v,
                            Err(e) => {
                                state.problem(&entry.path(), e);
                                continue;
                            }
                        };
                        if o.skip(m.file_attributes()) {
                            continue;
                        }
                        if m.is_dir() {
                            if o.search_hidden.is_none() || !o.skip_folder(&entry.file_name()) {
                                local.push(Job::root(entry.path()))
                            }
                        } else if m.is_file() {
                            files += 1;
                            state.consider(o, m.file_attributes(), m.len(), None, || entry.path());
                        }
                    }
                    seen += files;
                }
            }
            work.share(&mut local, o.jobs);
        }
        work.finish();
    }
    state.dirs.fetch_add(dirs, Relaxed);
    state.files.fetch_add(seen, Relaxed);
}

fn scan(o: &Options, state: &State) {
    let mut pending = Vec::new();
    for p in &o.roots {
        if interrupted() {
            return;
        }
        match fs::symlink_metadata(p) {
            Err(e) => state.problem(p, e),
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
                state.problem(p, std::io::Error::other("skipping reparse point"))
            }
            Ok(m) if m.is_file() => {
                state.files.fetch_add(1, Relaxed);
                state.consider(o, m.file_attributes(), m.len(), None, || p.clone());
            }
            Ok(_) if o.mft => {
                // Only commit a complete enumeration. A failed batch must not count twice.
                let previous = state.best.lock().unwrap().clone();
                let errors = state.errors.load(Relaxed);
                let before = (state.files.load(Relaxed), state.dirs.load(Relaxed), state.cutoff.load(Relaxed));
                match mft::scan(p, state, o) {
                    Ok(()) => {
                        if o.progress {
                            let mode =
                                if o.raw { "raw NTFS records (counts include metadata and count hard links once)" } else { "NTFS layout" };
                            io::errln(&format!("largest: used {mode} for {}", p.display()))
                        }
                    }
                    Err(reason) => {
                        *state.best.lock().unwrap() = previous;
                        state.files.store(before.0, Relaxed);
                        state.dirs.store(before.1, Relaxed);
                        state.cutoff.store(before.2, Relaxed);
                        state.errors.store(errors, Relaxed);
                        if errors == 0 {
                            *state.first.lock().unwrap() = None;
                        }
                        if o.progress {
                            io::errln(&format!("largest: {} using directory scan ({reason})", p.display()))
                        }
                        pending.push(Job::root(p.clone()));
                    }
                }
            }
            Ok(_) => pending.push(Job::root(p.clone())),
        }
    }
    if pending.is_empty() {
        return;
    }
    let work = Work { spare: AtomicUsize::new(pending.len()), queue: Mutex::new(Queue { pending, active: 0 }), ready: Condvar::new() };
    #[cfg(target_arch = "x86_64")]
    let mask = locality::preferred(o.jobs);
    let run = || {
        #[cfg(target_arch = "x86_64")]
        let _placement = locality::Placement::enter(mask);
        worker(&work, state, o);
    };
    std::thread::scope(|scope| {
        for _ in 1..o.jobs {
            if std::thread::Builder::new().spawn_scoped(scope, run).is_err() {
                break;
            }
        }
        run();
    });
}

fn measure(o: &Options) -> State {
    measure_with(o, || {})
}

fn measure_with(o: &Options, mut tick: impl FnMut()) -> State {
    let start = Instant::now();
    let state = State::default();
    state.cutoff.store(o.min, Relaxed);
    if !o.progress && !o.watch {
        scan(o, &state);
        return state;
    }
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let Ok(_handle) = std::thread::Builder::new().spawn_scoped(scope, {
            let state = &state;
            move || {
                scan(o, state);
                let _ = tx.send(());
            }
        }) else {
            scan(o, &state);
            return;
        };
        let mut last = start;
        let refresh =
            if o.stream || (o.progress && view::style(o) && !o.mft) { Duration::from_millis(300) } else { Duration::from_secs(2) };
        let interval = if o.watch { Duration::from_millis(50) } else { refresh };
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(interval) {
            tick();
            if o.progress && !interrupted() && last.elapsed() >= refresh {
                last = Instant::now();
                state.report(o, start, false)
            }
        }
    });
    if o.progress && interrupted() && view::style(o) {
        io::err("\r\x1b[2K");
    }
    if o.progress && !interrupted() {
        state.report(o, start, true)
    }
    state
}
fn print_results(best: &Ranked, o: &Options, out: &mut Out) {
    if o.session {
        // UTF-8 frames share one pipe so a preview can never overtake the final ranking.
        for (Reverse(n), path) in best.iter().take(o.limit) {
            out.bytes(format!("{n}\t{}\n", path.display()).as_bytes());
        }
        out.flush();
        return;
    }
    if view::table(o) {
        return view::results(best, o, out);
    }
    for (Reverse(n), path) in best.iter().take(o.limit) {
        let label = if o.bytes { n.to_string() } else { display_size(*n) };
        out.line(&format!("{label}\t{}", path.display()));
        if out.stop() {
            break;
        }
    }
    out.flush();
}
fn report_errors(state: &State, o: &Options) -> i32 {
    let n = state.errors.load(Relaxed);
    if n == 0 {
        return 0;
    }
    let label = if n == 1 { "error" } else { "errors" };
    if view::table(o) && io::is_console(io::stderr()) {
        view::warn(o, &format!("{n} {label}. Use --plain for the first error."));
    } else if let Some(first) = state.first.lock().unwrap().as_ref() {
        return fail("largest", &format!("incomplete scan ({n} {label}), first: {first}"));
    }
    1
}
pub fn run(shell: &mut Shell, cmd: &str, tail: &str) -> i32 {
    if matches!(tail.trim(), "--clear" | "-clear") {
        shell.largest_cache = None;
        return 0;
    }
    let o = match options(tail) {
        Ok(v) => v,
        Err(e) => return fail(cmd, &e),
    };
    if o.session {
        return session(o);
    }
    if o.reuse {
        return watch::reuse(&mut shell.largest_cache, o).unwrap_or_else(|e| fail(cmd, &e.to_string()));
    }
    if o.watch {
        return watch::run(o).unwrap_or_else(|e| fail(cmd, &e.to_string()));
    }
    snapshot(&o)
}
fn snapshot(o: &Options) -> i32 {
    let state = measure(o);
    if interrupted() {
        return fail("largest", "cancelled");
    }
    print_results(&state.best.lock().unwrap(), o, &mut Out::new());
    report_errors(&state, o)
}

// Local, pipe-only scanner. Neither paths nor file name queries are read as shell commands.
// EOF releases all watches. A new process is needed for a different scope or size mode.
fn session(o: Options) -> i32 {
    use std::io::Read;
    let mut cache = None;
    let mut input = std::io::stdin().lock();
    loop {
        let started = Instant::now();
        let code = if o.search_hidden.is_some() {
            // A hidden ancestor may have changed since the last request.
            // Evaluate the directory chain afresh instead of merging leaf deltas.
            snapshot(&o)
        } else {
            match watch::reuse(&mut cache, o.clone()) {
                Ok(code) => code,
                Err(_) => return 1,
            }
        };
        if !io::write_bytes(io::stdout(), format!("largest: done {code} {:.2}\n", started.elapsed().as_secs_f64() * 1000.).as_bytes()) {
            return code;
        }
        let mut request = [0];
        if input.read_exact(&mut request).is_err() {
            return 0;
        }
        match request[0] {
            b'r' => (),
            b'f' => cache = None,
            _ => return 0,
        }
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use crate::win::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_SYSTEM};
    #[test]
    fn file_search_is_explicit_and_does_not_change_storage_defaults() {
        let ordinary = defaults();
        assert!(!ordinary.skip(FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM));
        assert!(!ordinary.skip_folder(FOLDER_TRASH.as_ref()));
        let search = |value: &str| scanner_options(&["--file-search".into(), value.into()]);
        let visible = search("visible").unwrap();
        let hidden = search("hidden").unwrap();
        assert!(visible.skip(FILE_ATTRIBUTE_HIDDEN));
        assert!(!hidden.skip(FILE_ATTRIBUTE_HIDDEN));
        for opts in [visible, hidden] {
            assert!(!opts.skip(0));
            for flag in [FILE_ATTRIBUTE_SYSTEM, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_OFFLINE] {
                assert!(opts.skip(flag));
            }
            assert!(opts.skip_folder(".EXPLORER-trash".as_ref()));
            assert!(!opts.skip_folder("My documents".as_ref()));
        }
        assert!(search("other").is_err());
        assert!(scanner_options(&["--file-search".into()]).is_err());
    }
}
