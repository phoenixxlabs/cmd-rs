//! Offline checks for command dispatch, exit codes, missing providers and private session copies.
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

fn run(line: &str, bridge: bool) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cmd-rs"))
        .args(["/d", "/c", line])
        .env("CMDRS_BRIDGE", if bridge { "1" } else { "0" })
        .env("PATH", "")
        .env_remove("LOCALAPPDATA")
        .output()
        .unwrap()
}

#[test]
fn help_is_available_without_a_provider() {
    for cmd in ["update", "restartneeded", "battery", "sysinfo"] {
        let help = run(&format!("man {cmd}"), true);
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).contains(&format!("Usage: {cmd}")));
    }
}

#[test]
fn refuses_install_requests_and_disables_fallback_in_strict_mode() {
    assert_eq!(run("update --install", true).status.code(), Some(2));
    for invalid in ["update self --install", "update self --check extra", "update self --force"] {
        assert_eq!(run(invalid, true).status.code(), Some(2));
    }
    let strict = run("update --help", false);
    assert!(!strict.status.success());
    assert!(strict.stdout.is_empty());
}

#[test]
fn missing_providers_are_reported() {
    for source in ["apps", "store"] {
        let result = run(&format!("update {source}"), true);
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains("Incomplete checks"));
    }
}

/// A private folder under TEMP, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("cmd-rs {name} {}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// The executable under test. `extra` bytes make it a different build that still runs.
    fn build(&self, name: &str, extra: &[u8]) -> PathBuf {
        let mut image = fs::read(env!("CARGO_BIN_EXE_cmd-rs")).unwrap();
        image.extend(extra);
        fs::write(self.0.join(name), image).unwrap();
        self.0.join(name)
    }

    fn session(&self, exe: &Path) -> Command {
        let mut command = Command::new(exe);
        command.args(["/session", "/d", "/c"]).env("LOCALAPPDATA", &self.0);
        command
    }

    /// Starts and ends a session, and returns the folder its ComSpec points to.
    fn activate(&self, exe: &Path) -> PathBuf {
        let out = self.session(exe).arg("set ComSpec").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{out:?}");
        let shell = PathBuf::from(text.trim().split_once('=').unwrap().1);
        assert_eq!(fs::read(&shell).unwrap(), fs::read(exe).unwrap());
        shell.parent().unwrap().to_path_buf()
    }

    /// An older copy whose last activation was `days` ago.
    fn old_copy(&self, name: &str, days: u64) -> PathBuf {
        let dir = self.0.join(r"cmd-rs\sessions").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cmd.exe"), name).unwrap();
        fs::write(dir.join("CmdRs.targets"), name).unwrap();
        age(&dir, days);
        dir
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn age(dir: &Path, days: u64) {
    let marker = OpenOptions::new().write(true).create(true).truncate(false).open(dir.join("in-use")).unwrap();
    marker.set_modified(SystemTime::now() - Duration::from_secs(days * 86400)).unwrap();
}

#[test]
fn a_damaged_session_folder_is_repaired() {
    let tmp = Folder::new("repair");
    let exe = tmp.build("shell.exe", b"");
    let dir = tmp.activate(&exe);
    let targets = fs::read(dir.join("CmdRs.targets")).unwrap();
    for name in ["cmd.exe", "CmdRs.targets"] {
        fs::remove_file(dir.join(name)).unwrap();
        assert_eq!(tmp.activate(&exe), dir);
        fs::write(dir.join(name), b"zz").unwrap();
        assert_eq!(tmp.activate(&exe), dir);
        assert_eq!(fs::read(dir.join("CmdRs.targets")).unwrap(), targets);
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3, "only the two files and the marker");
}

#[test]
fn unused_session_copies_are_removed_and_nothing_else() {
    let tmp = Folder::new("tidy");
    let current = tmp.build("shell.exe", b"");
    let gone = [tmp.old_copy("1111111111111111", 30), tmp.old_copy(".stage-99", 30)];
    let recent = tmp.old_copy("2222222222222222", 3);
    let unrelated = [tmp.old_copy("notes", 30), tmp.old_copy("1111111111111111x", 30), tmp.old_copy("AAAAAAAAAAAAAAAA", 30)];
    let foreign = tmp.old_copy("3333333333333333", 30);
    fs::write(foreign.join("mine.txt"), b"keep").unwrap();
    // Left by a version that had no marker, so its last use is unknown.
    let unmarked = tmp.old_copy("4444444444444444", 0);
    fs::remove_file(unmarked.join("in-use")).unwrap();
    let outside = tmp.0.join("outside");
    fs::rename(tmp.old_copy("5555555555555555", 30), &outside).unwrap();
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
    let link = tmp.0.join(r"cmd-rs\sessions\5555555555555555");
    assert!(Command::new(&system).args(["/d", "/c", "mklink", "/j"]).args([&link, &outside]).output().unwrap().status.success());

    tmp.activate(&current);
    for dir in &gone {
        assert!(!dir.exists(), "{dir:?}");
    }
    for dir in unrelated.iter().chain([&recent, &unmarked, &outside]) {
        assert!(dir.join("cmd.exe").exists() && dir.join("CmdRs.targets").exists(), "{dir:?}");
    }
    assert_eq!(fs::read(foreign.join("mine.txt")).unwrap(), b"keep");
    fs::remove_dir(link).unwrap();
}

#[test]
fn a_session_copy_in_use_is_never_removed() {
    let tmp = Folder::new("in use");
    let (current, old) = (tmp.build("new.exe", b"new"), tmp.build("old.exe", b"old"));
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
    let wait = |command: &mut Command| command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();

    // The window is gone, but a program it started still has its ComSpec.
    let dir = tmp.activate(&old);
    let mut window = wait(tmp.session(&old).arg(&system).args(["/d", "/k", "echo ready"]));
    let mut ready = [0; 5];
    window.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
    let input = window.stdin.take();
    window.kill().unwrap();
    window.wait().unwrap();
    age(&dir, 30);
    tmp.activate(&current);
    assert!(dir.join("cmd.exe").exists() && dir.join("CmdRs.targets").exists());
    drop(input);
    let _ = window.stdout.take().unwrap().read_to_end(&mut Vec::new());

    // The copy itself runs, or an older version without a marker runs from its own file.
    for image in [dir.join("cmd.exe"), old.clone()] {
        let mut shell = wait(Command::new(image).args(["/d", "/k", "echo ready"]).env("LOCALAPPDATA", &tmp.0));
        shell.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
        age(&dir, 30);
        tmp.activate(&current);
        assert!(dir.join("cmd.exe").exists() && dir.join("CmdRs.targets").exists());
        shell.kill().unwrap();
        shell.wait().unwrap();
    }
    age(&dir, 30);
    tmp.activate(&current);
    assert!(!dir.exists());
}

#[test]
fn a_library_beside_the_executable_is_ignored() {
    let tmp = Folder::new("libraries");
    let exe = tmp.build("cmd-rs.exe", b"");
    for name in ["mpr.dll", "crypt32.dll", "bcrypt.dll", "advapi32.dll"] {
        fs::write(tmp.0.join(name), b"not a library").unwrap();
    }
    let out = Command::new(exe).arg("--cmd-rs-version").output().unwrap();
    assert!(out.status.success(), "{out:?}");
}
