//! The line editor of a dressed window. The console's own editor (which cmd.exe uses, and which this
//! shell uses under /D) can show a line only as it was typed; this one reads the keys itself, so it can
//! colour the command as it is typed, offer the rest of a line from history, search history backwards,
//! keep history from one window to the next, and take the keys a Linux terminal takes.

use crate::complete::{Completer, Input};
use crate::io;
use crate::shell::Shell;
use crate::terminal::{extent, joins, Meter};
use crate::win::*;
use std::collections::VecDeque;
use std::sync::Mutex;

const CTRL: u32 = 0x8 | 0x4;
const ALT: u32 = 0x2 | 0x1;
const SHIFT: u32 = 0x10;
/// lines of history kept in the file
const KEPT: usize = 2000;

#[derive(Clone, Copy)]
struct Key {
    ch: char,
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
}

impl Key {
    /// A key by its number, pressed by itself.
    fn bare(vk: u16) -> Key {
        Key { ch: '\0', vk, ctrl: false, alt: false, shift: false }
    }

    /// Whether it types a character.
    fn types(&self) -> bool {
        self.ch >= ' ' && self.ch != '\x7f' && !self.ctrl && !self.alt
    }
}

/// The first of the keys waiting to be read that `f` has an answer for. Keys going up, the mouse and the
/// like are passed over.
fn ahead<T>(h: HANDLE, f: impl Fn(&KEY_EVENT_RECORD) -> Option<T>) -> Option<T> {
    let mut recs: [INPUT_RECORD; 64] = unsafe { std::mem::zeroed() };
    let mut n = 0u32;
    if unsafe { PeekConsoleInputW(h, recs.as_mut_ptr(), recs.len() as u32, &mut n) } == 0 {
        return None;
    }
    recs[..n as usize].iter().filter(|r| r.EventType == KEY_EVENT && (r.key.bKeyDown != 0 || composed(&r.key))).find_map(|r| f(&r.key))
}

/// Whether this is Alt let go after a character was typed by its number. The console also passes on
/// characters that way that the keyboard does not have.
fn composed(k: &KEY_EVENT_RECORD) -> bool {
    k.bKeyDown == 0 && k.wVirtualKeyCode == 0x12 && k.uChar != 0
}

/// Whether a key does nothing by itself: Shift and its like, and the digits of a number typed with Alt.
fn silent(k: &KEY_EVENT_RECORD) -> bool {
    k.uChar == 0
        && (matches!(k.wVirtualKeyCode, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91)
            || (matches!(k.wVirtualKeyCode, 0x60..=0x69) && k.dwControlKeyState & ALT != 0))
}

/// Whether more text is on its way: what is pasted arrives a key at a time.
fn text_waits(h: HANDLE) -> bool {
    ahead(h, |k| (k.uChar >= 32).then_some(())).is_some()
}

/// Whether the tab just read stands in front of pasted text rather than being pressed: a word follows at once.
fn indents(h: HANDLE) -> bool {
    ahead(h, |k| (!matches!(k.uChar, 9 | 32) && !silent(k)).then_some(k.uChar > 32)) == Some(true)
}

/// The text on the clipboard.
fn clipboard() -> Option<String> {
    type Open = unsafe extern "system" fn(isize) -> BOOL;
    type Get = unsafe extern "system" fn(u32) -> isize;
    type Close = unsafe extern "system" fn() -> BOOL;
    type Lock = unsafe extern "system" fn(isize) -> *const u16;
    type Unlock = unsafe extern "system" fn(isize) -> BOOL;
    type Any = *const std::ffi::c_void;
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
        let open = std::mem::transmute::<Any, Open>(open);
        let get = std::mem::transmute::<Any, Get>(get);
        let close = std::mem::transmute::<Any, Close>(close);
        let lock = std::mem::transmute::<Any, Lock>(lock);
        let unlock = std::mem::transmute::<Any, Unlock>(unlock);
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
                while n < 1 << 20 && *p.add(n) != 0 {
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

/// Text to paste, as lines. Line endings at its end are left off: nothing pasted runs by itself.
fn pasted_lines(text: &str) -> VecDeque<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.trim_end_matches('\n').split('\n').map(|l| l.chars().filter(|c| *c == '\t' || !c.is_control()).collect()).collect()
}

// ---- history ---------------------------------------------------------------------------------------

/// Where history is kept: the file CMDRS_HISTFILE names, else `.cmdrs_history` in the user's folder.
fn history_file() -> Option<String> {
    get_env("CMDRS_HISTFILE").filter(|f| !f.is_empty()).or_else(|| crate::dress::home_file(".cmdrs_history"))
}

/// Try something with the history file, and for up to `wait` milliseconds again while another window, which
/// cuts it back, has it to itself.
fn patient<T>(wait: u64, mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let start = unsafe { GetTickCount64() };
    loop {
        let done = f();
        let busy = done.as_ref().is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32));
        if !busy || unsafe { GetTickCount64() } - start >= wait {
            return done;
        }
        unsafe { Sleep(5) };
    }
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
        trim(&file);
    }
}

/// Cut the history file back to its newest lines. Nobody can add to it meanwhile (`save` waits). It is
/// done in the file itself: while a new one takes its place there is an instant without any, and a line
/// another window adds just then is lost. This cannot lose one wherever it stops, as the lines move towards
/// the beginning: what is not there yet is still where it was. The end is cut off last.
fn trim(file: &str) {
    use std::io::{Read, Seek, Write};
    use std::os::windows::fs::OpenOptionsExt;
    // 1: others may read it
    let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).share_mode(1).open(file) else { return };
    let mut bytes = Vec::new();
    if f.read_to_end(&mut bytes).is_err() {
        return;
    }
    let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').filter(|l| !matches!(*l, b"" | b"\r")).collect();
    let mut kept = lines[lines.len().saturating_sub(KEPT)..].join(&b'\n');
    kept.push(b'\n');
    if kept.len() < bytes.len() && f.rewind().and_then(|()| f.write_all(&kept)).and_then(|()| f.sync_data()).is_ok() {
        let _ = f.set_len(kept.len() as u64);
    }
}

/// Lines that could not be written to the file yet.
static UNSAVED: Mutex<String> = Mutex::new(String::new());

/// Note a line that was run: in memory and at the end of the file. A line that repeats the last one, or
/// begins with a blank (as in bash: "not this one"), is not noted.
pub fn remember(sh: &mut Shell, line: &str) {
    if line.starts_with(' ') || line.trim().is_empty() || sh.history.last().is_some_and(|l| l == line) || line.contains(['\r', '\n']) {
        return;
    }
    sh.history.push(line.to_string());
    sh.recovery.remember(line);
    if let Some(file) = history_file() {
        save(&file, line);
    }
}

fn save(file: &str, line: &str) {
    let mut unsaved = UNSAVED.lock().unwrap();
    // a file that could not be opened last time is not waited for at every command
    let wait = if unsaved.is_empty() { 500 } else { 0 };
    unsaved.push_str(line);
    unsaved.push('\n');
    write_out(file, &mut unsaved, wait);
}

/// Add the lines not written yet to the file. They are kept for the next time if it cannot be had.
fn write_out(file: &str, unsaved: &mut String, wait: u64) {
    use std::io::Write;
    // in one piece, so that the lines of two windows do not mix
    let added = patient(wait, || std::fs::OpenOptions::new().append(true).create(true).open(file))
        .and_then(|mut f| f.write_all(unsaved.as_bytes()));
    if added.is_ok() || unsaved.len() > 1 << 20 {
        unsaved.clear();
    }
}

/// Forget it all, the file too.
pub fn forget(sh: &mut Shell) {
    sh.history.clear();
    sh.recovery.clear_history();
    if let Some(file) = history_file() {
        UNSAVED.lock().unwrap().clear();
        let _ = patient(500, || std::fs::write(&file, ""));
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
    /// Only a suggestion actually offered on screen can be accepted.
    offered: String,
    colour: bool,
    /// a key that was held down, and how many more times it counts
    held: Option<(Key, u16)>,
    /// what was cut last, for Ctrl+Y
    cut: Vec<char>,
    /// pasted lines still to come, one for each prompt
    queued: VecDeque<String>,
    /// how many cells into the line the cursor was put, as the console counted them
    into: i64,
}

/// One character on from `at`, or back. A letter with its accents and an emoji of several parts are one.
fn step(line: &[char], at: usize, forward: bool) -> usize {
    let mut meter = Meter::new(true);
    let mut before = 0;
    for (k, c) in line.iter().enumerate() {
        let inside = meter.add(*c).1;
        if inside {
            continue;
        }
        if forward && k > at {
            return k;
        }
        if k < at {
            before = k;
        }
    }
    if forward {
        line.len()
    } else {
        before
    }
}

fn blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn word_left(line: &[char], mut k: usize) -> usize {
    while k > 0 && blank(line[k - 1]) {
        k -= 1;
    }
    while k > 0 && !blank(line[k - 1]) {
        k -= 1;
    }
    k
}

fn word_right(line: &[char], mut k: usize) -> usize {
    while k < line.len() && blank(line[k]) {
        k += 1;
    }
    while k < line.len() && !blank(line[k]) {
        k += 1;
    }
    k
}

/// The last word of a line. Quotes keep one together.
fn last_word(line: &str) -> &str {
    let line = line.trim_end();
    let mut quoted = false;
    let mut from = 0;
    for (k, c) in line.char_indices() {
        quoted ^= c == '"';
        if blank(c) && !quoted {
            from = k + 1;
        }
    }
    &line[from..]
}

/// The line as it is shown, and where in that the cursor is: a tab as blanks up to the next stop, any other
/// control character as ^X, so that none of them reaches the terminal.
fn visible(line: &[char], at: usize, column: usize, width: usize) -> (Vec<char>, usize) {
    let mut out = Vec::with_capacity(line.len());
    let mut cursor = None;
    for (k, &c) in line.iter().enumerate() {
        if k == at {
            cursor = Some(out.len());
        }
        match c {
            '\t' => {
                let used = (column + extent(out.iter().copied(), column, width, true)) % width;
                out.extend(std::iter::repeat_n(' ', 8 - used % 8));
            }
            '\0'..='\x1f' | '\x7f' => out.extend(['^', char::from(c as u8 ^ 0x40)]),
            '\u{80}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => out.push('?'),
            c => out.push(c),
        }
    }
    let cursor = cursor.unwrap_or(out.len());
    (out, cursor)
}

/// As much of `text` as fits in `room` cells, with dots where it was cut.
fn clip(text: &str, room: usize, joined: bool) -> String {
    if extent(text.chars(), 0, usize::MAX, joined) <= room {
        return text.to_string();
    }
    if room < 8 {
        return String::new();
    }
    let mut meter = Meter::new(joined);
    let mut used = 0;
    let mut out = String::new();
    for c in text.chars() {
        used += meter.add(c).0;
        if used > room - 3 {
            break;
        }
        out.push(c);
    }
    out.push_str("...");
    out
}

/// The length in bytes of the first `n` characters of text with colours in it.
fn coloured(text: &str, n: usize) -> usize {
    let mut left = n;
    let mut escape = false;
    for (k, c) in text.char_indices() {
        if escape {
            escape = !c.is_ascii_alphabetic();
        } else if c == '\x1b' {
            escape = true;
        } else if left == 0 {
            return k;
        } else {
            left -= 1;
        }
    }
    text.len()
}

impl Editor {
    /// The next key that was pressed. None: the console is gone.
    fn next_key(&mut self, h: HANDLE) -> Option<Key> {
        if let Some((key, left)) = self.held.take() {
            self.held = (left > 1).then_some((key, left - 1));
            return Some(key);
        }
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
            if (k.bKeyDown == 0 && !composed(&k)) || silent(&k) {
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
            // AltGr is Ctrl and Alt together, and types a character
            let state = k.dwControlKeyState;
            let (ctrl, alt) = (state & CTRL != 0, state & ALT != 0 && k.bKeyDown != 0);
            let key = Key { ch, vk: k.wVirtualKeyCode, ctrl: ctrl && !alt, alt: alt && !ctrl, shift: state & SHIFT != 0 };
            // a key held down while nobody was reading comes once, with a count
            if k.wRepeatCount > 1 && high == 0 {
                self.held = Some((key, k.wRepeatCount - 1));
            }
            return Some(key);
        }
    }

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
        crate::terminal::cursor().map(|(at, width, _)| (at, width))
    }

    fn go(cell: i64, width: i64) {
        let cell = cell.max(0);
        unsafe { SetConsoleCursorPosition(io::stdout(), COORD { x: (cell % width) as i16, y: (cell / width) as i16 }) };
    }

    /// Put text where the line is, with the cursor between `before` and `after`, `cursor` cells into it. It
    /// takes `total` cells. What was there before is wiped.
    fn show(&mut self, before: &str, after: &str, cursor: usize, total: usize) {
        let Some((_, width)) = Editor::place() else { return };
        Editor::go(self.origin, width);
        if before.is_ascii() && after.is_ascii() {
            let mut text = String::with_capacity(before.len() + after.len() + 16);
            text.push_str(before);
            text.push_str(after);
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
            self.into = cursor as i64;
            return;
        }
        // no table has the width every console gives every character: the console is asked where it got to
        io::out(before);
        let Some(here) = self.settle(cursor) else { return };
        let into = here - self.origin;
        Editor::go(here, width);
        io::out(&format!("{after}{OFF}"));
        let Some(end) = self.settle(into.max(0) as usize + total.saturating_sub(cursor)) else { return };
        Editor::go(end, width);
        io::out("\x1b[J");
        Editor::go(self.origin + into, width);
        self.into = into;
    }

    /// Where the cursor is after text that should have taken `cells` cells from the beginning of the line. At
    /// the bottom of the buffer the screen moves up under the line, by whole rows, and its beginning with it.
    fn settle(&mut self, cells: usize) -> Option<i64> {
        let (mut here, width, height) = crate::terminal::cursor()?;
        if here % width == width - 1 {
            // in the last cell, or past it and waiting there: a blank and a step back tell
            io::out(" \x08");
            let (then, ..) = crate::terminal::cursor()?;
            if then % width == 0 {
                here = then;
            }
        }
        if here / width == height - 1 {
            let rows = (self.origin + cells as i64 - here + width / 2).div_euclid(width);
            self.origin -= rows.max(0) * width;
        }
        Some(here)
    }

    /// The rest of the line in history that best fits what has been typed. Not just the newest: a line
    /// that has been run often wins over one run once, and a line run lately counts for more than an
    /// old one. Of equal fits the newest wins.
    fn hint<'h>(sh: &'h Shell, text: &str) -> &'h str {
        if text.is_empty() {
            return sh.recovery.suggestion();
        }
        // A bare option prefix says nothing about which flag the user wants.
        let current = text.rsplit([' ', '\t', '|', '&', '(']).next().unwrap_or("");
        if matches!(current, "-" | "--") {
            return "";
        }
        // how many of the newest lines count double
        const LATELY: usize = 200;
        let mut best: Option<(&str, usize, usize)> = None;
        let mut seen: std::collections::HashMap<&str, (usize, usize)> = std::collections::HashMap::new();
        let len = sh.history.len();
        for (k, h) in sh.history.iter().enumerate() {
            let Some(rest) = h.strip_prefix(text) else { continue };
            if rest.is_empty() || rest.chars().any(char::is_control) {
                continue;
            }
            // Leave the next option to Tab until a specific prefix is typed, unless the line goes on to say
            // what it is for (python -m http.server, git commit -m fix): that is a command, not just flags.
            let next = text.ends_with([' ', '\t']) || rest.starts_with(' ');
            if next && rest.split([' ', '\t']).all(|w| w.is_empty() || w.starts_with('-')) {
                continue;
            }
            let e = seen.entry(h.as_str()).or_insert((0, 0));
            e.0 += if len - k <= LATELY { 2 } else { 1 };
            e.1 = k;
        }
        for (h, (score, last)) in seen {
            if best.is_none_or(|(_, s, l)| (score, last) > (s, l)) {
                best = Some((h, score, last));
            }
        }
        let rest = best.map_or("", |(h, _, _)| &h[text.len()..]);
        if current.starts_with('-') && !rest.starts_with(' ') {
            rest.split(' ').next().unwrap_or("")
        } else {
            rest
        }
    }

    fn draw(&mut self, sh: &Shell, line: &[char], at: usize, with_hint: bool) {
        let Some((_, across)) = Editor::place() else { return };
        // a line taller than the window is written from the top of it
        self.origin = self.origin.max(0);
        let (column, width) = ((self.origin % across) as usize, across as usize);
        let (shown, mark) = visible(line, at, column, width);
        let mut painted = self.paint(sh, &shown);
        let mut after = painted.split_off(coloured(&painted, mark));
        let text: String = line.iter().collect();
        let note = match self.queued.len() {
            0 => String::new(),
            1 => "  (1 more pasted line, Ctrl+C drops it)".to_string(),
            n => format!("  ({n} more pasted lines, Ctrl+C drops them)"),
        };
        let mut hint = match (with_hint && at == line.len(), note.is_empty()) {
            (false, _) => "",
            (true, true) => Editor::hint(sh, &text),
            (true, false) => &note,
        };
        if hint.contains(char::is_control) {
            hint = "";
        }
        let joined = self.joined(across, shown.iter().all(char::is_ascii) && hint.is_ascii());
        let cells = |part: &[char]| extent(part.iter().copied(), column, width, joined);
        let (cursor, mut total) = (cells(&shown[..mark]), cells(&shown));
        // a hint may go on for two more rows, and never pushes the line itself out of the window
        let rows = ((column + total) / width + 3).min(io::console_height());
        let seen = clip(hint, (rows * width).saturating_sub(column + total + 1), joined);
        self.offered.clear();
        if !seen.is_empty() {
            if self.colour {
                after.push_str(DIM);
            }
            after.push_str(&seen);
            total = extent(shown.iter().copied().chain(seen.chars()), column, width, joined);
            if note.is_empty() {
                self.offered.push_str(hint);
            }
        }
        self.show(&painted, &after, cursor, total);
    }

    /// Whether letters and their accents share a cell here. That takes a try on the screen, so it is made
    /// only for text that is not `plain`.
    fn joined(&self, width: i64, plain: bool) -> bool {
        plain || {
            Editor::go(self.origin, width);
            joins()
        }
    }

    /// A line of its own in place of the one being typed: what is asked for, and what was found.
    fn status(&mut self, label: &str, colour: &str, found: &str) {
        let Some((_, across)) = Editor::place() else { return };
        self.origin = self.origin.max(0);
        let (column, width) = ((self.origin % across) as usize, across as usize);
        let found: Vec<char> = found.chars().collect();
        let found: String = visible(&found, 0, 0, width).0.into_iter().collect();
        let joined = self.joined(across, label.is_ascii() && found.is_ascii());
        let cells = |text: &str| extent(text.chars(), column, width, joined);
        let room = (io::console_height().min(3) * width).saturating_sub(column + cells(label) + 1);
        let found = clip(&found, room, joined);
        let total = cells(&format!("{label}{found}"));
        let shown = if self.colour { format!("{colour}{label}{OFF}{found}") } else { format!("{label}{found}") };
        self.show(&shown, "", total, total);
    }

    /// Ctrl+R: look back through history for a line that has what is typed in it, in capitals or not.
    /// Returns the line chosen and the key that ended the search, if that key is still to be acted on.
    fn search(&mut self, sh: &Shell, hin: HANDLE, line: &[char]) -> Option<(Vec<char>, Option<Key>)> {
        let mut query = String::new();
        let mut from = sh.history.len();
        let mut found: Option<usize> = None;
        let mut failed = false;
        let again = |query: &str, below: usize| {
            let query = query.to_lowercase();
            (0..below.min(sh.history.len())).rev().find(|&k| sh.history[k].to_lowercase().contains(&query))
        };
        loop {
            let hit = found.map_or("", |k| sh.history[k].as_str());
            let (state, colour) = if failed { ("failed ", BAD) } else { ("", DIM) };
            self.status(&format!("({state}reverse-i-search)`{query}': "), colour, hit);
            let key = self.next_key(hin)?;
            match (key.vk, key.ch) {
                (0x52, _) if key.ctrl => {
                    // the one before
                    if let Some(k) = found {
                        match again(&query, k) {
                            Some(older) => {
                                found = Some(older);
                                from = older + 1;
                            }
                            None => failed = true,
                        }
                    }
                }
                (0x08, _) => {
                    query.pop();
                    from = sh.history.len();
                    found = if query.is_empty() { None } else { again(&query, from) };
                    failed = !query.is_empty() && found.is_none();
                }
                (0x1B, _) | (0x47, _) if key.vk == 0x1B || key.ctrl => return Some((line.to_vec(), None)),
                (0x43, _) if key.ctrl => return Some((line.to_vec(), None)),
                (_, c) if key.types() => {
                    query.push(c);
                    found = again(&query, from);
                    failed = found.is_none();
                }
                _ => {
                    let chosen: Vec<char> = if found.is_some() { hit.chars().collect() } else { line.to_vec() };
                    return Some((chosen, Some(key)));
                }
            }
        }
    }

    /// F7: the lines of history under the line, the newest in view, one of them marked. Returns the line to
    /// go on with and whether it is to be run at once.
    fn menu(&mut self, sh: &Shell, hin: HANDLE, line: &[char]) -> Option<(Vec<char>, bool)> {
        if sh.history.is_empty() {
            return Some((line.to_vec(), false));
        }
        let last = sh.history.len() - 1;
        let rows = io::console_height().saturating_sub(3).clamp(3, 15).min(last + 1);
        let mut top = last + 1 - rows;
        let mut chosen = last;
        self.draw(sh, line, line.len(), false);
        let (end, width) = Editor::place().unwrap_or((0, 80));
        // where the line begins, how many rows down it ends, and in which cell there
        let (column, below, after) = (self.origin % width, end / width - self.origin / width, end % width);
        let picked = loop {
            top = top.clamp((chosen + 1).saturating_sub(rows), chosen);
            let mut list = String::new();
            for (k, entry) in sh.history.iter().enumerate().skip(top).take(rows) {
                let entry: Vec<char> = entry.chars().collect();
                let entry: String = visible(&entry, 0, 7, usize::MAX).0.into_iter().collect();
                let entry = clip(&entry, (width as usize).saturating_sub(9), false);
                let (on, off) = if k == chosen { ("\x1b[7m", "\x1b[0m") } else { ("", "") };
                list.push_str(&format!("\r\n{on}{:>5}  {entry}{off}\x1b[K", k + 1));
            }
            // back up to the row the line ends on; the screen may have moved, so see where that is
            list.push_str(&format!("\x1b[{rows}A\r"));
            io::out(&list);
            if let Some((here, width)) = Editor::place() {
                self.origin = (here / width - below) * width + column;
                Editor::go(here + after, width);
            }
            let key = self.next_key(hin)?;
            match key.vk {
                0x26 => chosen = chosen.saturating_sub(1),
                0x28 => chosen = (chosen + 1).min(last),
                0x21 => chosen = chosen.saturating_sub(rows),
                0x22 => chosen = (chosen + rows).min(last),
                0x24 => chosen = 0,
                0x23 => chosen = last,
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

    /// Take part of the line out and keep it for Ctrl+Y. Cuts made one after the other (`more`) add up.
    fn take_out(&mut self, line: &mut Vec<char>, part: std::ops::Range<usize>, backwards: bool, more: bool) {
        let piece: Vec<char> = line.drain(part).collect();
        if !more && !piece.is_empty() {
            self.cut.clear();
        }
        let to = if backwards { 0 } else { self.cut.len() };
        self.cut.splice(to..to, piece);
    }

    /// Type the next pasted line where the console itself reads the answer ("More?"). Enter is left to the user.
    pub fn feed(&mut self) {
        type Write = unsafe extern "system" fn(HANDLE, *const INPUT_RECORD, u32, *mut u32) -> BOOL;
        let Some(line) = self.queued.pop_front() else { return };
        let write = lazy_fn("kernel32.dll", b"WriteConsoleInputW\0");
        if write.is_null() {
            return;
        }
        let mut keys: Vec<INPUT_RECORD> = line
            .encode_utf16()
            .map(|u| {
                let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
                rec.EventType = KEY_EVENT;
                (rec.key.bKeyDown, rec.key.wRepeatCount, rec.key.uChar) = (1, 1, u);
                rec
            })
            .collect();
        let mut n = 0u32;
        unsafe {
            // keys typed ahead, an Enter among them, come after the line
            let mut early: Vec<INPUT_RECORD> = vec![std::mem::zeroed(); 1024];
            if PeekConsoleInputW(io::stdin(), early.as_mut_ptr(), early.len() as u32, &mut n) != 0
                && n > 0
                && ReadConsoleInputW(io::stdin(), early.as_mut_ptr(), n, &mut n) != 0
            {
                keys.extend_from_slice(&early[..n as usize]);
            }
            let write = std::mem::transmute::<*const std::ffi::c_void, Write>(write);
            write(io::stdin(), keys.as_ptr(), keys.len() as u32, &mut n);
        }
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
        self.offered = sh.recovery.suggestion().to_owned();
        self.known.clear();
        self.aliases = crate::unix::alias_list(sh).into_iter().filter_map(|e| e.split_once('=').map(|x| x.0.to_string())).collect();
        let mut width = 80;
        (self.origin, width) = Editor::place().unwrap_or((self.origin, width));
        self.into = 0;
        let mut line: Vec<char> = self.queued.pop_front().unwrap_or_default().chars().collect();
        let mut at = line.len();
        // walking through history: which line is shown, and what had been typed before the walk began
        let mut walk: Option<usize> = None;
        let mut typed = String::new();
        let mut pending: Option<Key> = None;
        // whether there is something typed that has not been drawn
        let mut stale = !line.is_empty();
        // earlier states of the line, for Ctrl+Z, and the one the next change starts from
        let mut undo: Vec<(Vec<char>, usize)> = Vec::new();
        let mut state = (line.clone(), at);
        let mut typing = false;
        // whether the last key cut something; which line of history Alt+. took a word from, and where that is
        let mut cutting = false;
        let mut word: Option<(usize, usize)> = None;
        loop {
            let key = match pending.take() {
                Some(k) => k,
                None => {
                    if stale && self.held.is_none() && !text_waits(hin) {
                        self.draw(sh, &line, at, true);
                        stale = false;
                    }
                    match self.next_key(hin) {
                        Some(k) => k,
                        None => return Input::Eof,
                    }
                }
            };
            // Terminal hosts can resize/reflow the buffer while ReadConsoleInput
            // waits. Never apply a cell offset from the old width to a new row.
            if let Some((here, current_width)) = Editor::place() {
                if line.is_empty() || current_width != width {
                    // the cursor is where it was put, however the rows were laid out again
                    self.origin = here - if line.is_empty() { 0 } else { self.into };
                    width = current_width;
                }
            }
            if key.vk != 0x09 {
                comp.reset();
            }
            // one step back is a word typed, all that was pasted, or whatever else a key changed
            let types = key.types();
            let same = types && typing && (stale || at == 0 || !blank(line[at - 1]) || blank(key.ch));
            if !same {
                if line != state.0 {
                    undo.push(std::mem::replace(&mut state, (line.clone(), at)));
                    if undo.len() > 100 {
                        undo.remove(0);
                    }
                }
                state.1 = at;
            }
            typing = types;
            let more = std::mem::take(&mut cutting);
            let earlier = word.take();
            if types {
                // pasted text arrives a key at a time: it is drawn once it is all in
                self.offered.clear();
                line.insert(at, key.ch);
                at += 1;
                walk = None;
                stale = true;
                continue;
            }
            let text: String = line.iter().collect();
            let letter = if key.ctrl { key.vk } else { 0 };
            match key.vk {
                0x0D => {
                    self.draw(sh, &line, line.len(), false);
                    io::out("\r\n");
                    return Input::Line(text, true);
                }
                _ if letter == 0x43 => {
                    self.draw(sh, &line, line.len(), false);
                    io::out("^C");
                    self.queued.clear();
                    self.held = None;
                    return Input::Interrupted;
                }
                _ if letter == 0x44 && line.is_empty() => {
                    // Ctrl+D on an empty line: the end of the session, as in a Linux shell
                    io::out("exit\r\n");
                    return Input::Eof;
                }
                _ if key.vk == 0x2E || letter == 0x44 => {
                    let to = step(&line, at, true);
                    line.drain(at..to);
                }
                _ if letter == 0x57 || (key.vk == 0x08 && (key.ctrl || key.alt)) => {
                    let to = word_left(&line, at);
                    self.take_out(&mut line, to..at, true, more);
                    at = to;
                    cutting = true;
                }
                0x08 => {
                    let to = step(&line, at, false);
                    line.drain(to..at);
                    at = to;
                }
                // Alt and a letter: by words, as in bash
                _ if key.alt && key.ch > ' ' => match key.vk {
                    0x42 => at = word_left(&line, at),
                    0x46 => at = word_right(&line, at),
                    0x44 => {
                        let to = word_right(&line, at);
                        self.take_out(&mut line, at..to, false, more);
                        cutting = true;
                    }
                    // Alt+.: the last word of the line before, and pressed again that of the one before it
                    _ if key.ch == '.' => {
                        let (below, from) = earlier.unwrap_or((sh.history.len(), at));
                        word = earlier;
                        if let Some(k) = (0..below).rev().find(|k| !sh.history[*k].trim().is_empty()) {
                            let last: Vec<char> = last_word(&sh.history[k]).chars().collect();
                            let to = from + last.len();
                            line.splice(from..at, last);
                            at = to;
                            word = Some((k, from));
                        }
                    }
                    _ => continue,
                },
                0x25 => at = if key.ctrl { word_left(&line, at) } else { step(&line, at, false) },
                _ if letter == 0x42 => at = step(&line, at, false),
                // Ctrl+Home and Ctrl+End cut, as in the console's own editor
                _ if letter == 0x24 || letter == 0x55 => {
                    self.take_out(&mut line, 0..at, true, more);
                    at = 0;
                    cutting = true;
                }
                _ if letter == 0x23 || letter == 0x4B => {
                    let end = line.len();
                    self.take_out(&mut line, at..end, false, more);
                    cutting = true;
                }
                // Ctrl+Y puts back what was cut last; Ctrl+Z and Ctrl+_ undo the last change
                _ if letter == 0x59 => {
                    line.splice(at..at, self.cut.iter().copied());
                    at += self.cut.len();
                }
                _ if letter == 0x5A || key.ch == '\x1f' => {
                    if let Some(before) = undo.pop() {
                        (line, at) = before.clone();
                        state = before;
                    }
                }
                0x27 | 0x23 | 0x46 | 0x45 if key.vk == 0x27 || key.vk == 0x23 || key.ctrl => {
                    if at == line.len() {
                        // End, Ctrl+E and Ctrl+F are movement keys, even at the end.
                        if key.vk != 0x27 || self.offered.is_empty() {
                            continue;
                        }
                        let hint: Vec<char> = self.offered.chars().collect();
                        let take = if key.ctrl { word_right(&hint, 0) } else { hint.len() };
                        line.extend(&hint[..take]);
                        at = line.len();
                    } else if key.vk == 0x23 || key.vk == 0x45 {
                        at = line.len();
                    } else if key.vk == 0x27 && key.ctrl {
                        at = word_right(&line, at);
                    } else {
                        at = step(&line, at, true);
                    }
                }
                0x24 => at = 0,
                _ if letter == 0x41 => at = 0,
                _ if letter == 0x4C => {
                    io::out(&format!("\x1b[H\x1b[2J\x1b[3J{prompt}"));
                    self.origin = Editor::place().map_or(0, |p| p.0);
                }
                _ if letter == 0x56 => {
                    if let Some(text) = clipboard() {
                        // the first line goes in here; each of the others waits for a prompt of its own, and for Enter
                        let mut lines = pasted_lines(&text);
                        let new: Vec<char> = lines.pop_front().unwrap_or_default().chars().collect();
                        if let Some(last) = lines.back_mut() {
                            last.extend(line.drain(at..));
                        }
                        let n = new.len();
                        line.splice(at..at, new);
                        at += n;
                        lines.append(&mut self.queued);
                        self.queued = lines;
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
                    stale = false;
                    continue;
                }
                // PageUp and PageDown: the oldest line of history and the newest
                0x21 | 0x22 if !sh.history.is_empty() => {
                    if walk.is_none() {
                        typed = text.clone();
                    }
                    let k = if key.vk == 0x21 { 0 } else { sh.history.len() - 1 };
                    walk = Some(k);
                    line = sh.history[k].chars().collect();
                    at = line.len();
                    self.draw(sh, &line, at, false);
                    stale = false;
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
                                pending = Some(Key::bare(0x0D));
                            }
                        }
                        None => return Input::Eof,
                    }
                }
                // F2: the line before, from here up to a character; F4: delete from here up to one
                0x71 | 0x73 if !key.ctrl => {
                    let Some(to) = self.next_key(hin) else { return Input::Eof };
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
                        self.status(&format!("(history number) {number}"), "", "");
                        let Some(k) = self.next_key(hin) else { return Input::Eof };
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
                    pending = Some(Key::bare(0x26));
                    continue;
                }
                // the indentation of pasted text is text: there is no word here to complete
                0x09 if (at == 0 || blank(line[at - 1])) && indents(hin) => {
                    line.insert(at, '\t');
                    at += 1;
                    stale = true;
                    continue;
                }
                0x09 => {
                    walk = None;
                    comp.at_cursor(sh, &mut line, &mut at, key.shift);
                    self.draw(sh, &line, at, false);
                    stale = false;
                    continue;
                }
                _ => continue,
            }
            walk = None;
            self.draw(sh, &line, at, true);
            stale = false;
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

    #[test]
    fn hints_do_not_choose_options_or_emit_control_codes() {
        let mut sh = Shell::new();
        sh.history = ["ls --color=always -", "echo \x1b[2J"].map(String::from).to_vec();
        for prefix in ["ls", "ls ", "ls -", "ls --", "echo "] {
            assert_eq!(Editor::hint(&sh, prefix), "");
        }
        assert_eq!(Editor::hint(&sh, "ls --co"), "lor=always");
    }

    #[test]
    fn hints_go_on_with_options_that_lead_somewhere() {
        let mut sh = Shell::new();
        sh.history = ["python -m http.server", "git commit -m fix", "cargo build --release", "ls -la"].map(String::from).to_vec();
        for (typed, rest) in [
            ("python", " -m http.server"),
            ("python ", "-m http.server"),
            ("python -m", " http.server"),
            ("python -", ""),
            ("git commit", " -m fix"),
            ("git commit -m", " fix"),
            ("cargo build", ""),
            ("cargo build --r", "elease"),
            ("ls", ""),
        ] {
            assert_eq!(Editor::hint(&sh, typed), rest, "{typed:?}");
        }
    }

    #[test]
    fn characters_of_several_parts_are_one() {
        let line: Vec<char> = "ae\u{301}\u{1F468}\u{200d}\u{1F469}x\u{1F1F8}\u{1F1EA}\u{1F1EA}".chars().collect();
        let mut stops = vec![0];
        while *stops.last().unwrap() < line.len() {
            stops.push(step(&line, *stops.last().unwrap(), true));
        }
        assert_eq!(stops, [0, 1, 3, 6, 7, 9, 10]);
        let mut back = vec![line.len()];
        while *back.last().unwrap() > 0 {
            back.push(step(&line, *back.last().unwrap(), false));
        }
        back.reverse();
        assert_eq!(back, stops);
    }

    #[test]
    fn nothing_in_a_line_moves_the_terminal() {
        let show = |line: &str, at, column| {
            let line: Vec<char> = line.chars().collect();
            let (shown, cursor) = visible(&line, at, column, 80);
            (shown.into_iter().collect::<String>(), cursor)
        };
        assert_eq!(show("a\tb", 2, 2), ("a     b".to_string(), 6));
        assert_eq!(show("\x1b]0;x\x07\u{9b}y\u{202e}", 99, 0), ("^[]0;x^G?y?".to_string(), 11));
        assert_eq!(clip("echo \u{6f22}\u{6f22}\u{6f22}\u{6f22}", 11, true), "echo \u{6f22}...");
        assert_eq!(clip("echo hi", 7, true), "echo hi");
        assert_eq!(clip("echo hi there", 7, true), "");
        assert_eq!(coloured("\x1b[31mab\x1b[0mc", 2), 11);
    }

    #[test]
    fn words_and_pasted_lines() {
        assert_eq!(last_word("copy a \"b c.txt\" "), "\"b c.txt\"");
        assert_eq!(last_word("dir"), "dir");
        assert_eq!(pasted_lines("a\r\n\tb\x1b[2J\r\n\r\n"), ["a", "\tb[2J"]);
        assert_eq!(pasted_lines("one"), ["one"]);
        assert_eq!(pasted_lines("a\n\nb"), ["a", "", "b"]);
    }

    #[test]
    fn cutting_history_back_loses_no_line_of_another_window() {
        let file = std::env::temp_dir().join(format!("cmdrs-history-{}", std::process::id()));
        let file = file.to_str().unwrap();
        let mut old: String = (0..KEPT * 3).map(|i| format!("old {i}\n")).collect();
        old.insert_str(0, "not utf-8: ");
        let mut old = old.into_bytes();
        old[0] = 0xff;
        std::fs::write(file, &old).unwrap();
        std::thread::scope(|s| {
            let adding = s.spawn(|| (0..400).for_each(|i| save(file, &format!("new {i}"))));
            while !adding.is_finished() {
                trim(file);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        // lines the file could not be had for are late, not lost
        write_out(file, &mut UNSAVED.lock().unwrap(), 5000);
        trim(file);
        let text = String::from_utf8(std::fs::read(file).unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), KEPT);
        assert!(lines[KEPT - 400..].iter().enumerate().all(|(i, l)| *l == format!("new {i}")), "{:?}", &lines[KEPT - 5..]);
        assert_eq!(lines[0], format!("old {}", KEPT * 2 + 400));
        // where it cannot be written, nothing changes
        let held = std::fs::File::open(file).unwrap();
        std::fs::write(file, &old).unwrap();
        let mut read_only = std::fs::metadata(file).unwrap().permissions();
        read_only.set_readonly(true);
        std::fs::set_permissions(file, read_only.clone()).unwrap();
        trim(file);
        assert!(std::fs::read(file).unwrap() == old);
        drop(held);
        #[allow(clippy::permissions_set_readonly_false)]
        read_only.set_readonly(false);
        std::fs::set_permissions(file, read_only).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn hints_favour_what_is_used_often() {
        let mut sh = Shell::new();
        sh.history = ["cargo test", "cargo test", "cargo build", "cargo test", "cargo run"].map(String::from).to_vec();
        // run three times against once each: not the newest
        assert_eq!(Editor::hint(&sh, "cargo "), "test");
        // as often, the newest
        sh.history = ["git push", "git status"].map(String::from).to_vec();
        assert_eq!(Editor::hint(&sh, "git "), "status");
    }
}
