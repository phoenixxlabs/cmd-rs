//! The Ember desktop's routing, with copies of cmd-rs standing in for the companions: `notepad` goes to
//! the companion at the prompt and with /C, and everywhere else, or without one, to what Windows has.

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Suite {
    root: PathBuf,
    work: PathBuf,
}

impl Suite {
    fn new(name: &str) -> Suite {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ember-{name}"));
        let _ = fs::remove_dir_all(&root);
        let (work, suite) = (root.join("work"), root.join("suite"));
        fs::create_dir_all(work.join("notes")).unwrap();
        fs::create_dir_all(&suite).unwrap();
        for exe in ["notepad-rs.exe", "explorer-rs.exe", "EmberSettings.exe", "cmd-rs.exe"] {
            fs::copy(env!("CARGO_BIN_EXE_cmd-rs"), suite.join(exe)).unwrap();
        }
        // says which program runs it: the folder of the shell's own file
        fs::write(work.join("who.bat"), "@echo from %__APPDIR__%\r\n").unwrap();
        fs::write(work.join("notepad.bat"), "@echo windows notepad\r\n").unwrap();
        fs::write(work.join("script.bat"), "@call notepad /d /c who.bat\r\n").unwrap();
        fs::write(work.join("pipe.bat"), "@for /f \"delims=\" %%i in ('notepad /d /c who.bat') do @echo loop %%i\r\n").unwrap();
        Suite { root, work }
    }

    fn run(&self, line: &str, env: &[(&str, &str)], companions: bool) -> String {
        let suite = self.root.join("suite");
        let windows = std::env::var("SystemRoot").unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_cmd-rs"));
        c.raw_arg(format!("/d /c {line}")).current_dir(&self.work).stdin(Stdio::null());
        for key in ["CMDRS_BRIDGE", "NoDefaultCurrentDirectoryInExePath", "CMDRS_SESSION"] {
            c.env_remove(key);
        }
        c.env("PATH", format!("{windows}\\System32")).env("PATHEXT", ".COM;.EXE;.BAT;.CMD");
        c.env("ComSpec", format!("{windows}\\System32\\cmd.exe")).env("EMBER_SUITE", "1");
        for (key, exe) in [
            ("EMBER_NOTEPAD_RS", "notepad-rs.exe"),
            ("DESKTOP_RS_FILE_MANAGER", "explorer-rs.exe"),
            ("EMBER_SETTINGS", "EmberSettings.exe"),
            ("EMBER_CMD_RS", "cmd-rs.exe"),
        ] {
            let path = if companions { suite.join(exe) } else { self.root.join("gone").join(exe) };
            c.env(key, path);
        }
        c.envs(env.iter().copied());
        let out = c.output().unwrap();
        String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).replace(&format!("{}\\", suite.display()), "SUITE").trim().to_string()
    }
}

impl Drop for Suite {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn companions_answer_at_the_prompt_only() {
    let s = Suite::new("route");
    assert_eq!(s.run("notepad /d /c who.bat", &[], true), "from SUITE");
    assert_eq!(s.run("notepad-rs /d /c who.bat", &[], true), "from SUITE");
    // a batch file, and the shells it starts, get what Windows has
    assert_eq!(s.run("script.bat", &[], true), "windows notepad");
    assert_eq!(s.run("pipe.bat", &[], true), "loop windows notepad");
    assert_eq!(s.run("script.bat", &[("CMDRS_BRIDGE", "2")], true), "from SUITE");
    // so does a shell that stands in for cmd.exe
    assert_eq!(s.run("notepad /d /c who.bat", &[("CMDRS_BRIDGE", "0")], true), "windows notepad");
    assert_eq!(s.run("notepad /d /c who.bat", &[("ComSpec", env!("CARGO_BIN_EXE_cmd-rs"))], true), "windows notepad");
    assert_eq!(s.run("notepad /d /c who.bat", &[("EMBER_SUITE", "0")], true), "windows notepad");
}

#[test]
fn a_missing_companion_leaves_the_name_to_windows() {
    let s = Suite::new("missing");
    assert_eq!(s.run("notepad", &[], false), "windows notepad");
    assert!(s.run("cmd /d /c ver", &[], false).starts_with("Microsoft Windows"));
    assert!(s.run("notepad-rs", &[], false).contains("is not recognized"));
}

#[test]
fn the_suites_own_names_come_after_the_users_programs() {
    let s = Suite::new("names");
    assert_eq!(s.run("settings /d /c who.bat", &[], true), "from SUITE");
    fs::write(s.work.join("settings.bat"), "@echo my settings\r\n").unwrap();
    assert_eq!(s.run("settings", &[], true), "my settings");
    // START: a program on PATH, not the folder of the same name beside it
    fs::create_dir(s.work.join("whoami")).unwrap();
    assert!(s.run("start /b /wait whoami", &[], true).contains('\\'));
}
