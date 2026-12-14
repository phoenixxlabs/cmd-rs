//! Prompt checkpoints. Never persist executable command text, environment blocks or process handles.
use crate::{builtin, io, shell::Shell, unix, win::*};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

mod agent;
use agent::Resume;

const KEEP: usize = 12;
const RECENT: usize = 50;
const LIMIT: u64 = 256 * 1024;
const PREFIX: &str = "auto-";

#[repr(C)]
struct Blob {
    len: u32,
    data: *mut u8,
}

#[cfg_attr(target_arch = "x86", link(name = "crypt32", kind = "raw-dylib", import_name_type = "undecorated"))]
#[cfg_attr(not(target_arch = "x86"), link(name = "crypt32", kind = "raw-dylib"))]
extern "system" {
    fn CryptProtectData(
        input: *mut Blob,
        desc: *const u16,
        entropy: *mut Blob,
        reserved: *mut (),
        prompt: *mut (),
        flags: u32,
        output: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        input: *mut Blob,
        desc: *mut *mut u16,
        entropy: *mut Blob,
        reserved: *mut (),
        prompt: *mut (),
        flags: u32,
        output: *mut Blob,
    ) -> i32;
}

fn protect(mut bytes: Vec<u8>, encode: bool) -> Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() as u64 > LIMIT {
        return Err(Error::other("invalid checkpoint size"));
    }
    let mut input = Blob { len: bytes.len() as u32, data: bytes.as_mut_ptr() };
    let mut output = Blob { len: 0, data: null_mut() };
    // Current Windows user, CRYPTPROTECT_UI_FORBIDDEN. DPAPI owns the returned allocation.
    unsafe {
        let ok = if encode {
            CryptProtectData(&mut input, null_mut(), null_mut(), null_mut(), null_mut(), 1, &mut output)
        } else {
            CryptUnprotectData(&mut input, null_mut(), null_mut(), null_mut(), null_mut(), 1, &mut output)
        };
        if ok == 0 {
            return Err(Error::last_os_error());
        }
        let result = if !output.data.is_null() && (1..=LIMIT).contains(&(output.len as u64)) {
            Ok(std::slice::from_raw_parts(output.data, output.len as usize).to_vec())
        } else {
            Err(Error::other("invalid checkpoint data"))
        };
        LocalFree(output.data as isize);
        result
    }
}

pub fn valid_name(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\" && !path.chars().any(char::is_control)
}

fn local(path: &str) -> bool {
    drive_path(path) && unsafe { GetDriveTypeW(w(&path[..3]).as_ptr()) } == 3
}

// Identifiers are only hints into the history already loaded by this editor.
// Never create a new command from a checkpoint, even after history -c.
fn fingerprint(line: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    line.hash(&mut hash);
    hash.finish()
}

#[derive(Debug, Clone, PartialEq)]
struct Point {
    dir: String,
    previous: String,
    stack: Vec<String>,
    recent: Vec<u64>,
    agent: Option<Resume>,
}

impl Point {
    fn capture(sh: &Shell, recent: &[u64]) -> Result<Self> {
        let dir = cwd();
        if !local(&dir) || sh.dir_stack.iter().any(|(d, m)| m.is_some() || !local(d)) {
            return Err(Error::other("only local fixed-drive folders and stacks can be saved"));
        }
        let previous = sh.prev_dir.as_ref().filter(|d| local(d)).cloned().unwrap_or_default();
        let agent = sh.recovery.agent.as_ref().filter(|(cwd, _)| cwd.eq_ignore_ascii_case(&dir)).map(|(_, a)| a.clone());
        Ok(Self { dir, previous, stack: sh.dir_stack.iter().map(|(d, _)| d.clone()).collect(), recent: recent.to_vec(), agent })
    }

    fn encode(&self) -> Vec<u8> {
        let ids = self.recent.iter().map(u64::to_string).collect::<Vec<_>>().join(" ");
        let agent = self.agent.as_ref().map(Resume::encode).unwrap_or_default();
        format!("cmd-rs/2\n{agent}\n{}\n{}\n{}\n{}", self.dir, self.previous, ids, self.stack.join("\n")).into_bytes()
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let mut rows = std::str::from_utf8(data).ok()?.lines();
        let agent = match rows.next()? {
            "cmd-rs/1" => None,
            "cmd-rs/2" => Resume::decode(rows.next()?),
            _ => return None,
        };
        let dir = rows.next()?.to_owned();
        let previous = rows.next()?.to_owned();
        let recent = rows.next()?.split_whitespace().map(str::parse).collect::<std::result::Result<Vec<u64>, _>>().ok()?;
        let stack = rows.map(str::to_owned).collect::<Vec<_>>();
        if recent.len() > RECENT || !local(&dir) || (!previous.is_empty() && !drive_path(&previous)) || stack.iter().any(|p| !drive_path(p))
        {
            return None;
        }
        Some(Self { dir, previous, stack, recent, agent })
    }

    fn read(path: &Path) -> Result<Self> {
        let mut data = Vec::new();
        File::open(path)?.take(LIMIT + 1).read_to_end(&mut data)?;
        Self::decode(&protect(data, false)?).ok_or_else(|| Error::other("invalid checkpoint or unavailable drive"))
    }

    fn save(&self, path: &Path, replace: bool) -> Result<()> {
        let data = protect(self.encode(), true)?;
        let tmp = path.with_extension(format!("{}-{}.tmp", std::process::id(), unix::now_ft()));
        let mut file = File::create_new(&tmp)?;
        let result = (|| {
            file.write_all(&data)?;
            drop(file);
            if replace {
                fs::rename(&tmp, path)
            } else {
                // Windows MoveFileEx without REPLACE_EXISTING also rejects a concurrent save.
                use std::os::windows::ffi::OsStrExt;
                let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
                if unsafe { MoveFileExW(wide(&tmp).as_ptr(), wide(path).as_ptr(), 0) } == 0 {
                    return Err(Error::last_os_error());
                }
                Ok(())
            }
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    fn apply(self, sh: &mut Shell) -> Result<()> {
        if sh.dir_stack.iter().any(|(_, m)| m.is_some()) {
            return Err(Error::other("pop mapped drives before restoring"));
        }
        if !local(&self.dir) || !Path::new(&self.dir).is_dir() || builtin::do_cd(sh, &self.dir, true) != 0 {
            return Err(Error::other(format!("folder unavailable: {}", self.dir)));
        }
        let mut skipped = 0;
        let mut available = |d: &String| {
            let found = local(d) && Path::new(d).is_dir();
            skipped += usize::from(!found);
            found
        };
        sh.prev_dir = (!self.previous.is_empty()).then_some(self.previous).filter(&mut available);
        sh.dir_stack = self.stack.into_iter().filter(available).map(|d| (d, None)).collect();
        if skipped > 0 {
            io::errln(&format!("session: skipped {skipped} missing folder(s)"));
        }
        // Promote matching lines in memory only. Keep other windows' history intact.
        let mut ids: Vec<_> = sh.history.iter().map(|s| fingerprint(s)).collect();
        let mut lines = Vec::new();
        for id in self.recent.iter().rev() {
            if let Some(i) = ids.iter().rposition(|k| k == id) {
                ids.remove(i);
                lines.push(sh.history.remove(i));
            }
        }
        sh.history.extend(lines.into_iter().rev());
        sh.recovery.recent = self.recent;
        sh.recovery.agent = self.agent.map(|agent| (self.dir, agent));
        Ok(())
    }
}

#[derive(Default)]
pub struct Recovery {
    root: Option<PathBuf>,
    active: Option<(PathBuf, File)>,
    recent: Vec<u64>,
    undo: Option<Point>,
    agent: Option<(String, Resume)>,
    suggestion: String,
    private_line: bool,
    warned: bool,
}

struct Entry {
    id: String,
    path: PathBuf,
    time: u64,
}

fn closed(path: &Path) -> bool {
    // A delete-on-close handle is released even when a terminal kills the process.
    matches!(File::open(path.with_extension("live")), Err(e) if e.kind() == ErrorKind::NotFound)
}

fn entries(root: &Path) -> Result<Vec<Entry>> {
    let mut all = Vec::new();
    for item in fs::read_dir(root)? {
        let path = item?.path();
        let Some(id) =
            path.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("point-")).and_then(|s| s.strip_suffix(".crs"))
        else {
            continue;
        };
        if !valid_name(id)
            || id.strip_prefix(PREFIX).is_some_and(|s| s.len() != 8 || !s.bytes().all(|c| c.is_ascii_hexdigit()))
            || !closed(&path)
        {
            continue;
        }
        let Ok(meta) = path.symlink_metadata() else { continue };
        if meta.is_file() {
            all.push(Entry { id: id.to_string(), time: meta.last_write_time(), path });
        }
    }
    all.sort_by_key(|a| std::cmp::Reverse(a.time));
    Ok(all)
}

fn start(root: &Path) -> Result<(PathBuf, File)> {
    fs::create_dir_all(root)?;
    for offset in 0..16 {
        let id = (unix::now_ft() as u32 ^ std::process::id()).wrapping_add(offset);
        let path = root.join(format!("point-auto-{id:08x}.crs"));
        // FILE_FLAG_DELETE_ON_CLOSE, no sharing. No PID polling or stale lock on a crash.
        let marker =
            OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(0x04000000).open(path.with_extension("live"));
        let handle = match marker {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            other => other?,
        };
        if path.exists() {
            continue;
        }
        return Ok((path, handle));
    }
    Err(Error::other("cannot allocate a recovery slot"))
}

impl Recovery {
    pub fn init(&mut self) {
        if get_env("CMDRS_RECOVERY").as_deref() != Some("0") {
            self.root = get_env("LOCALAPPDATA").filter(|p| local(p)).map(|p| PathBuf::from(p).join("cmd-rs").join("recovery"));
        }
    }

    pub fn clear_history(&mut self) {
        self.recent.clear();
        self.undo = None;
        self.agent = None;
        self.suggestion.clear();
    }

    pub fn begin_line(&mut self, line: &str) {
        self.private_line = line.starts_with(' ');
        self.suggestion.clear();
    }

    pub fn suggestion(&self) -> &str {
        &self.suggestion
    }

    pub fn remember(&mut self, line: &str) {
        if self.root.is_none() || control(line) {
            return;
        }
        if self.recent.len() == RECENT {
            self.recent.remove(0);
        }
        self.recent.push(fingerprint(line));
    }
}

impl Drop for Recovery {
    fn drop(&mut self) {
        if let Some((path, guard)) = self.active.take() {
            // Rank normal exits by close time. A killed window retains its last prompt time.
            if let Ok(file) = OpenOptions::new().write(true).open(&path) {
                let _ = file.set_modified(std::time::SystemTime::now());
            }
            drop(guard);
            if let Some(root) = path.parent() {
                prune(root);
            }
        }
    }
}

fn prune(root: &Path) {
    if let Ok(items) = entries(root) {
        for item in items.into_iter().filter(|e| e.id.starts_with(PREFIX)).skip(KEEP) {
            let _ = fs::remove_file(item.path);
        }
    }
}

fn control(line: &str) -> bool {
    line.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("session") || s.eq_ignore_ascii_case("exit"))
}

// The terminal can disappear while the child owns the console. Save before
// waiting for it, including when this is the first command in a new tab.
pub fn before_launch(sh: &mut Shell, path: &str, tail: &str) {
    if sh.recovery.root.is_none() || sh.recovery.private_line || !sh.batch.is_empty() || !sh.interactive {
        return;
    }
    if let Some(agent) = Resume::detect(path, tail) {
        sh.recovery.agent = Some((cwd(), agent));
        persist(sh);
    }
}

pub fn checkpoint(sh: &mut Shell, line: &str) {
    if sh.recovery.root.is_none() || control(line) || sh.recovery.private_line {
        return;
    }
    if sh.recovery.agent.as_ref().is_some_and(|(dir, _)| !dir.eq_ignore_ascii_case(&cwd())) {
        sh.recovery.agent = None;
    }
    persist(sh);
}

fn persist(sh: &mut Shell) {
    let Ok(point) = Point::capture(sh, &sh.recovery.recent) else { return };
    let state = &mut sh.recovery;
    let result = (|| {
        if state.active.is_none() {
            state.active = Some(start(state.root.as_ref().unwrap())?);
            prune(state.root.as_ref().unwrap());
        }
        point.save(&state.active.as_ref().unwrap().0, true)
    })();
    if let Err(e) = result {
        if !state.warned {
            io::errln(&format!("session: automatic recovery unavailable ({e})"));
            state.warned = true;
        }
    }
}

fn restore(sh: &mut Shell, point: Point, label: &str) -> Result<()> {
    // Capture the pre-restore suggestions too, even in a fresh window.
    let start = sh.history.len().saturating_sub(RECENT);
    let recent: Vec<_> = sh.history[start..].iter().filter(|s| !control(s)).map(|s| fingerprint(s)).collect();
    let undo = Point::capture(sh, &recent)?;
    point.apply(sh)?;
    sh.recovery.undo = Some(undo);
    if sh.recovery.active.is_some() {
        persist(sh);
    }
    io::outln(&format!("Restored {label} in {}. No commands were run.", cwd()));
    if let Some((_, agent)) = &sh.recovery.agent {
        let command = agent.command();
        io::outln(&format!("{}: {command}  (Right to fill, Enter to run)", agent.label()));
        sh.recovery.suggestion = command;
    }
    Ok(())
}

fn run(sh: &mut Shell, args: &[String]) -> Result<()> {
    let invalid = || Error::new(ErrorKind::InvalidInput, "see man session for usage");
    if !sh.interactive || !sh.fancy || !sh.batch.is_empty() {
        return Err(Error::other("use the enhanced interactive prompt"));
    }
    let Some(root) = sh.recovery.root.clone() else {
        return Err(Error::other("recovery is disabled or local storage is unavailable"));
    };
    let action = args.first().map_or("list", String::as_str);
    let id = args.get(1);
    if args.len() > 2 || id.is_some_and(|s| !valid_name(s)) {
        return Err(invalid());
    }
    match action {
        "off" if id.is_none() => {
            if let Some((path, _)) = &sh.recovery.active {
                match fs::remove_file(path) {
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            sh.recovery = Recovery::default();
            io::outln("Session recovery off for this window. Command history is separate.");
        }
        "save" => {
            let name = id.filter(|s| !s.starts_with(PREFIX)).ok_or_else(invalid)?;
            let point = Point::capture(sh, &sh.recovery.recent)?;
            fs::create_dir_all(&root)?;
            let path = root.join(format!("point-{name}.crs"));
            if path.exists() {
                return Err(Error::other("name already saved; choose a new name or delete it first"));
            }
            point.save(&path, false)?;
            io::outln(&format!("Saved {name} in {}.", point.dir));
        }
        "list" if id.is_none() => {
            let all = if root.exists() { entries(&root)? } else { Vec::new() };
            let styled = crate::terminal::styled();
            let mut rows = Vec::new();
            if all.is_empty() {
                io::outln("No closed sessions or named saves yet. Try session save work.");
            } else if !styled {
                io::outln("Saved locally        Name            Folder");
            }
            for e in all {
                let stamp = unix::full_stamp(e.time);
                let dir = Point::read(&e.path).map_or_else(
                    |_| "[unavailable]".to_string(),
                    |p| match p.agent {
                        Some(agent) => format!("{}  [{}]", p.dir, agent.name()),
                        None => p.dir,
                    },
                );
                if styled {
                    rows.push(vec![stamp[..19].to_string(), e.id.to_string(), crate::terminal::safe(&dir)]);
                } else {
                    io::outln(&format!("{}  {:<14}  {dir}", &stamp[..19], e.id));
                }
            }
            if !rows.is_empty() {
                crate::terminal::Grid {
                    title: "Saved sessions",
                    labels: &["Saved locally", "Name", "Folder"],
                    numeric: &[],
                    accent: 1,
                    usage: None,
                }
                .render(&mut unix::Out::new(), &rows);
            }
        }
        "restore" => {
            if let Some(name) = id {
                let path = root.join(format!("point-{name}.crs"));
                if !closed(&path) {
                    return Err(Error::other("that window is still open"));
                }
                restore(sh, Point::read(&path)?, name)?;
            } else {
                let all = if root.exists() { entries(&root)? } else { Vec::new() };
                for e in all.into_iter().filter(|e| e.id.starts_with(PREFIX)) {
                    if let Ok(point) = Point::read(&e.path) {
                        if Path::new(&point.dir).is_dir() {
                            return restore(sh, point, &e.id);
                        }
                    }
                }
                return Err(Error::other("no restorable closed session; use session list"));
            }
        }
        "undo" if id.is_none() => {
            let point = sh.recovery.undo.clone().ok_or_else(|| Error::other("nothing to undo"))?;
            restore(sh, point, "previous location")?;
        }
        "delete" => {
            let name = id.ok_or_else(invalid)?;
            let path = root.join(format!("point-{name}.crs"));
            if !closed(&path) {
                return Err(Error::other("that window is still open"));
            }
            fs::remove_file(path)?;
            io::outln(&format!("Deleted {name}."));
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

pub fn command(sh: &mut Shell, _: &str, tail: &str) -> i32 {
    let args = unix::split(tail).into_iter().map(|a| a.text.to_ascii_lowercase()).collect::<Vec<_>>();
    match run(sh, &args) {
        Ok(()) => 0,
        Err(e) => {
            crate::terminal::diagnostic("session", &e.to_string());
            if e.kind() == ErrorKind::InvalidInput {
                2
            } else {
                1
            }
        }
    }
}
