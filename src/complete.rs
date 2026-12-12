//! Reading a command at the prompt, with Tab completion.
//!
//! The console does the line editing (history, arrows, F7) exactly as it does for cmd.exe: the read is
//! asked to return early when Tab is pressed, the line is completed here and handed back to carry on.

use crate::bridge;
use crate::builtin;
use crate::io;
use crate::shell::{Shell, CTRL_C};
use crate::win::*;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub struct Completer {
    /// the line as the last completion left it: pressing Tab again on it moves to the next match
    last: String,
    /// where the completed word starts in it
    start: usize,
    matches: Vec<String>,
    index: usize,
}

pub enum Input {
    /// the line, and whether a line ending closed it (false: a file or pipe stopped in mid-line)
    Line(String, bool),
    /// A redirected input line terminated by LF only. Preserve it when echoing.
    Lf(String),
    /// Ctrl+C at the prompt
    Interrupted,
    Eof,
}

/// Characters that make cmd put a completed name in quotes.
const QUOTE_CHARS: &str = " &()[]{}^=;!%'+,`~";

fn quote(s: String, slash_style: bool, always: bool) -> String {
    let special = s.char_indices().any(|(i, c)| QUOTE_CHARS.contains(c) && !(slash_style && i == 0 && c == '~'));
    if special || always {
        format!("\"{s}\"")
    } else {
        s
    }
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Programs on PATH whose name starts with `prefix`, without their extension.
fn path_programs(prefix: &str, out: &mut Vec<String>) {
    let exts = Shell::pathext();
    let path = get_env("PATH").unwrap_or_default();
    let first = out.len();
    for dir in path.split(';') {
        let dir = dir.trim_matches('"').trim_end_matches('\\');
        if dir.is_empty() {
            continue;
        }
        let Ok(it) = Find::new(&format!("{dir}\\{prefix}*")) else { continue };
        for e in it {
            if e.is_dir() {
                continue;
            }
            let Some(dot) = e.name.rfind('.') else { continue };
            if !exts.iter().any(|x| x.eq_ignore_ascii_case(&e.name[dot..])) {
                continue;
            }
            let stem = &e.name[..dot];
            // a short-name match can slip through the wildcard
            if !starts_with_ci(stem, prefix) || out.iter().any(|o| o.eq_ignore_ascii_case(stem)) {
                continue;
            }
            out.push(stem.to_string());
        }
    }
    out[first..].sort_by_key(|a| a.to_lowercase());
}

/// What could complete the word at the end of `line`: (where that word starts, the replacements).
fn candidates(sh: &Shell, line: &str, force_dirs: bool) -> (usize, Vec<String>) {
    // Where the word to complete starts. cmd breaks at the characters that make it quote a name (so not
    // at < > |). With the bridge on, redirections and pipes start a word too, and ~ and % stay in it
    // (~/src, %PATH%).
    let strict = sh.bridge_mode == 0;
    let breaks = |c: char| {
        if strict {
            // a slash starts a word as well: to cmd it begins a switch, it is not part of a path
            c == '\t' || c == '/' || QUOTE_CHARS.contains(c)
        } else {
            c == '\t' || matches!(c, '<' | '>' | '|') || (QUOTE_CHARS.contains(c) && c != '~' && c != '%')
        }
    };
    let mut start = 0;
    let mut cmd_start = 0;
    let mut inq = false;
    let mut opened = 0;
    for (i, c) in line.char_indices() {
        if c == '"' {
            inq = !inq;
            if inq {
                opened = i;
            }
        } else if !inq {
            if breaks(c) {
                start = i + 1;
            }
            if matches!(c, '|' | '&' | '(') {
                cmd_start = i + 1;
            }
        }
    }
    // a quote left open starts the word, wherever it is, and the completed name closes it
    if inq {
        start = opened;
    }
    // a word typed with quotes in it comes back in quotes
    let quoted = line[start..].contains('"');
    // (in cmd's own rules a pipe does not start a word, so the command can begin after the word does)
    let cmd_start = cmd_start.min(start);
    let word = line[start..].replace('"', "");
    let before = line[cmd_start..start].trim_start_matches([' ', '\t', '@']);
    let first_word = before.trim().is_empty();
    let command = before.split([' ', '\t', '/', '.', '\\']).next().unwrap_or("").to_ascii_lowercase();
    let dirs_only = force_dirs || matches!(command.as_str(), "cd" | "chdir" | "md" | "mkdir" | "rd" | "rmdir" | "pushd");
    let bridge = sh.bridge_mode >= 1;
    let mut out: Vec<String> = Vec::new();

    if bridge {
        // %PA<Tab> -> %PATH%
        if word.matches('%').count() % 2 == 1 {
            let p = word.rfind('%').unwrap_or(0);
            let prefix = &word[p + 1..];
            let mut names: Vec<String> = env_entries(&env_block())
                .into_iter()
                .map(|(k, _)| k)
                .filter(|k| !k.starts_with('=') && starts_with_ci(k, prefix))
                .collect();
            names.sort_by_key(|a| a.to_lowercase());
            if !names.is_empty() {
                return (start, names.into_iter().map(|n| format!("{}%{n}%", &word[..p])).collect());
            }
        }
        if word == "~" {
            return (start, vec!["~/".to_string()]);
        }
    }

    let cut = word.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
    let (typed_dir, partial) = word.split_at(cut);
    let slash_style = bridge && !word.contains('\\') && (typed_dir.contains('/') || typed_dir.starts_with('~'));
    let look = if bridge { bridge::to_windows(typed_dir) } else { typed_dir.to_string() };
    let render =
        |name: &str, is_dir: bool| quote(format!("{typed_dir}{name}{}", if slash_style && is_dir { "/" } else { "" }), slash_style, quoted);

    let mut entries: Vec<(String, bool)> = Vec::new();
    if let Ok(it) = Find::new(&format!("{look}{partial}*")) {
        for e in it {
            if e.is_dots() || (dirs_only && !e.is_dir()) {
                continue;
            }
            let d = e.is_dir();
            entries.push((e.name, d));
        }
    }

    if bridge && first_word && cut == 0 && !partial.is_empty() && !dirs_only {
        // the command word: programs here, built-ins, programs on PATH, then everything else here
        let exts = Shell::pathext();
        let runnable = |name: &str| name.rfind('.').is_some_and(|dot| exts.iter().any(|x| x.eq_ignore_ascii_case(&name[dot..])));
        for (name, d) in &entries {
            if !d && runnable(name) {
                out.push(render(name, false));
            }
        }
        for c in builtin::TABLE {
            if c.name.starts_with(&partial.to_ascii_lowercase()) {
                out.push(c.name.to_string());
            }
        }
        for name in crate::unix::names() {
            if name.starts_with(&partial.to_ascii_lowercase()) {
                out.push(name.to_string());
            }
        }
        path_programs(partial, &mut out);
        for (name, d) in &entries {
            if *d || !runnable(name) {
                out.push(render(name, *d));
            }
        }
        return (start, out);
    }

    for (name, d) in &entries {
        out.push(render(name, *d));
    }
    if slash_style && partial.len() <= 1 {
        // /c/ and /mnt/c/ name drives
        let prefix = if typed_dir == "/" {
            Some("/")
        } else if typed_dir.eq_ignore_ascii_case("/mnt/") {
            Some("/mnt/")
        } else {
            None
        };
        if let Some(prefix) = prefix {
            for letter in 'a'..='z' {
                if starts_with_ci(&letter.to_string(), partial)
                    && bridge::drive_exists(letter)
                    && (prefix != "/" || !is_dir(&format!("\\{letter}")))
                {
                    out.push(format!("{prefix}{letter}/"));
                }
            }
        }
    }
    (start, out)
}

impl Completer {
    /// The line with its last word completed, or `None` when nothing matches.
    pub fn complete(&mut self, sh: &Shell, typed: &str, backwards: bool, force_dirs: bool) -> Option<String> {
        if !self.matches.is_empty() && typed == self.last {
            let n = self.matches.len();
            self.index = if backwards { (self.index + n - 1) % n } else { (self.index + 1) % n };
        } else {
            let (start, found) = candidates(sh, typed, force_dirs);
            if found.is_empty() {
                self.matches.clear();
                return None;
            }
            self.index = if backwards { found.len() - 1 } else { 0 };
            self.start = start;
            self.matches = found;
            self.last = typed.to_string();
        }
        let mut line = String::with_capacity(self.start + self.matches[self.index].len());
        line.push_str(&self.last[..self.start]);
        line.push_str(&self.matches[self.index]);
        self.last = line.clone();
        Some(line)
    }
}

/// Screen cells a string takes: two for East Asian wide characters and emoji.
pub fn cells(s: &str) -> usize {
    s.chars()
        .map(|c| match c as u32 {
            0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD => 2,
            0x300..=0x36F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
            _ => 1,
        })
        .sum()
}

/// Replace the text on the input line: `typed` ends at the cursor, `old_cells` is all that is shown.
fn redraw(typed: &str, old_cells: usize, new: &str) {
    let h = io::stdout();
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(h, &mut info) } == 0 || info.dwSize.x <= 0 {
        return;
    }
    let width = info.dwSize.x as i64;
    // the line began this many cells before the cursor
    let origin = (info.dwCursorPosition.y as i64 * width + info.dwCursorPosition.x as i64 - cells(typed) as i64).max(0);
    unsafe { SetConsoleCursorPosition(h, COORD { x: (origin % width) as i16, y: (origin / width) as i16 }) };
    io::out(new);
    let extra = old_cells.saturating_sub(cells(new));
    if extra > 0 && unsafe { GetConsoleScreenBufferInfo(h, &mut info) } != 0 {
        let mut n = 0u32;
        unsafe { FillConsoleOutputCharacterW(h, b' ' as u16, extra as u32, info.dwCursorPosition, &mut n) };
    }
}

/// Read one command line. `keys` are the control characters that complete file names and folder names
/// (both Tab unless the registry says otherwise; 0 turns one off).
pub fn read_command(sh: &Shell, comp: &mut Completer, keys: (u16, u16)) -> Input {
    let hin = io::stdin();
    if !io::is_console(hin) {
        return match io::read_line_full() {
            Some((l, true, false)) => Input::Lf(l),
            Some((l, complete, _)) => Input::Line(l, complete),
            None => Input::Eof,
        };
    }
    let mut mask = 0u32;
    if io::is_console(io::stdout()) {
        for k in [keys.0, keys.1] {
            if (1..32).contains(&k) {
                mask |= 1 << k;
            }
        }
    }
    let mut buf = vec![0u16; 8192];
    let mut initial = 0usize;
    loop {
        let mut ctl = CONSOLE_READCONSOLE_CONTROL {
            nLength: std::mem::size_of::<CONSOLE_READCONSOLE_CONTROL>() as u32,
            nInitialChars: initial as u32,
            dwCtrlWakeupMask: mask,
            dwControlKeyState: 0,
        };
        let mut n = 0u32;
        unsafe { SetLastError(0) };
        if unsafe { ReadConsoleW(hin, buf.as_mut_ptr(), buf.len() as u32, &mut n, &mut ctl) } == 0 {
            return Input::Eof;
        }
        if n == 0 {
            // Ctrl+C abandons the read, and that is the interruption. The handler thread only raises a
            // flag (and never runs when a parent left Ctrl+C ignored); it is cleared before the next command.
            if last_error() == ERROR_OPERATION_ABORTED || CTRL_C.swap(false, Ordering::SeqCst) {
                return Input::Interrupted;
            }
            return Input::Eof;
        }
        let got = &buf[..n as usize];
        let key_at = got.iter().position(|&u| u < 32 && u != 13 && u != 10 && mask & (1 << u) != 0);
        let Some(pos) = key_at else {
            let mut s = String::from_utf16_lossy(got);
            while s.ends_with('\n') || s.ends_with('\r') {
                s.pop();
            }
            // Ctrl+Z ends the line where it was typed
            if let Some(z) = s.find('\x1a') {
                s.truncate(z);
            }
            return Input::Line(s, true);
        };
        let key = got[pos];
        let typed = String::from_utf16_lossy(&got[..pos]);
        let shown = cells(&String::from_utf16_lossy(&got[..n as usize - 1]));
        let backwards = ctl.dwControlKeyState & SHIFT_PRESSED != 0;
        let force_dirs = key == keys.1 && keys.1 != keys.0;
        let new = comp.complete(sh, &typed, backwards, force_dirs).unwrap_or_else(|| typed.clone());
        redraw(&typed, shown.max(cells(&typed)), &new);
        let units: Vec<u16> = new.encode_utf16().take(buf.len() - 2).collect();
        buf[..units.len()].copy_from_slice(&units);
        initial = units.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycling() {
        let sh = Shell::new();
        let mut c = Completer::default();
        // Use "set" because a local session.cmd takes priority over "se".
        let first = c.complete(&sh, "set", false, false).unwrap();
        assert_eq!(first, "set");
        let second = c.complete(&sh, &first, false, false).unwrap();
        assert_eq!(second, "setlocal");
        let back = c.complete(&sh, &second, true, false).unwrap();
        assert_eq!(back, "set");
    }

    #[test]
    fn slash_paths() {
        let sh = Shell::new();
        let (start, found) = candidates(&sh, "cd /c/Win", false);
        assert_eq!(start, 3);
        assert!(found.iter().any(|f| f == "/c/Windows/"), "{found:?}");
        let (_, found) = candidates(&sh, "cd C:\\Win", false);
        assert!(found.iter().any(|f| f == "C:\\Windows"), "{found:?}");
        let (_, found) = candidates(&sh, "dir /mnt/c/Win", false);
        assert!(found.iter().any(|f| f == "/mnt/c/Windows/"), "{found:?}");
        let (_, found) = candidates(&sh, "echo %SystemR", false);
        assert!(found.len() == 1 && found[0].eq_ignore_ascii_case("%SystemRoot%"), "{found:?}");
        let (_, found) = candidates(&sh, "cd ~", false);
        assert_eq!(found, vec!["~/"]);
    }

    #[test]
    fn names_with_spaces_are_quoted() {
        let sh = Shell::new();
        // as in cmd, a name with a space is completed from an opening quote
        let (_, found) = candidates(&sh, "cd \"/c/Program F", false);
        assert!(found.iter().any(|f| f == "\"/c/Program Files/\""), "{found:?}");
        // and the word can carry on after the closing quote
        let (start, found) = candidates(&sh, "cd \"/c/Program Files/\"Common", false);
        assert_eq!(start, 3);
        assert!(found.iter().any(|f| f == "\"/c/Program Files/Common Files/\""), "{found:?}");
    }

    #[test]
    fn widths() {
        assert_eq!(cells("abc"), 3);
        assert_eq!(cells("漢字"), 4);
    }
}
