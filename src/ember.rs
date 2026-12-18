//! Optional routing for consoles created by the Ember desktop. Never search a
//! working directory or PATH for a companion. Explicit executable paths keep
//! their normal command-interpreter semantics. `Shell::ember` decides where it
//! applies: not in batch files or compatibility mode. A companion that is not
//! there leaves the name to Windows.
use std::{
    env,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum App {
    Editor,
    Files,
    Settings,
    Terminal,
    Command,
}

pub(crate) fn enabled() -> bool {
    env::var_os("EMBER_SUITE").is_some_and(|v| v == "1")
}

pub(crate) fn settings_uri(name: &str) -> bool {
    name.get(..12).is_some_and(|s| s.eq_ignore_ascii_case("ms-settings:"))
        && name.len() <= 96
        && name[12..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) fn alias(name: &str) -> Option<App> {
    Some(match name.to_ascii_lowercase().as_str() {
        "notepad" | "notepad.exe" | "notepad-rs" | "notepad-rs.exe" => App::Editor,
        "explorer" | "explorer.exe" | "explorer-rs" | "explorer-rs.exe" => App::Files,
        "settings" | "embersettings" | "embersettings.exe" | "control" | "control.exe" => App::Settings,
        "wt" | "wt.exe" | "wt-rs" | "wt-rs.exe" => App::Terminal,
        "cmd" | "cmd.exe" | "cmd-rs" | "cmd-rs.exe" => App::Command,
        _ => return None,
    })
}

/// Is this the name of a Windows program, which the companion takes the place of? The suite's own names
/// (`settings`, `wt-rs`) come after anything of that name on PATH, such as a settings.bat.
pub(crate) fn stands_in(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.strip_suffix(".exe").unwrap_or(&name), "notepad" | "explorer" | "control" | "wt" | "cmd")
}

impl App {
    pub(crate) fn path(self) -> Option<String> {
        let (key, name) = match self {
            Self::Editor => ("EMBER_NOTEPAD_RS", "notepad-rs.exe"),
            Self::Files => ("DESKTOP_RS_FILE_MANAGER", "explorer-rs.exe"),
            Self::Settings => ("EMBER_SETTINGS", "EmberSettings.exe"),
            Self::Terminal => ("EMBER_WT_RS", "wt.exe"),
            Self::Command => ("EMBER_CMD_RS", "cmd-rs.exe"),
        };
        let p = env::var_os(key).map(PathBuf::from)?;
        if !p.is_absolute() || !p.file_name()?.eq_ignore_ascii_case(name) || !p.is_file() {
            return None;
        }
        p.to_str().map(str::to_owned)
    }
}

fn text_group(path: &Path) -> Option<&'static str> {
    // Keep the data-only subset of the Ember profile's file groups. Script,
    // executable and PATHEXT command resolution stays with the interpreter.
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
    Some(match ext.to_ascii_lowercase().as_str() {
        "txt" => "DefaultText",
        "md" | "markdown" => "DefaultMarkdown",
        "log" => "DefaultLogs",
        "csv" | "tsv" => "DefaultTables",
        "ini" | "cfg" | "conf" | "toml" | "yaml" | "yml" | "env" | "gitignore" => "DefaultConfig",
        "json" | "jsonl" | "xml" => "DefaultData",
        "rs" | "c" | "h" | "cpp" | "hpp" | "css" | "java" | "cs" | "sql" => "DefaultSource",
        "" => match path.file_name()?.to_str()?.to_ascii_lowercase().as_str() {
            "readme" | "license" => "DefaultText",
            "makefile" => "DefaultSource",
            ".gitignore" | ".env" => "DefaultConfig",
            _ => return None,
        },
        _ => return None,
    })
}

fn media(path: &Path) -> bool {
    let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg"
            | "jpeg"
            | "jfif"
            | "png"
            | "bmp"
            | "webp"
            | "gif"
            | "ico"
            | "tiff"
            | "tif"
            | "ppm"
            | "pgm"
            | "qoi"
            | "pdf"
            | "zip"
            | "mp4"
            | "m4v"
            | "mov"
    )
}

// cmd-rs has no external dependencies. Read the bounded editor choices at
// the time of the request, so a running terminal picks up a later change.
fn read_preview(mut input: impl std::io::Read, group: &str) -> bool {
    use std::io::Read;
    let mut profile = String::new();
    if input.by_ref().take(4097).read_to_string(&mut profile).is_err() || profile.len() > 4096 {
        return false;
    }
    let mut lines = profile.lines();
    if lines.next() != Some("ember-shell-v1") {
        return false;
    }
    let mut value = None;
    let mut selected = None;
    for line in lines {
        let Some((key, v)) = line.split_once('=') else {
            return false;
        };
        if key == "TextEditor" && (!matches!(v, "0" | "1") || value.replace(v).is_some()) {
            return false;
        }
        if key == group && (!matches!(v, "0" | "1" | "2") || selected.replace(v).is_some()) {
            return false;
        }
    }
    match selected {
        Some("1") => true,
        None | Some("0") => value == Some("0"),
        _ => false,
    }
}
fn prefer_preview(group: &str) -> bool {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .and_then(|p| std::fs::File::open(p.join(r"EmberDesktop\shell.conf")).ok())
        .is_some_and(|f| read_preview(f, group))
}

/// START can accept a directory or document. Return a single data argument;
/// never reinterpret its contents as command syntax or redirect batch files.
pub(crate) fn document(name: &str, dir: Option<&str>) -> Option<(App, String)> {
    if !enabled() || name.contains('"') {
        return None;
    }
    let mut path = match dir {
        Some(dir) => Path::new(dir).join(name),
        None => PathBuf::from(name),
    };
    path = std::path::absolute(path).ok()?;
    let (program, preview) = if path.is_dir() {
        (App::Files, false)
    } else if path.is_file() {
        if media(&path) || prefer_preview(text_group(&path)?) {
            (App::Files, true)
        } else {
            (App::Editor, false)
        }
    } else {
        return None;
    };
    let mut argument = path.to_str()?.to_owned();
    // Double trailing backslashes that would escape the closing quote in argv.
    let slashes = argument.chars().rev().take_while(|c| *c == '\\').count();
    argument.push_str(&"\\".repeat(slashes));
    let flag = if preview { "--preview " } else { "" };
    Some((program, format!("{flag}\"{argument}\"")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_selects_preview_without_command_substitution() {
        assert!(read_preview(&b"ember-shell-v1\r\nMotion=0\r\nTextEditor=0\r\n"[..], "DefaultText"));
        for s in [
            "other\nTextEditor=0",
            "ember-shell-v1\nTextEditor=0\nTextEditor=1",
            "ember-shell-v1\nTextEditor=0;calc",
            "ember-shell-v1\nTextEditor=1",
        ] {
            assert!(!read_preview(s.as_bytes(), "DefaultText"));
        }
        let huge = format!("ember-shell-v1\nTextEditor=0\nOther={}", "0".repeat(4096));
        assert!(!read_preview(huge.as_bytes(), "DefaultText"));
        assert!(media(Path::new("A & B.PDF")));
        assert!(!media(Path::new("a.pdf.exe")));
    }
    #[test]
    fn document_groups_override_only_matching_file_types() {
        let profile = b"ember-shell-v1\nTextEditor=1\nDefaultLogs=1\nDefaultMarkdown=2";
        assert!(read_preview(&profile[..], "DefaultLogs"));
        assert!(!read_preview(&profile[..], "DefaultMarkdown"));
        assert!(!read_preview(&profile[..], "DefaultText"));
        let other = b"ember-shell-v1\nTextEditor=0\nDefaultLogs=2\nDefaultText=0";
        assert!(!read_preview(&other[..], "DefaultLogs"));
        assert!(read_preview(&other[..], "DefaultText"));
        for entry in ["DefaultLogs=1\nDefaultLogs=1", "DefaultLogs=9", "DefaultLogs=1&echo", "TextEditor=5"] {
            let invalid = format!("ember-shell-v1\nTextEditor=0\n{entry}");
            assert!(!read_preview(invalid.as_bytes(), "DefaultLogs"));
        }
        for (name, key) in [
            ("README", "DefaultText"),
            ("a.MD", "DefaultMarkdown"),
            ("run.LoG", "DefaultLogs"),
            ("a.csv", "DefaultTables"),
            ("file.YmL", "DefaultConfig"),
            (".env", "DefaultConfig"),
            ("f.json", "DefaultData"),
            ("a.rs", "DefaultSource"),
        ] {
            assert_eq!(text_group(Path::new(name)), Some(key));
        }
        for name in ["notes.txt.cmd", "file.ps1", "hello.py", "task.bat", "run.exe", "page.js", "run.vbs"] {
            assert_eq!(text_group(Path::new(name)), None);
        }
    }
    #[test]
    fn opens_zip_as_a_preview_but_leaves_script_and_executable_suffixes_alone() {
        assert!(media(Path::new("Study & notes.ZIP")));
        assert!(!media(Path::new("Study.zip.cmd")));
        assert!(!media(Path::new("Study.zip.exe")));
    }
    #[test]
    fn only_bare_names_and_documents() {
        assert!(settings_uri("MS-SETTINGS:windowsupdate-history"));
        assert!(!settings_uri("ms-settings:taskbar&notepad"));
        assert!(!settings_uri("ms-settings:taskbar /c"));
        assert_eq!(alias("EXPLORER.EXE"), Some(App::Files));
        assert_eq!(alias(r"C:\Windows\explorer.exe"), None);
        assert_eq!(alias("notepad.com"), None);
        assert_eq!(alias("WT-RS.exe"), Some(App::Terminal));
        for name in ["notepad", "Control.EXE", "cmd", "settings", "embersettings.exe", "cmd-rs", "wt-rs.exe"] {
            assert!(alias(name).is_some());
        }
        assert!(stands_in("Control.EXE") && stands_in("cmd"));
        assert!(!stands_in("settings") && !stands_in("cmd-rs.exe") && !stands_in("notepad-rs"));
        assert_eq!(text_group(Path::new("A & B.TxT")), Some("DefaultText"));
        assert!(text_group(Path::new("task.cmd")).is_none());
        assert!(text_group(Path::new("notes.txt.exe")).is_none());
    }
}
