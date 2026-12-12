//! Offline checks for command dispatch, exit codes and missing providers.
use std::process::{Command, Output};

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
