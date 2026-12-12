//! Linux habits that work here: `/c/Users`, `~/src`, `./tool`, `/dev/null`, and `ls`, `rm -rf`, `cat`...
//!
//! All of it is off inside batch files (unless CMDRS_BRIDGE=2), so existing scripts behave exactly as
//! they do under cmd.exe.

use crate::expand::strip_quotes;
use crate::shell::Shell;
use crate::win::*;

pub fn home() -> String {
    get_env("USERPROFILE").filter(|h| !h.is_empty()).unwrap_or_else(|| "C:\\".to_string())
}

pub fn drive_exists(letter: char) -> bool {
    letter.is_ascii_alphabetic() && unsafe { GetDriveTypeW(w(&format!("{letter}:\\")).as_ptr()) } > 1
}

/// "c/Users/x" or "c" -> `C:\Users\x`, when C: is a drive.
fn drive_form(rest: &str) -> Option<String> {
    let b = rest.as_bytes();
    if b.is_empty() || (b.len() > 1 && b[1] != b'/') || !drive_exists(b[0] as char) {
        return None;
    }
    let tail = if b.len() > 1 { rest[2..].replace('/', "\\") } else { String::new() };
    Some(format!("{}:\\{}", (b[0] as char).to_ascii_uppercase(), tail))
}

/// A path as typed on Linux, WSL or Git Bash, as Windows spells it. Anything else comes back unchanged.
pub fn to_windows(p: &str) -> String {
    if p == "~" {
        return home();
    }
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        return format!("{}\\{}", home().trim_end_matches('\\'), rest.replace('/', "\\"));
    }
    if !p.contains('/') {
        return p.to_string();
    }
    let lower = p.to_ascii_lowercase();
    if lower == "/dev/null" {
        return "nul".to_string();
    }
    if lower.starts_with("/mnt/") {
        if let Some(win) = drive_form(&p[5..]) {
            return win;
        }
    }
    if (lower == "/tmp" || lower.starts_with("/tmp/")) && !is_dir("\\tmp") {
        if let Some(t) = get_env("TEMP") {
            return format!("{}{}", t.trim_end_matches('\\'), p[4..].replace('/', "\\"));
        }
    }
    if let Some(rest) = p.strip_prefix('/') {
        // /c/Users: a drive, unless the current drive really has a folder called "c"
        let first = rest.split('/').next().unwrap_or("");
        if first.len() == 1 && !is_dir(&format!("\\{first}")) {
            if let Some(win) = drive_form(rest) {
                return win;
            }
        }
    }
    p.replace('/', "\\")
}

/// Could this piece after a slash be a cmd switch (`/s`, `/-y`, `/a:h`, `/o-n`)?
fn switch_like(seg: &str, valid: &str) -> bool {
    let body = seg.strip_prefix('-').unwrap_or(seg);
    let mut cs = body.chars();
    let Some(first) = cs.next() else { return false };
    let first = first.to_ascii_lowercase();
    if !valid.contains(first) {
        return false;
    }
    let rest = cs.as_str();
    if rest.is_empty() {
        return true;
    }
    // only /A, /O and /T take a value, made of these letters
    matches!(first, 'a' | 'o' | 't') && rest.chars().all(|c| "-:drhsailognecwDRHSAILOGNECW".contains(c))
}

/// Decide whether a word given to a switch-taking command is really a Linux-style path. Returns the
/// Windows path when it is; `None` leaves the word to cmd's own rules.
pub fn path_word(word: &str, valid: &str) -> Option<String> {
    let bare = strip_quotes(word);
    if bare == "~" || bare.starts_with("~/") || bare.starts_with("~\\") {
        return Some(to_windows(&bare));
    }
    if !bare.contains('/') {
        return None;
    }
    if word.contains('"') {
        // a quoted slash is never a switch, even to cmd
        return Some(to_windows(&bare));
    }
    let mut segs = bare.split('/');
    let head = segs.next().unwrap_or("");
    let all_switches = segs.all(|s| switch_like(s, valid));
    if head.is_empty() {
        return if all_switches { None } else { Some(to_windows(&bare)) };
    }
    if head == "." || head == ".." {
        return Some(to_windows(&bare));
    }
    let win = to_windows(&bare);
    if all_switches && !exists(&win) {
        return None;
    }
    Some(win)
}

/// `./tool`, `~/bin/x`, `/c/tools/x`, `build/x`: a program named by a Linux-style path.
pub fn command_path(sh: &Shell, name: &str) -> Option<(String, String)> {
    let bare = strip_quotes(name);
    if !(bare.starts_with('~') || bare.contains('/')) {
        return None;
    }
    let win = to_windows(&bare);
    if !win.contains('\\') {
        return None;
    }
    sh.find_program(&win).map(|p| (p, String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(to_windows("src/main.rs"), "src\\main.rs");
        assert_eq!(to_windows("plain.txt"), "plain.txt");
        assert_eq!(to_windows("/dev/null"), "nul");
        assert_eq!(to_windows("/mnt/c/Windows"), "C:\\Windows");
        assert_eq!(to_windows("/mnt/c"), "C:\\");
        assert_eq!(to_windows("~"), home());
        assert_eq!(to_windows("~/x/y"), format!("{}\\x\\y", home()));
        assert_eq!(to_windows("../up/one"), "..\\up\\one");
    }

    #[test]
    fn switches_stay_switches() {
        let dir = "abcdlnopqrstwx4-?";
        assert_eq!(path_word("/s", dir), None);
        assert_eq!(path_word("/a:-h", dir), None);
        assert_eq!(path_word("/o-n", dir), None);
        assert_eq!(path_word("/s/b", dir), None);
        assert_eq!(path_word("/-c", dir), None);
        assert!(path_word("/mnt/c/Windows", dir).is_some());
        assert!(path_word("./x", dir).is_some());
        assert!(path_word("~/x", dir).is_some());
        assert_eq!(path_word("plain", dir), None);
        assert_eq!(path_word("nosuchdir_cmdrs/s", dir), None);
        assert_eq!(path_word("nosuchdir_cmdrs/file.txt", dir).as_deref(), Some("nosuchdir_cmdrs\\file.txt"));
    }
}
