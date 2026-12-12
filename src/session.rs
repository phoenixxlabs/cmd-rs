//! Explicit process-tree activation. Ordinary children reuse the inherited
//! environment without staging another copy or touching persistent settings.
use crate::win::{get_env, set_env};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};

const TARGETS: &[u8] = include_bytes!("session.targets");
const REDIRECT: &str = "CMDRS_REDIRECT_SYSTEM_CMD";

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
    if !path
        .rsplit('\\')
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("cmd.exe"))
        || !redirect_enabled()
    {
        return false;
    }
    let mut dir = [0u16; 261];
    let n = unsafe { crate::win::GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    n > 0
        && n < dir.len()
        && path.rsplit_once('\\').is_some_and(|(parent, _)| {
            parent.eq_ignore_ascii_case(&String::from_utf16_lossy(&dir[..n]))
        })
}

fn check_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_file() && fs::read(path)? == bytes {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "unexpected contents at {}",
            path.display()
        )))
    }
}

fn stage(exe: &str) -> io::Result<PathBuf> {
    let local =
        get_env("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA is missing"))?;
    if !Path::new(&local).is_absolute() || local.contains(';') {
        return Err(io::Error::other("LOCALAPPDATA is not a usable PATH entry"));
    }
    let image = fs::read(exe)?;
    // This hash only chooses the directory. Check the complete bytes on reuse.
    let mut key = DefaultHasher::new();
    image.hash(&mut key);
    let root = Path::new(&local).join(r"cmd-rs\sessions");
    let dir = root.join(format!("{:016x}", key.finish()));
    if !dir.exists() {
        fs::create_dir_all(&root)?;
        let staging = root.join(format!(".stage-{}", std::process::id()));
        fs::create_dir(&staging)?;
        let result = (|| {
            fs::write(staging.join("cmd.exe"), &image)?;
            fs::write(staging.join("CmdRs.targets"), TARGETS)?;
            match fs::rename(&staging, &dir) {
                Err(_) if dir.is_dir() => Ok(()), // another session published first
                other => other,
            }
        })();
        if staging.exists() {
            let _ = fs::remove_file(staging.join("cmd.exe"));
            let _ = fs::remove_file(staging.join("CmdRs.targets"));
            let _ = fs::remove_dir(&staging);
        }
        result?;
    }
    check_file(&dir.join("cmd.exe"), &image)?;
    check_file(&dir.join("CmdRs.targets"), TARGETS)?;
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
    let dir = dir
        .to_str()
        .ok_or_else(|| io::Error::other("invalid session directory"))?;
    let old = get_env("PATH").unwrap_or_default();
    let mut path = dir.to_owned();
    for entry in old
        .split(';')
        .filter(|s| !old.is_empty() && !s.eq_ignore_ascii_case(dir))
    {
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
    } else if get_env(name).is_some_and(|v| v.eq_ignore_ascii_case(&targets))
        && !set_env(name, None)
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
