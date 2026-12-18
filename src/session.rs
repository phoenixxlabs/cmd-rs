//! Explicit process-tree activation. Ordinary children reuse the inherited
//! environment without staging another copy or touching persistent settings.
use crate::win::{get_env, set_env, CloseHandle, OpenProcess, QueryFullProcessImageNameW, SetHandleInformation, HANDLE_FLAG_INHERIT};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const TARGETS: &[u8] = include_bytes!("session.targets");
const REDIRECT: &str = "CMDRS_REDIRECT_SYSTEM_CMD";
const SHELL: &str = "cmd.exe";
const IMPORT: &str = "CmdRs.targets";
/// Empty file that every session holds open. Its time is the last activation.
const MARKER: &str = "in-use";
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);

#[link(name = "kernel32")]
extern "system" {
    fn K32EnumProcesses(ids: *mut u32, bytes: u32, used: *mut u32) -> i32;
}

pub enum Mode {
    Basic,
    Auto,
    Redirect,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("session") {
            Some(Self::Auto)
        } else if s.eq_ignore_ascii_case("session:basic") {
            Some(Self::Basic)
        } else if s.eq_ignore_ascii_case("session:redirect") {
            Some(Self::Redirect)
        } else {
            None
        }
    }
}

pub fn redirect_enabled() -> bool {
    get_env(REDIRECT).as_deref() == Some("1")
}

/// Only match the resolved system interpreter, never an arbitrary cmd.exe.
pub fn redirect_system_cmd(path: &str) -> bool {
    if !path.rsplit('\\').next().is_some_and(|s| s.eq_ignore_ascii_case("cmd.exe")) || !redirect_enabled() {
        return false;
    }
    let mut dir = [0u16; 261];
    let n = unsafe { crate::win::GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    n > 0
        && n < dir.len()
        && path.rsplit_once('\\').is_some_and(|(parent, _)| parent.eq_ignore_ascii_case(&String::from_utf16_lossy(&dir[..n])))
}

fn check_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_file() && fs::read(path)? == bytes {
        Ok(())
    } else {
        Err(io::Error::other(format!("unexpected contents at {}", path.display())))
    }
}

/// Write beside the target, then rename, so nobody can start a partial copy.
fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if check_file(path, bytes).is_ok() {
        return Ok(());
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        // Another session may have repaired it first and already be running it.
        if check_file(path, bytes).is_err() {
            return Err(io::Error::other(format!("cannot repair {}: {error}", path.display())));
        }
    }
    check_file(path, bytes)
}

// A junction is a link here, not a folder of ours.
fn own_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Create the folder if needed and mark it as used for as long as the handle lives.
fn hold(dir: &Path) -> io::Result<File> {
    let mut tries = 0;
    loop {
        let made = fs::create_dir(dir);
        if made.is_err() && dir.exists() && !own_dir(dir) {
            return Err(io::Error::other(format!("{} is not a plain folder", dir.display())));
        }
        // Share reading and writing with other sessions, but not deletion.
        match OpenOptions::new().write(true).create(true).truncate(false).share_mode(3).open(dir.join(MARKER)) {
            Ok(file) => {
                file.set_modified(SystemTime::now())?;
                return Ok(file);
            }
            // Another window may be removing this copy right now. Start over once it is done.
            Err(_) if tries < 40 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Whether a running program has exactly these contents, under any name. Versions
/// without a marker start their sessions from such an image.
fn running(image: &[u8]) -> bool {
    let mut ids = vec![0u32; 1024];
    let mut used = 0;
    loop {
        if unsafe { K32EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut used) } == 0 {
            return true; // unknown, so assume it is
        }
        if (used as usize) < ids.len() * 4 {
            break;
        }
        ids.resize(ids.len() * 2, 0);
    }
    ids[..used as usize / 4].iter().any(|&id| unsafe {
        let process = OpenProcess(0x1000, 0, id); // PROCESS_QUERY_LIMITED_INFORMATION
        if process == 0 {
            return false;
        }
        let mut path = vec![0u16; 32768];
        let mut n = path.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n) != 0;
        CloseHandle(process);
        let path = String::from_utf16_lossy(&path[..n as usize]);
        found && fs::metadata(&path).is_ok_and(|m| m.len() == image.len() as u64) && fs::read(&path).is_ok_and(|b| b == image)
    })
}

/// Remove one copy, unless it was used lately or anything still relies on it.
fn retire(dir: &Path) {
    let marker = dir.join(MARKER);
    // Without sharing this fails while a session, or a child that inherited its
    // handle, is alive. A folder from an older version gets its marker here and
    // is looked at again after the same time.
    let Ok(guard) = OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(&marker) else { return };
    let unused = guard.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= UNUSED);
    let shell = dir.join(SHELL);
    if !unused || fs::read(&shell).is_ok_and(|image| running(&image)) {
        return;
    }
    // Windows refuses to delete a running program. Then leave the rest alone too.
    if fs::remove_file(&shell).is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
        return;
    }
    let _ = fs::remove_file(dir.join(IMPORT));
    drop(guard);
    let _ = fs::remove_file(marker);
    let _ = fs::remove_dir(dir); // keeps a folder with files that are not ours
}

/// Only look at names this module creates, directly inside its own folder.
fn tidy(root: &Path, current: &Path) {
    let Some(entries) = own_dir(root).then(|| fs::read_dir(root).ok()).flatten() else { return };
    for dir in entries.flatten().map(|e| e.path()).filter(|p| p != current) {
        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        let copy = name.len() == 16 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        // Versions up to 0.2.5 could leave this behind when they were interrupted.
        let partial = name.strip_prefix(".stage-").is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        if (copy || partial) && own_dir(&dir) {
            retire(&dir);
        }
    }
}

fn stage(exe: &str) -> io::Result<PathBuf> {
    let local = get_env("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA is missing"))?;
    if !Path::new(&local).is_absolute() || local.contains(';') {
        return Err(io::Error::other("LOCALAPPDATA is not a usable PATH entry"));
    }
    let image = fs::read(exe)?;
    // This hash only chooses the directory. Check the complete bytes on reuse.
    let mut key = DefaultHasher::new();
    image.hash(&mut key);
    let root = Path::new(&local).join(r"cmd-rs\sessions");
    let dir = root.join(format!("{:016x}", key.finish()));
    fs::create_dir_all(&root)?;
    let marker = hold(&dir)?;
    publish(&dir.join(SHELL), &image)?;
    publish(&dir.join(IMPORT), TARGETS)?;
    // Children outlive this window, so they inherit the marker. It stays open
    // until the last of them exits.
    unsafe { SetHandleInformation(marker.as_raw_handle() as isize, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    std::mem::forget(marker);
    tidy(&root, &dir);
    Ok(dir)
}

fn assign(name: &str, value: &str) -> io::Result<()> {
    if !set_env(name, Some(value)) {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn activate(exe: &str, mode: Mode) -> io::Result<()> {
    let dir = stage(exe)?;
    let dir = dir.to_str().ok_or_else(|| io::Error::other("invalid session directory"))?;
    let old = get_env("PATH").unwrap_or_default();
    let mut path = dir.to_owned();
    for entry in old.split(';').filter(|s| !old.is_empty() && !s.eq_ignore_ascii_case(dir)) {
        path.push(';');
        path.push_str(entry);
    }
    assign("ComSpec", &format!(r"{dir}\cmd.exe"))?;
    assign("PATH", &path)?;
    let name = "CustomAfterMicrosoftCommonTargets";
    let targets = format!(r"{dir}\CmdRs.targets");
    if matches!(mode, Mode::Redirect) {
        assign(REDIRECT, "1")?;
    } else if get_env(REDIRECT).is_some() && !set_env(REDIRECT, None) {
        return Err(io::Error::last_os_error());
    }
    if !matches!(mode, Mode::Basic) {
        if get_env(name).is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case(&targets)) {
            crate::io::errln("cmd-rs: keeping the existing CustomAfterMicrosoftCommonTargets. MSBuild integration skipped.");
        } else {
            assign(name, &targets)?;
        }
    } else if get_env(name).is_some_and(|v| v.eq_ignore_ascii_case(&targets)) && !set_env(name, None) {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
