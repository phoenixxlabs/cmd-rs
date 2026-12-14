//! The line editor of a dressed window. The console's own editor (which cmd.exe uses, and which this
//! shell uses under /D) can show a line only as it was typed; this one reads the keys itself, so it can
//! colour the command as it is typed, offer the rest of a line from history, search history backwards,
//! keep history from one window to the next, and take the keys a Linux terminal takes.

use crate::complete::{cells, Completer, Input};
use crate::io;
use crate::shell::Shell;
use crate::win::*;

const CTRL: u32 = 0x8 | 0x4;
const ALT: u32 = 0x2 | 0x1;
const SHIFT: u32 = 0x10;
/// lines of history kept in the file
const KEPT: usize = 2000;

struct Key {
    ch: char,
    vk: u16,
    ctrl: bool,
    shift: bool,
}

/// The next key that was pressed. None: the console is gone.
fn next_key(h: HANDLE) -> Option<Key> {
    let mut high = 0u16;
    loop {
        let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
        let mut n = 0u32;
        if unsafe { ReadConsoleInputW(h, &mut rec, 1, &mut n) } == 0 || n == 0 {
            return None;
        }
        if rec.EventType != KEY_EVENT {
            continue;
        }
        let k = rec.key;
        // a key going up means nothing, except Alt: letting go of it delivers what was typed on the number pad
        if k.bKeyDown == 0 && !(k.wVirtualKeyCode == 0x12 && k.uChar != 0) {
            continue;
        }
        if k.uChar == 0 && matches!(k.wVirtualKeyCode, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91) {
            continue;
        }
        let ch = match k.uChar {
            u @ 0xD800..=0xDBFF => {
                high = u;
                continue;
            }
            u @ 0xDC00..=0xDFFF => char::from_u32(0x10000 + (((high as u32) & 0x3FF) << 10) + (u as u32 & 0x3FF)).unwrap_or('\u{fffd}'),
            u => char::from_u32(u as u32).unwrap_or('\u{fffd}'),
        };
        let state = k.dwControlKeyState;
        // AltGr is Ctrl and Alt together, and types a character
        let ctrl = state & CTRL != 0 && state & ALT == 0;
        return Some(Key { ch, vk: k.wVirtualKeyCode, ctrl, shift: state & SHIFT != 0 });
    }
}

/// The text on the clipboard, up to its first line ending.
fn clipboard() -> Option<String> {
    type Open = unsafe extern "system" fn(isize) -> BOOL;
    type Get = unsafe extern "system" fn(u32) -> isize;
    type Close = unsafe extern "system" fn() -> BOOL;
    type Lock = unsafe extern "system" fn(isize) -> *const u16;
    type Unlock = unsafe extern "system" fn(isize) -> BOOL;
    let (open, get, close) = (
        lazy_fn("user32.dll", b"OpenClipboard\0"),
        lazy_fn("user32.dll", b"GetClipboardData\0"),
        lazy_fn("user32.dll", b"CloseClipboard\0"),
    );
    let (lock, unlock) = (lazy_fn("kernel32.dll", b"GlobalLock\0"), lazy_fn("kernel32.dll", b"GlobalUnlock\0"));
    if open.is_null() || get.is_null() || close.is_null() || lock.is_null() || unlock.is_null() {
        return None;
    }
    unsafe {
        let (open, get, close): (Open, Get, Close) = (std::mem::transmute(open), std::mem::transmute(get), std::mem::transmute(close));
        let (lock, unlock): (Lock, Unlock) = (std::mem::transmute(lock), std::mem::transmute(unlock));
        if open(0) == 0 {
            return None;
        }
        let mut text = None;
        // 13: CF_UNICODETEXT
        let data = get(13);
        if data != 0 {
            let p = lock(data);
            if !p.is_null() {
                let mut n = 0;
                while n < 32768 && !matches!(*p.add(n), 0 | 10 | 13) {
                    n += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                unlock(data);
            }
        }
        close();
        text
    }
}

// ---- history ---------------------------------------------------------------------------------------

/// Where history is kept: the file CMDRS_HISTFILE names, else `.cmdrs_history` in the user's folder.
fn history_file() -> Option<String> {
    get_env("CMDRS_HISTFILE").filter(|f| !f.is_empty()).or_else(|| crate::dress::home_file(".cmdrs_history"))
}

/// Take up the history earlier windows left, in the file `.cmdrs_history` of the user's folder.
pub fn load(sh: &mut Shell) {
    let Some(file) = history_file() else { return };
    let Ok(bytes) = io::read_file(&file) else { return };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    let from = lines.len().saturating_sub(KEPT);
    sh.history = lines[from..].iter().map(|l| l.to_string()).collect();
    // a file that has grown to twice what is kept is cut back
    if lines.len() > KEPT * 2 {
        let mut kept = sh.history.join("\n");
        kept.push('\n');
        let _ = std::fs::write(&file, kept);
    }
}

/// Note a line that was run: in memory and at the end of the file. A line that repeats the last one, or
/// begins with a blank (as in bash: "not this one"), is not noted.
pub fn remember(sh: &mut Shell, line: &str) {
    if line.starts_with(' ') || line.trim().is_empty() || sh.history.last().is_some_and(|l| l == line) || line.contains(['\r', '\n']) {
        return;
    }
    sh.history.push(line.to_string());
    sh.recovery.remember(line);
    if let Some(file) = history_file() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&file) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Forget it all, the file too.
pub fn forget(sh: &mut Shell) {
    sh.history.clear();
    sh.recovery.clear_history();
    if let Some(file) = history_file() {
        let _ = std::fs::write(&file, "");
    }
}

// ---- aliases ---------------------------------------------------------------------------------------

/// The console's own editor swaps an alias (a DOSKEY macro) for what it stands for; where the keys are
/// read here, that is done here, in the same way: only the first word of the line is looked at, `$1` to
/// `$9` are its arguments, `$*` all of them, `$T` parts two commands.
/// `!!` is the line before this one and `!$` its last word, as in bash (`sudo !!`). Not inside single
/// quotes, and not at all where `!name!` means a variable (delayed expansion). None: nothing to swap.
pub fn recall(sh: &Shell, line: &str) -> Option<String> {
    let last = sh.history.last()?;
    if sh.delayed || !(line.contains("!!") || line.contains("!$")) {
        return None;
    }
    let mut out = String::with_capacity(line.len() + last.len());
    let mut quoted = false;
    let mut changed = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\'' {
            quoted = !quoted;
        }
        if c == '!' && !quoted {
            match it.peek() {
                Some('!') => {
                    it.next();
                    out.push_str(last);
                    changed = true;
                    continue;
                }
                Some('$') => {
                    it.next();
                    out.push_str(last.split(' ').rfind(|w| !w.is_empty()).unwrap_or(""));
                    changed = true;
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    changed.then_some(out)
}

pub fn expand_alias(sh: &Shell, line: &str) -> String {
    let (name, rest) = match line.find(' ') {
        Some(k) => (&line[..k], &line[k + 1..]),
        None => (line, ""),
    };
    if name.is_empty() {
        return line.to_string();
    }
    let Some(target) = crate::unix::alias_list(sh)
        .into_iter()
        .find_map(|e| e.split_once('=').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, t)| t.to_string()))
    else {
        return line.to_string();
    };
    let words: Vec<&str> = rest.split(' ').filter(|p| !p.is_empty()).collect();
    let mut out = String::with_capacity(target.len() + rest.len());
    let mut it = target.chars();
    while let Some(c) = it.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('*') => out.push_str(rest),
            Some(d @ '1'..='9') => out.push_str(words.get(d as usize - '1' as usize).copied().unwrap_or("")),
            Some('t' | 'T') => out.push('&'),
            Some('g' | 'G') => out.push('>'),
            Some('l' | 'L') => out.push('<'),
            Some('b' | 'B') => out.push('|'),
            Some('$') => out.push('$'),
            Some(other) => {
                out.push('$');
                out.push(other);
            }
            None => out.push('$'),
        }
    }
    out
}

// ---- colour ----------------------------------------------------------------------------------------

const GOOD: &str = "\x1b[1;32m";
const BAD: &str = "\x1b[31m";
const TEXT: &str = "\x1b[33m";
const VAR: &str = "\x1b[36m";
const SIGN: &str = "\x1b[35m";
const DIM: &str = "\x1b[90m";
const OFF: &str = "\x1b[0m";

#[derive(Default)]
pub struct Editor {
    /// where the line begins on the screen: cells from the top left of the buffer
    origin: i64,
    /// command names that have been looked for while this line was typed, and whether they were found
    known: Vec<(String, bool)>,
    aliases: Vec<String>,
    colour: bool,
}

impl Editor {
    /// Whether a first word is something that can be run. A word that is a path, or has a variable in
    /// it, is not judged.
    fn knows(&mut self, sh: &Shell, word: &str) -> Option<bool> {
        let name = word.trim_matches('"');
        if name.is_empty()
            || name.starts_with([':', '.', '~'])
            || name.contains(['\\', '/', '%', '!', '*', '?', '\'', '"', '=', ',', ';'])
            || name.as_bytes().get(1) == Some(&b':')
        {
            return None;
        }
        if let Some(found) = self.known.iter().find(|k| k.0 == name) {
            return Some(found.1);
        }
        let lower = name.to_ascii_lowercase();
        let found = crate::builtin::find(name).is_some()
            || (sh.bridge_mode >= 1 && crate::unix::lookup(&lower).is_some())
            || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
            || sh.find_program(name).is_some();
        self.known.push((name.to_string(), found));
        Some(found)
    }

    /// The line with its colours: the command green if there is such a command and red if not, text in
    /// quotes, variables, and the signs that join and redirect commands.
    fn paint(&mut self, sh: &Shell, line: &[char]) -> String {
        let mut out = String::with_capacity(line.len() + 32);
        if !self.colour {
            out.extend(line.iter());
            return out;
        }
        let mut k = 0;
        let mut command = true;
        while k < line.len() {
            let c = line[k];
            if command {
                if c == ' ' || c == '\t' || c == '@' || c == '(' {
                    out.push(c);
                    k += 1;
                    continue;
                }
                let start = k;
                let mut quoted = false;
                while k < line.len() && (quoted || !matches!(line[k], ' ' | '\t' | '|' | '&' | '<' | '>' | '(' | ')')) {
                    quoted ^= line[k] == '"';
                    k += 1;
                }
                if k == start {
                    // a sign where a command was expected
                    command = false;
                    continue;
                }
                let word: String = line[start..k].iter().collect();
                if word.eq_ignore_ascii_case("rem") || word.starts_with("::") {
                    out.push_str(DIM);
                    out.push_str(&word);
                    out.extend(line[k..].iter());
                    out.push_str(OFF);
                    return out;
                }
                match self.knows(sh, &word) {
                    Some(true) => out.push_str(GOOD),
                    Some(false) => out.push_str(BAD),
                    None => {}
                }
                out.push_str(&word);
                out.push_str(OFF);
                command = false;
                continue;
            }
            match c {
                '"' | '\'' if c == '"' || sh.bridge_mode >= 1 => {
                    let start = k;
                    k += 1;
                    while k < line.len() && line[k] != c {
                        k += 1;
                    }
                    k = (k + 1).min(line.len());
                    out.push_str(TEXT);
                    out.extend(line[start..k].iter());
                    out.push_str(OFF);
                }
                '^' => {
                    out.push(c);
                    if let Some(next) = line.get(k + 1) {
                        out.push(*next);
                    }
                    k += 2;
                }
                '%' | '!' => {
                    // a variable: a name between two of the sign, with no blank in it
                    let end = line[k + 1..].iter().position(|x| *x == c || *x == ' ').filter(|p| *p > 0 && line[k + 1 + p] == c);
                    match end {
                        Some(p) => {
                            out.push_str(VAR);
                            out.extend(line[k..k + p + 2].iter());
                            out.push_str(OFF);
                            k += p + 2;
                        }
                        None => {
                            out.push(c);
                            k += 1;
                        }
                    }
                }
                '|' | '&' | '<' | '>' => {
                    out.push_str(SIGN);
                    while k < line.len() && matches!(line[k], '|' | '&' | '<' | '>') {
                        command |= matches!(line[k], '|' | '&');
                        out.push(line[k]);
                        k += 1;
                    }
                    out.push_str(OFF);
                }
                _ => {
                    out.push(c);
                    k += 1;
                }
            }
        }
        out
    }

    /// Where the cursor is, in cells from the top left of the buffer, and how wide the buffer is.
    fn place() -> Option<(i64, i64)> {
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        if unsafe { GetConsoleScreenBufferInfo(io::stdout(), &mut info) } == 0 || info.dwSize.x <= 0 {
            return None;
        }
        let width = info.dwSize.x as i64;
        Some((info.dwCursorPosition.y as i64 * width + info.dwCursorPosition.x as i64, width))
    }

    fn go(cell: i64, width: i64) {
        let cell = cell.max(0);
        unsafe { SetConsoleCursorPosition(io::stdout(), COORD { x: (cell % width) as i16, y: (cell / width) as i16 }) };
    }

    /// Put text where the line is: `shown` with its colours, which takes `total` cells, and the cursor
    /// `cursor` cells into it. What was there before is wiped.
    fn show(&mut self, shown: &str, total: usize, cursor: usize) {
        let Some((_, width)) = Editor::place() else { return };
        Editor::go(self.origin, width);
        let mut text = String::with_capacity(shown.len() + 16);
        text.push_str(shown);
        text.push_str(OFF);
        // a line that ends exactly at the right edge leaves the cursor waiting there: move it on
        if total > 0 && (self.origin + total as i64) % width == 0 {
            text.push_str(" \x08");
        }
        text.push_str("\x1b[J");
        io::out(&text);
        // the screen may have moved up under the line: where it ended says where it now begins
        if let Some((end, width)) = Editor::place() {
            self.origin = end - total as i64;
            Editor::go(self.origin + cursor as i64, width);
        }
    }

    /// The rest of the newest line in history that begins with what has been typed.
    fn hint<'h>(sh: &'h Shell, text: &str) -> &'h str {
        if text.is_empty() {
            return sh.recovery.suggestion();
        }
        sh.history.iter().rev().find(|h| h.len() > text.len() && h.starts_with(text)).map_or("", |h| &h[text.len()..])
    }

    fn draw(&mut self, sh: &Shell, line: &[char], at: usize, with_hint: bool) {
        let mut shown = self.paint(sh, line);
        let text: String = line.iter().collect();
        let mut total = cells(&text);
        if with_hint && at == line.len() {
            let hint = Editor::hint(sh, &text);
            if !hint.is_empty() {
                if self.colour {
                    shown.push_str(DIM);
                }
                shown.push_str(hint);
                total += cells(hint);
            }
        }
        let cursor = cells(&line[..at].iter().collect::<String>());
        self.show(&shown, total, cursor);
    }

    /// Ctrl+R: look back through history for a line that has what is typed in it. Returns the line
    /// chosen and the key that ended the search, if that key is still to be acted on.
    fn search(&mut self, sh: &Shell, hin: HANDLE, line: &[char]) -> Option<(Vec<char>, Option<Key>)> {
        let mut query = String::new();
        let mut from = sh.history.len();
        let mut found: Option<usize> = None;
        loop {
            let hit = found.map_or("", |k| sh.history[k].as_str());
            let label = format!("(reverse-i-search)`{query}': ");
            let shown = if self.colour { format!("{DIM}{label}{OFF}{hit}") } else { format!("{label}{hit}") };
            let total = cells(&label) + cells(hit);
            self.show(&shown, total, total);
            let key = next_key(hin)?;
            let again = |query: &str, below: usize| (0..below.min(sh.history.len())).rev().find(|&k| sh.history[k].contains(query));
            match (key.vk, key.ch) {
                (0x52, _) if key.ctrl => {
                    // the one before
                    if let Some(k) = found {
                        if let Some(older) = again(&query, k) {
                            found = Some(older);
                            from = older + 1;
                        }
                    }
                }
                (0x08, _) => {
                    query.pop();
                    from = sh.history.len();
                    found = if query.is_empty() { None } else { again(&query, from) };
                }
                (0x1B, _) | (0x47, _) if key.vk == 0x1B || key.ctrl => return Some((line.to_vec(), None)),
                (0x43, _) if key.ctrl => return Some((line.to_vec(), None)),
                (_, c) if c >= ' ' && c != '\x7f' && !key.ctrl => {
                    query.push(c);
                    found = again(&query, from).or(found.filter(|k| sh.history[*k].contains(&query)));
                }
                _ => {
                    let chosen: Vec<char> = if found.is_some() { hit.chars().collect() } else { line.to_vec() };
                    return Some((chosen, Some(key)));
                }
            }
        }
    }

    /// F7: the newest lines of history under the line, one of them marked. Returns the line to go on
    /// with and whether it is to be run at once.
    fn menu(&mut self, sh: &Shell, hin: HANDLE, line: &[char]) -> Option<(Vec<char>, bool)> {
        let text: String = line.iter().collect();
        if sh.history.is_empty() {
            return Some((line.to_vec(), false));
        }
        let width = Editor::place().map_or(80, |p| p.1);
        let rows = io::console_height().saturating_sub(3).clamp(3, 15).min(sh.history.len());
        let first = sh.history.len() - rows;
        let mut chosen = sh.history.len() - 1;
        let column = self.origin % width;
        let below = (column + cells(&text) as i64) / width;
        self.draw(sh, line, line.len(), false);
        let picked = loop {
            let mut list = String::new();
            for k in first..sh.history.len() {
                let entry: String = sh.history[k].chars().take((width as usize).saturating_sub(9)).collect();
                let (on, off) = if k == chosen { ("\x1b[7m", "\x1b[0m") } else { ("", "") };
                list.push_str(&format!("\r\n{on}{:>5}  {entry}{off}\x1b[K", k + 1));
            }
            // back up to the row the line ends on; the screen may have moved, so see where that is
            list.push_str(&format!("\x1b[{rows}A\r"));
            io::out(&list);
            if let Some((here, width)) = Editor::place() {
                self.origin = (here / width - below) * width + column;
                Editor::go(self.origin + cells(&text) as i64, width);
            }
            let key = next_key(hin)?;
            match key.vk {
                0x26 => chosen = chosen.saturating_sub(1).max(first),
                0x28 => chosen = (chosen + 1).min(sh.history.len() - 1),
                0x21 | 0x24 => chosen = first,
                0x22 | 0x23 => chosen = sh.history.len() - 1,
                0x0D => break Some(true),
                0x25 | 0x27 => break Some(false),
                0x1B | 0x76 => break None,
                _ if key.ctrl && key.vk == 0x43 => break None,
                _ => {}
            }
        };
        // wiping from the line down takes the list away
        Some(match picked {
            Some(run) => (sh.history[chosen].chars().collect(), run),
            None => (line.to_vec(), false),
        })
    }

    /// Read one command line. The prompt has been written; it is needed again only to clear the screen.
    pub fn read(&mut self, sh: &Shell, comp: &mut Completer, prompt: &str) -> Input {
        let hin = io::stdin();
        let mut mode = 0u32;
        if unsafe { GetConsoleMode(hin, &mut mode) } == 0 {
            return Input::Eof;
        }
        // the keys as they are pressed: no line, no echo, and Ctrl+C as a key
        unsafe { SetConsoleMode(hin, mode & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT | 0x200)) };
        let got = self.edit(sh, comp, prompt, hin);
        unsafe { SetConsoleMode(hin, mode) };
        got
    }

    fn edit(&mut self, sh: &Shell, comp: &mut Completer, prompt: &str, hin: HANDLE) -> Input {
        self.colour = crate::dress::colour();
        self.known.clear();
        self.aliases = crate::unix::alias_list(sh).into_iter().filter_map(|e| e.split_once('=').map(|x| x.0.to_string())).collect();
        let mut width = Editor::place().map_or(80, |p| p.1);
        let mut line: Vec<char> = Vec::new();
        let mut at = 0usize;
        // walking through history: which line is shown, and what had been typed before the walk began
        let mut walk: Option<usize> = None;
        let mut typed = String::new();
        let mut pending: Option<Key> = None;
        loop {
            let key = match pending.take() {
                Some(k) => k,
                None => match next_key(hin) {
                    Some(k) => k,
                    None => return Input::Eof,
                },
            };
            // Terminal hosts can resize/reflow the buffer while ReadConsoleInput
            // waits. Never apply a cell offset from the old width to a new row.
            if let Some((here, current_width)) = Editor::place() {
                if line.is_empty() || current_width != width {
                    self.origin = here - cells(&line[..at].iter().collect::<String>()) as i64;
                    width = current_width;
                }
            }
            let text: String = line.iter().collect();
            let word_left = |line: &[char], mut k: usize| {
                while k > 0 && line[k - 1] == ' ' {
                    k -= 1;
                }
                while k > 0 && line[k - 1] != ' ' {
                    k -= 1;
                }
                k
            };
            let word_right = |line: &[char], mut k: usize| {
                while k < line.len() && line[k] == ' ' {
                    k += 1;
                }
                while k < line.len() && line[k] != ' ' {
                    k += 1;
                }
                k
            };
            let mut plain_insert = false;
            let letter = if key.ctrl { key.vk } else { 0 };
            match key.vk {
                0x0D => {
                    self.draw(sh, &line, line.len(), false);
                    Editor::go(self.origin + cells(&text) as i64, Editor::place().map_or(80, |p| p.1));
                    io::out("\r\n");
                    return Input::Line(text, true);
                }
                _ if letter == 0x43 => {
                    self.draw(sh, &line, line.len(), false);
                    Editor::go(self.origin + cells(&text) as i64, Editor::place().map_or(80, |p| p.1));
                    io::out("^C");
                    return Input::Interrupted;
                }
                _ if letter == 0x44 && line.is_empty() => {
                    // Ctrl+D on an empty line: the end of the session, as in a Linux shell
                    io::out("exit\r\n");
                    return Input::Eof;
                }
                0x2E => {
                    if at < line.len() {
                        line.remove(at);
                    }
                }
                _ if letter == 0x44 => {
                    if at < line.len() {
                        line.remove(at);
                    }
                }
                0x08 if key.ctrl => {
                    let to = word_left(&line, at);
                    line.drain(to..at);
                    at = to;
                }
                _ if letter == 0x57 => {
                    let to = word_left(&line, at);
                    line.drain(to..at);
                    at = to;
                }
                0x08 => {
                    if at > 0 {
                        at -= 1;
                        line.remove(at);
                    }
                }
                0x25 => at = if key.ctrl { word_left(&line, at) } else { at.saturating_sub(1) },
                _ if letter == 0x42 => at = at.saturating_sub(1),
                0x27 | 0x23 | 0x46 | 0x45 if key.vk == 0x27 || key.vk == 0x23 || key.ctrl => {
                    if at == line.len() {
                        // at the end of the line: take what history offers, or with Ctrl only its next word
                        let hint: Vec<char> = Editor::hint(sh, &text).chars().collect();
                        let take = if key.vk == 0x27 && key.ctrl { word_right(&hint, 0) } else { hint.len() };
                        line.extend(&hint[..take]);
                        at = line.len();
                    } else if key.vk == 0x23 || key.vk == 0x45 {
                        at = line.len();
                    } else if key.vk == 0x27 && key.ctrl {
                        at = word_right(&line, at);
                    } else {
                        at += 1;
                    }
                }
                0x24 => at = 0,
                _ if letter == 0x41 => at = 0,
                _ if letter == 0x4B => line.truncate(at),
                _ if letter == 0x55 => {
                    line.drain(..at);
                    at = 0;
                }
                _ if letter == 0x4C => {
                    io::out(&format!("\x1b[H\x1b[2J\x1b[3J{prompt}"));
                    self.origin = Editor::place().map_or(0, |p| p.0);
                }
                _ if letter == 0x56 => {
                    if let Some(text) = clipboard() {
                        let new: Vec<char> = text.chars().filter(|c| *c >= ' ' || *c == '\t').collect();
                        let n = new.len();
                        line.splice(at..at, new);
                        at += n;
                    }
                }
                _ if letter == 0x52 => match self.search(sh, hin, &line) {
                    Some((chosen, key)) => {
                        line = chosen;
                        at = line.len();
                        pending = key;
                    }
                    None => return Input::Eof,
                },
                0x26 | 0x28 | 0x50 | 0x4E if matches!(key.vk, 0x26 | 0x28) || key.ctrl => {
                    // up and down: the lines of history that begin with what was typed
                    let up = matches!(key.vk, 0x26 | 0x50);
                    if walk.is_none() {
                        typed = text.clone();
                    }
                    let here = walk.unwrap_or(sh.history.len());
                    let fits = |k: &usize| sh.history[*k].starts_with(&typed) && sh.history[*k] != text;
                    let next = if up { (0..here).rev().find(fits) } else { (here + 1..sh.history.len()).find(fits) };
                    match next {
                        Some(k) => {
                            walk = Some(k);
                            line = sh.history[k].chars().collect();
                        }
                        None if !up && walk.is_some() => {
                            walk = None;
                            line = typed.chars().collect();
                        }
                        None => {}
                    }
                    at = line.len();
                    self.draw(sh, &line, at, false);
                    continue;
                }
                0x1B => {
                    line.clear();
                    at = 0;
                }
                // the F keys of the console's own editor, which work on the line before this one
                0x70 | 0x72 | 0x74 if !key.ctrl => {
                    let last: Vec<char> = sh.history.last().map(|l| l.chars().collect()).unwrap_or_default();
                    match key.vk {
                        // F1: its next character
                        0x70 => {
                            if at == line.len() && at < last.len() {
                                line.push(last[at]);
                            }
                            at = (at + 1).min(line.len());
                        }
                        // F3: the rest of it
                        0x72 => {
                            if line.len() < last.len() {
                                let from = line.len();
                                line.extend(&last[from..]);
                            }
                            at = line.len();
                        }
                        // F5: all of it
                        _ => {
                            if !last.is_empty() {
                                line = last;
                                at = line.len();
                            }
                        }
                    }
                }
                // F7: the lines of history, newest last, under the prompt
                0x76 if !key.ctrl => {
                    // a list to choose from: Up and Down move, Enter runs the line, Right or Left
                    // brings it up to be changed, Esc leaves
                    match self.menu(sh, hin, &line) {
                        Some((chosen, run)) => {
                            line = chosen;
                            at = line.len();
                            if run {
                                pending = Some(Key { ch: '\r', vk: 0x0D, ctrl: false, shift: false });
                            }
                        }
                        None => return Input::Eof,
                    }
                }
                // F2: the line before, from here up to a character; F4: delete from here up to one
                0x71 | 0x73 if !key.ctrl => {
                    let Some(to) = next_key(hin) else { return Input::Eof };
                    if to.ch >= ' ' {
                        if key.vk == 0x71 {
                            let last: Vec<char> = sh.history.last().map(|l| l.chars().collect()).unwrap_or_default();
                            if let Some(p) = last.iter().skip(at + 1).position(|c| *c == to.ch) {
                                let piece = last[at..at + 1 + p].to_vec();
                                let n = piece.len();
                                line.splice(at..(at + n).min(line.len()), piece);
                                at += n;
                            }
                        } else if let Some(p) = line.iter().skip(at + 1).position(|c| *c == to.ch) {
                            line.drain(at..at + 1 + p);
                        }
                    }
                }
                // F9: a line of history by its number
                0x78 if !key.ctrl => {
                    let mut number = String::new();
                    loop {
                        let label = format!("(history number) {number}");
                        let total = cells(&label);
                        self.show(&label, total, total);
                        let Some(k) = next_key(hin) else { return Input::Eof };
                        match k.vk {
                            0x0D => break,
                            0x1B => {
                                number.clear();
                                break;
                            }
                            0x08 => {
                                number.pop();
                            }
                            _ if k.ch.is_ascii_digit() && number.len() < 9 => number.push(k.ch),
                            _ => {}
                        }
                    }
                    if let Some(entry) = number.parse::<usize>().ok().and_then(|n| sh.history.get(n.wrapping_sub(1))) {
                        line = entry.chars().collect();
                        at = line.len();
                    }
                }
                // F8: back through the lines that begin with what is typed (as Up does here)
                0x77 if !key.ctrl => {
                    pending = Some(Key { ch: '\0', vk: 0x26, ctrl: false, shift: false });
                    continue;
                }
                0x09 => {
                    let head: String = line[..at].iter().collect();
                    if let Some(new) = comp.complete(sh, &head, key.shift, false) {
                        let new: Vec<char> = new.chars().collect();
                        let n = new.len();
                        line.splice(..at, new);
                        at = n;
                    }
                    self.draw(sh, &line, at, false);
                    continue;
                }
                _ if key.ch >= ' ' && key.ch != '\x7f' && !key.ctrl => {
                    line.insert(at, key.ch);
                    at += 1;
                    plain_insert = true;
                }
                _ => continue,
            }
            walk = None;
            // text that is being pasted arrives a key at a time: draw once it is all in
            let mut waiting = 0u32;
            if plain_insert && unsafe { GetNumberOfConsoleInputEvents(hin, &mut waiting) } != 0 && waiting > 1 {
                let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
                let mut n = 0u32;
                if unsafe { PeekConsoleInputW(hin, &mut rec, 1, &mut n) } != 0
                    && n == 1
                    && rec.EventType == KEY_EVENT
                    && rec.key.uChar >= 32
                {
                    continue;
                }
            }
            self.draw(sh, &line, at, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\x1b' {
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn painting_keeps_the_text() {
        let sh = Shell::new();
        let mut ed = Editor { colour: true, ..Default::default() };
        for line in [
            "echo \"a b\" %PATH% | find \"x\" > out.txt",
            "nosuchcommand123 a && dir",
            "rem all of this",
            "ls -la 'it is' ^& x",
            "100% sure ! ok",
            "",
            "   ",
            "(echo a) & @echo b",
            "\"C:\\Program Files\\x\" y",
        ] {
            let chars: Vec<char> = line.chars().collect();
            assert_eq!(plain(&ed.paint(&sh, &chars)), line);
        }
        let chars: Vec<char> = "echo hi | nosuchcommand123".chars().collect();
        let painted = ed.paint(&sh, &chars);
        assert!(painted.starts_with(&format!("{GOOD}echo")), "{painted:?}");
        assert!(painted.contains(&format!("{BAD}nosuchcommand123")), "{painted:?}");
    }

    #[test]
    fn hints_come_from_history() {
        let mut sh = Shell::new();
        sh.history = vec!["git status".to_string(), "git push".to_string(), "dir".to_string()];
        assert_eq!(Editor::hint(&sh, "git"), " push");
        assert_eq!(Editor::hint(&sh, "git s"), "tatus");
        assert_eq!(Editor::hint(&sh, "dir"), "");
        assert_eq!(Editor::hint(&sh, ""), "");
    }
}
