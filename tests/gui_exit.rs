//! A GUI child stands in for an installer, without running setup or using the registry.
#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::process::Command;

#[test]
fn gui_child() {
    if std::env::var_os("CMDRS_GUI_TRIAL").is_some() {
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::process::exit(37);
    }
}

#[test]
fn startup_commands_observe_gui_exit_status() {
    let exe = std::env::current_exe().unwrap();
    let child = format!("{} --exact gui_child", exe.file_name().unwrap().to_str().unwrap());
    for (switch, line, code) in [
        ("/c", child.clone(), 37),
        ("/c", format!("call {child}"), 37),
        ("/c", format!("{child} && exit 9"), 37),
        ("/c", format!("{child} || exit 19"), 19),
        ("/k", format!("{child} & exit !errorlevel!"), 37),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_cmd-rs"))
            .current_dir(exe.parent().unwrap())
            .env("CMDRS_GUI_TRIAL", "1")
            .env_remove("NoDefaultCurrentDirectoryInExePath") // the child is named without its folder
            .args(["/d", "/v:on", switch])
            .raw_arg(&line)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(code), "{switch} {line}: {result:?}");
    }
}
