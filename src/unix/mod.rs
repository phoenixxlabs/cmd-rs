//! Unix commands that are part of the shell itself: ls, grep, sed, head, tail, wc, sort, find, ps, kill...
//!
//! They run when no real program of that name is installed (a `grep.exe` on PATH wins), so a name that
//! cmd.exe would answer with "is not recognized" does something useful instead. A few names that already
//! mean something to cmd (`find`, `sort`, `date`, `time`, `mkdir`) switch to their Unix meaning only at the
//! prompt, and only when the arguments are plainly Unix ones.
//!
//! Text goes through unchanged: lines are matched as UTF-8 (or the console code page when they are not
//! valid UTF-8), UTF-16 files are read as text, and CRLF line endings are kept as they are.

/// The options of a command, or out with the error code when they are wrong.
macro_rules! options {
    ($cmd:expr, $tail:expr, $valued:expr, $numbers:expr) => {
        match opts($cmd, $tail, $valued, $numbers) {
            Ok(o) => o,
            Err(code) => return code,
        }
    };
}

/// An input opened for reading, or a complaint and on to the next one.
macro_rules! source {
    ($out:expr, $cmd:expr, $name:expr, $text:expr, $r:ident) => {
        match Source::open($name, $text) {
            Ok(s) => s,
            Err(e) => {
                $r = $out.fail($cmd, &e);
                continue;
            }
        }
    };
}

pub mod regex;

mod awk;
mod awkrun;
mod diff;
mod extra;
mod files;
mod grep;
pub(crate) mod largest;
pub(crate) mod maintenance;
mod pager;
mod sys;
mod text;

pub use sys::alias_list;

use crate::bridge::to_windows;
use crate::io;
use crate::shell::{console_cp, Shell};
use crate::win::*;
use std::borrow::Cow;
use std::ptr::{null, null_mut};

/// One word of a command line, with its quotes taken off.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub text: String,
    pub quoted: bool,
}

/// Whether an apostrophe begins a quotation, given the text before it and after it on the line. One
/// inside a word is a letter of it (don't, it's) unless the word is an option (`-d','`), and so is one
/// that nothing closes. The parser asks the same question, so both read a line the same way.
pub fn opens_quote(before: &[char], after: &[char]) -> bool {
    if !after.contains(&'\'') {
        return false;
    }
    let word_start = before.iter().rposition(|c| matches!(c, ' ' | '\t')).map_or(0, |p| p + 1);
    let in_word = before.last().is_some_and(|c| c.is_alphanumeric()) && after.first().is_some_and(|c| c.is_alphanumeric());
    !in_word || before.get(word_start) == Some(&'-')
}

/// Split the text after a command name the way a Unix shell would: blanks separate, "double" and
/// 'single' quotes group and are removed, and `\"` inside double quotes is a quote.
pub fn split(tail: &str) -> Vec<Arg> {
    let c: Vec<char> = tail.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut started) = (false, false);
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            ' ' | '\t' => {
                if started {
                    out.push(Arg { text: std::mem::take(&mut cur), quoted });
                    started = false;
                    quoted = false;
                }
            }
            '"' | '\'' => {
                let apostrophe = ch == '\'' && !opens_quote(&c[..i], &c[i + 1..]);
                started = true;
                if apostrophe {
                    cur.push(ch);
                } else {
                    quoted = true;
                    i += 1;
                    while i < c.len() && c[i] != ch {
                        if ch == '"' && c[i] == '\\' && c.get(i + 1) == Some(&'"') {
                            i += 1;
                        }
                        cur.push(c[i]);
                        i += 1;
                    }
                }
            }
            _ => {
                cur.push(ch);
                started = true;
            }
        }
        i += 1;
    }
    if started {
        out.push(Arg { text: cur, quoted });
    }
    out
}

/// Options and operands, as getopt would sort them.
pub struct Opts {
    flags: Vec<(String, Option<String>)>,
    pub args: Vec<Arg>,
}

impl Opts {
    pub fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }
    pub fn any(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.has(n))
    }
    /// The value of an option, the last time it was given.
    pub fn val(&self, names: &[&str]) -> Option<&str> {
        self.flags.iter().rev().find(|(n, _)| names.contains(&n.as_str())).and_then(|(_, v)| v.as_deref())
    }
    pub fn vals(&self, names: &[&str]) -> Vec<&str> {
        self.flags.iter().filter(|(n, _)| names.contains(&n.as_str())).filter_map(|(_, v)| v.as_deref()).collect()
    }
    /// A number given to an option; `Err` names what was wrong with it.
    pub fn num(&self, names: &[&str]) -> Result<Option<usize>, String> {
        match self.val(names) {
            None => Ok(None),
            Some(v) => v.trim().parse().map(Some).map_err(|_| format!("invalid number: '{v}'")),
        }
    }
    /// Digits given as options of their own: `grep -3`.
    pub fn digits(&self) -> Option<usize> {
        let d: String = self
            .flags
            .iter()
            .filter(|(n, v)| v.is_none() && n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
            .map(|(n, _)| n.as_str())
            .collect();
        d.parse().ok()
    }
    pub fn texts(&self) -> Vec<String> {
        self.args.iter().map(|a| a.text.clone()).collect()
    }
}

/// What a word like `-5` is.
#[derive(PartialEq, Clone, Copy)]
pub enum Numbers {
    /// single-letter options like any others
    Flags,
    /// `-n 5`, as head and tail read it
    Count,
    /// an operand: a negative number
    Operands,
}

/// `valued` names the options that take a value, short and long alike. A name ending in `?` takes a
/// value only when one is attached (`-i.bak`).
pub fn getopt(args: Vec<Arg>, valued: &[&str], numbers: Numbers) -> Result<Opts, String> {
    let mut o = Opts { flags: Vec::new(), args: Vec::new() };
    let mut it = args.into_iter();
    let mut done = false;
    let optional = |name: &str| valued.iter().any(|v| v.strip_suffix('?') == Some(name));
    while let Some(a) = it.next() {
        if done || !a.text.starts_with('-') || a.text.len() == 1 {
            o.args.push(a);
            continue;
        }
        if a.text == "--" {
            done = true;
            continue;
        }
        if let Some(long) = a.text.strip_prefix("--") {
            let (name, mut value) = match long.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (long.to_string(), None),
            };
            if value.is_none() && valued.contains(&name.as_str()) {
                value = Some(it.next().ok_or(format!("option '--{name}' requires an argument"))?.text);
            }
            o.flags.push((name, value));
            continue;
        }
        let body = &a.text[1..];
        if body.chars().all(|c| c.is_ascii_digit() || c == '.') {
            match numbers {
                Numbers::Count => {
                    o.flags.push(("n".into(), Some(body.to_string())));
                    continue;
                }
                Numbers::Operands => {
                    o.args.push(a);
                    continue;
                }
                Numbers::Flags => {}
            }
        }
        let chars: Vec<char> = body.chars().collect();
        let mut k = 0;
        while k < chars.len() {
            let name = chars[k].to_string();
            let rest: String = chars[k + 1..].iter().collect();
            if optional(&name) {
                o.flags.push((name, Some(rest)));
                break;
            }
            if valued.contains(&name.as_str()) {
                let value = if rest.is_empty() { it.next().ok_or(format!("option requires an argument -- '{name}'"))?.text } else { rest };
                o.flags.push((name, Some(value)));
                break;
            }
            o.flags.push((name, None));
            k += 1;
        }
    }
    Ok(o)
}

/// The options of a command, or its complaint already printed.
pub fn opts(cmd: &str, tail: &str, valued: &[&str], numbers: Numbers) -> Result<Opts, i32> {
    getopt(split(tail), valued, numbers).map_err(|e| {
        io::errln(&format!("{cmd}: {e}"));
        2
    })
}

/// For commands that run another command (`xargs -n 2 grep -n x`): the options stop at the first word
/// that is not one, and the rest is that command, left alone.
pub fn leading(cmd: &str, tail: &str, valued: &[&str]) -> Result<(Opts, Vec<Arg>), i32> {
    let mut args = split(tail);
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "--" {
            i += 1;
            break;
        }
        if !t.starts_with('-') || t.len() == 1 {
            break;
        }
        let takes_next = match t.strip_prefix("--") {
            Some(long) => valued.contains(&long),
            None => t[1..].chars().position(|c| valued.contains(&c.to_string().as_str())).is_some_and(|p| p + 2 == t.chars().count()),
        };
        i += if takes_next { 2 } else { 1 };
    }
    let rest = args.split_off(i.min(args.len()));
    match getopt(args, valued, Numbers::Flags) {
        Ok(o) => Ok((o, rest)),
        Err(e) => {
            io::errln(&format!("{cmd}: {e}"));
            Err(2)
        }
    }
}

/// A number with an optional K, M or G after it.
pub fn size(s: &str) -> Option<u64> {
    let t = s.trim();
    let (digits, mult) = match t.chars().last()? {
        'k' | 'K' => (&t[..t.len() - 1], 1u64 << 10),
        'm' | 'M' => (&t[..t.len() - 1], 1 << 20),
        'g' | 'G' => (&t[..t.len() - 1], 1 << 30),
        _ => (t, 1),
    };
    digits.parse::<u64>().ok().map(|n| n.saturating_mul(mult))
}

/// 1536 -> "1.5K", the way `ls -h` and `du -h` write sizes.
pub fn human(n: u64) -> String {
    const UNITS: [&str; 6] = ["", "K", "M", "G", "T", "P"];
    if n < 1024 {
        return n.to_string();
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    // one decimal below ten, rounded up as GNU does
    if (v * 10.0).ceil() / 10.0 < 10.0 {
        format!("{:.1}{}", (v * 10.0).ceil() / 10.0, UNITS[u])
    } else {
        format!("{}{}", v.ceil() as u64, UNITS[u])
    }
}

/// Shell-style matching of a name: `*`, `?` and `[a-z]`.
pub fn wild(p: &[char], s: &[char], icase: bool) -> bool {
    let same = |a: char, b: char| a == b || (icase && a.to_lowercase().eq(b.to_lowercase()));
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        let mut ok = false;
        let mut advance = 1;
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    star = Some((pi, si));
                    pi += 1;
                    continue;
                }
                '?' => ok = true,
                '[' => {
                    // a class, if it closes; otherwise an ordinary bracket
                    let mut k = pi + 1;
                    let negated = matches!(p.get(k), Some('!') | Some('^'));
                    if negated {
                        k += 1;
                    }
                    let first = k;
                    let mut hit = false;
                    let mut closed = false;
                    while k < p.len() {
                        if p[k] == ']' && k > first {
                            closed = true;
                            break;
                        }
                        if k + 2 < p.len() && p[k + 1] == '-' && p[k + 2] != ']' {
                            hit |= (p[k]..=p[k + 2]).contains(&s[si])
                                || (icase && s[si].to_lowercase().any(|l| (p[k]..=p[k + 2]).contains(&l)));
                            k += 3;
                        } else {
                            hit |= same(p[k], s[si]);
                            k += 1;
                        }
                    }
                    if closed {
                        ok = hit != negated;
                        advance = k + 1 - pi;
                    } else {
                        ok = s[si] == '[';
                    }
                }
                c => ok = same(c, s[si]),
            }
        }
        if ok {
            pi += advance;
            si += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

pub fn wild_str(pattern: &str, name: &str, icase: bool) -> bool {
    wild(&pattern.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>(), icase)
}

/// The files a wildcard stands for, in name order. `*` and `?` may be in any part of the path; a leading
/// dot has to be asked for, as on Unix. Nothing found: the word stays as it was typed.
pub fn glob(pattern: &str) -> Vec<String> {
    let p = pattern.replace('/', "\\");
    if !p.contains(['*', '?']) {
        return vec![p];
    }
    let parts: Vec<&str> = p.split('\\').collect();
    let mut found: Vec<String> = vec![String::new()];
    for (k, part) in parts.iter().enumerate() {
        let last = k + 1 == parts.len();
        let mut next = Vec::new();
        if !part.contains(['*', '?']) {
            for f in &found {
                next.push(format!("{f}{part}{}", if last { "" } else { "\\" }));
            }
        } else {
            let pat: Vec<char> = part.chars().collect();
            for f in &found {
                let Ok(it) = Find::new(&format!("{}*", if f.is_empty() { ".\\" } else { f })) else { continue };
                let mut names: Vec<(String, bool)> = it
                    .filter(|e| !e.is_dots() && (pat[0] == '.' || !e.name.starts_with('.')))
                    .filter(|e| wild(&pat, &e.name.chars().collect::<Vec<_>>(), true))
                    .map(|e| (e.name.clone(), e.is_dir()))
                    .collect();
                names.sort_by_key(|(n, _)| n.to_lowercase());
                for (n, dir) in names {
                    if last {
                        next.push(format!("{f}{n}"));
                    } else if dir {
                        next.push(format!("{f}{n}\\"));
                    }
                }
            }
        }
        found = next;
    }
    if found.is_empty() {
        vec![p]
    } else {
        found
    }
}

/// Operands as file names: Linux-style paths become Windows ones and unquoted wildcards are expanded.
pub fn operands(args: &[Arg]) -> Vec<String> {
    let mut out = Vec::new();
    for a in args {
        let path = if a.text == "-" { a.text.clone() } else { to_windows(&a.text) };
        if !a.quoted && path.contains(['*', '?']) {
            out.extend(glob(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// File operands, or standard input when there are none.
pub fn inputs(args: &[Arg]) -> Vec<String> {
    let f = operands(args);
    if f.is_empty() {
        vec!["-".to_string()]
    } else {
        f
    }
}

/// A Windows error the way these commands word it.
pub fn os_error(code: u32) -> String {
    match code {
        2 | 3 | 123 | 161 => "No such file or directory".to_string(),
        5 => "Permission denied".to_string(),
        80 | 183 => "File exists".to_string(),
        145 => "Directory not empty".to_string(),
        267 => "Not a directory".to_string(),
        _ => error_text(code).trim_end().to_string(),
    }
}

/// `dir` + `name`, whatever the folder ends with.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir.ends_with(['\\', '/', ':']) {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

/// The last part of a path.
pub fn base_name(p: &str) -> &str {
    let t = p.trim_end_matches(['\\', '/']);
    t.rsplit(['\\', '/', ':']).next().unwrap_or(t)
}

/// What is in a folder, in name order. Never `.` and `..`.
pub fn list(dir: &str) -> Result<Vec<Entry>, u32> {
    let mut v: Vec<Entry> = match Find::new(&join(dir, "*")) {
        Ok(it) => it.filter(|e| !e.is_dots()).collect(),
        // the root of an empty drive has not even the dot entries
        Err(ERROR_FILE_NOT_FOUND) => Vec::new(),
        Err(code) => return Err(code),
    };
    v.sort_by_cached_key(|e| e.name.to_lowercase());
    Ok(v)
}

/// A junction or a symbolic link: something to step over, not into. (Other reparse points, such as the
/// folders of a cloud drive, are ordinary folders to walk.)
pub fn is_link(path: &str, attr: u32) -> bool {
    attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && crate::builtin::dir::reparse_target(path).is_some()
}

/// Lines with their endings kept apart: `(text, "\r\n" | "\n" | "")`.
pub struct Lines<'a> {
    data: &'a [u8],
}

impl<'a> Lines<'a> {
    pub fn new(data: &'a [u8]) -> Lines<'a> {
        Lines { data }
    }
}

/// A line and its ending, apart.
pub fn cut_eol(line: &[u8]) -> (&[u8], &[u8]) {
    let cut = if line.ends_with(b"\r\n") {
        line.len() - 2
    } else if line.ends_with(b"\n") {
        line.len() - 1
    } else {
        line.len()
    };
    line.split_at(cut)
}

impl<'a> Iterator for Lines<'a> {
    type Item = (&'a [u8], &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        if self.data.is_empty() {
            return None;
        }
        let (line, rest) = match self.data.iter().position(|&b| b == b'\n') {
            Some(i) => self.data.split_at(i + 1),
            None => (self.data, &self.data[self.data.len()..]),
        };
        self.data = rest;
        Some(cut_eol(line))
    }
}

/// The line ending to give a line that has none: the one its file uses.
pub fn eol_of(data: &[u8]) -> &'static [u8] {
    match data.iter().position(|&b| b == b'\n') {
        Some(i) if i == 0 || data[i - 1] != b'\r' => b"\n",
        _ => b"\r\n",
    }
}

/// Bytes as text: UTF-8 when they are that, the console code page otherwise (as TYPE reads them).
pub fn decode(b: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(b) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => Cow::Owned(io::decode(b, console_cp())),
    }
}

/// Changed text back in the encoding of the line it came from.
pub fn recode(original: &[u8], text: &str) -> Vec<u8> {
    if std::str::from_utf8(original).is_ok() {
        text.as_bytes().to_vec()
    } else {
        io::encode(text, console_cp())
    }
}

/// UTF-16 with a byte-order mark (as Windows PowerShell writes files) as UTF-8; a UTF-8 mark is dropped.
pub fn as_text(raw: Vec<u8>) -> Vec<u8> {
    if raw.starts_with(&[0xFF, 0xFE]) && raw.len() % 2 == 0 {
        let wide: Vec<u16> = raw[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&wide).into_bytes();
    }
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return raw[3..].to_vec();
    }
    raw
}

/// One line of input.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    pub body: &'a [u8],
    /// its own ending: CR LF, LF, or nothing at the end of a file that stops short
    pub eol: &'static [u8],
    /// the ending to print after it: its own, or the one the lines before it had
    pub end: &'static [u8],
}

/// A file or standard input (`-`), read as it arrives: a line at a time for the filters, so that
/// `ping -t host | grep time` prints as it goes.
pub struct Source {
    h: HANDLE,
    owned: bool,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    /// a pipe or a console: more may come later
    live: bool,
    /// there is a NUL in the first block
    pub binary: bool,
    /// the ending of the lines read so far
    eol: &'static [u8],
}

impl Source {
    /// `text`: UTF-16 input is converted and a byte-order mark is skipped.
    pub fn open(name: &str, text: bool) -> Result<Source, String> {
        let (h, owned) = if name == "-" {
            (io::stdin(), false)
        } else {
            if is_dir(name) {
                return Err(format!("{name}: Is a directory"));
            }
            let h = unsafe {
                CreateFileW(
                    w(name).as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    null(),
                    OPEN_EXISTING,
                    0,
                    0,
                )
            };
            if h == INVALID_HANDLE_VALUE {
                return Err(format!("{name}: {}", os_error(last_error())));
            }
            (h, true)
        };
        let live = unsafe { GetFileType(h) } != FILE_TYPE_DISK;
        let mut s = Source { h, owned, buf: Vec::new(), pos: 0, eof: false, live, binary: false, eol: b"\r\n" };
        s.fill();
        if text && s.buf.starts_with(&[0xFF, 0xFE]) {
            while s.fill() {}
            s.buf = as_text(std::mem::take(&mut s.buf));
        } else if text && s.buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
            s.pos = 3;
        }
        s.binary = s.buf[..s.buf.len().min(8192)].contains(&0);
        Ok(s)
    }

    fn fill(&mut self) -> bool {
        if self.eof {
            return false;
        }
        const BLOCK: usize = 65536;
        let old = self.buf.len();
        self.buf.resize(old + BLOCK, 0);
        let mut n = 0u32;
        let ok = unsafe { ReadFile(self.h, self.buf[old..].as_mut_ptr(), BLOCK as u32, &mut n, null_mut()) };
        self.buf.truncate(old + n as usize);
        if ok == 0 || n == 0 {
            self.eof = true;
        }
        !self.eof
    }

    fn compact(&mut self) {
        if self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        } else if self.pos > (1 << 20) {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
    }

    /// The next line.
    pub fn line(&mut self) -> Option<Line<'_>> {
        self.compact();
        let mut scanned = self.pos;
        let end = loop {
            if let Some(i) = self.buf[scanned..].iter().position(|&b| b == b'\n') {
                break scanned + i + 1;
            }
            scanned = self.buf.len();
            if !self.fill() && scanned == self.buf.len() {
                if self.pos == self.buf.len() {
                    return None;
                }
                break self.buf.len();
            }
        };
        let line = &self.buf[self.pos..end];
        self.pos = end;
        let eol: &'static [u8] = if line.ends_with(b"\r\n") {
            b"\r\n"
        } else if line.ends_with(b"\n") {
            b"\n"
        } else {
            b""
        };
        if !eol.is_empty() {
            self.eol = eol;
        }
        Some(Line { body: &line[..line.len() - eol.len()], eol, end: self.eol })
    }

    /// Whatever has arrived, as it is.
    pub fn chunk(&mut self) -> Option<&[u8]> {
        self.compact();
        if self.pos == self.buf.len() && !self.fill() && self.pos == self.buf.len() {
            return None;
        }
        let c = &self.buf[self.pos..];
        self.pos = self.buf.len();
        Some(c)
    }

    /// Everything that is left.
    pub fn rest(mut self) -> Vec<u8> {
        while self.fill() {}
        self.buf.drain(..self.pos);
        std::mem::take(&mut self.buf)
    }

    /// Nothing more is waiting from a pipe or the keyboard: the moment to show what there is.
    pub fn idle(&self) -> bool {
        self.live && !self.buf[self.pos..].contains(&b'\n')
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CloseHandle(self.h) };
        }
    }
}

/// Everything in a file, or everything on standard input for `-`.
pub fn slurp(name: &str) -> Result<Vec<u8>, String> {
    Source::open(name, false).map(Source::rest)
}

/// The same as text: UTF-16 becomes UTF-8 and a byte-order mark goes.
pub fn text_of(name: &str) -> Result<Vec<u8>, String> {
    Source::open(name, true).map(Source::rest)
}

/// A file opened for writing: a new one, or the end of an old one.
pub fn create(name: &str, append: bool) -> Result<HANDLE, String> {
    let h = unsafe {
        CreateFileW(
            w(name).as_ptr(),
            if append { FILE_APPEND_DATA } else { GENERIC_WRITE },
            FILE_SHARE_READ,
            null(),
            if append { OPEN_ALWAYS } else { CREATE_ALWAYS },
            FILE_ATTRIBUTE_NORMAL,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(format!("{name}: {}", os_error(last_error())));
    }
    Ok(h)
}

pub fn write_file(name: &str, data: &[u8]) -> Result<(), String> {
    let h = create(name, false)?;
    let ok = io::write_bytes(h, data);
    let code = last_error();
    unsafe { CloseHandle(h) };
    if ok {
        Ok(())
    } else {
        Err(format!("{name}: {}", os_error(code)))
    }
}

/// Standard output. To a console it is written as text; anywhere else the bytes of a file go through
/// untouched (so `cat a.bin > b.bin` copies), and text of our own is in the console code page, as the
/// output of DIR is.
pub struct Out {
    h: HANDLE,
    pub console: bool,
    cp: u32,
    buf: Vec<u8>,
    /// the reader went away (`yes | head`): time to stop
    pub broken: bool,
}

impl Out {
    pub fn new() -> Out {
        let h = io::stdout();
        Out { h, console: io::is_console(h), cp: console_cp(), buf: Vec::with_capacity(8192), broken: false }
    }

    /// Bytes from a file, as they are.
    pub fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
        if self.buf.len() >= 16384 {
            self.write(false);
        }
    }
    /// Text of our own: names, numbers, messages.
    pub fn text(&mut self, s: &str) {
        if self.console || self.cp == CP_UTF8 || s.is_ascii() {
            self.bytes(s.as_bytes());
        } else {
            let e = io::encode(s, self.cp);
            self.bytes(&e);
        }
    }
    pub fn line(&mut self, s: &str) {
        self.text(s);
        self.bytes(b"\r\n");
    }
    pub fn flush(&mut self) {
        self.write(true);
    }
    /// A complaint, after what has been printed so far.
    pub fn fail(&mut self, cmd: &str, msg: &str) -> i32 {
        self.flush();
        fail(cmd, msg)
    }
    /// Stop now: the reader is gone or Ctrl+C was pressed.
    pub fn stop(&self) -> bool {
        self.broken || interrupted()
    }

    fn write(&mut self, all: bool) {
        if self.buf.is_empty() || self.broken {
            self.buf.clear();
            return;
        }
        if !self.console {
            self.broken = !io::write_bytes(self.h, &self.buf);
            self.buf.clear();
            return;
        }
        // whole lines only, so that no character is cut in two; each line is text in its own right
        let mut end = self.buf.len();
        if !all && self.buf.len() < (1 << 20) {
            end = self.buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            if end == 0 {
                return;
            }
        }
        let mut text = String::with_capacity(end);
        for piece in self.buf[..end].split_inclusive(|&b| b == b'\n') {
            text.push_str(&decode(piece));
        }
        self.broken = !io::write(self.h, &text);
        self.buf.drain(..end);
    }

    /// Colours are for a console that understands them, unless NO_COLOR says otherwise.
    pub fn colours(&self) -> bool {
        self.console && crate::terminal::enabled(self.h)
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        self.flush();
    }
}

pub fn fail(cmd: &str, msg: &str) -> i32 {
    crate::terminal::diagnostic(cmd, msg);
    1
}

/// Ctrl+C was pressed: long-running commands look at this and stop.
pub fn interrupted() -> bool {
    crate::shell::CTRL_C.load(std::sync::atomic::Ordering::SeqCst)
}

/// Wait, in slices short enough for Ctrl+C to end it. False when it did.
pub fn nap(ms: u64) -> bool {
    let end = unsafe { GetTickCount64() } + ms;
    loop {
        if interrupted() {
            return false;
        }
        let now = unsafe { GetTickCount64() };
        if now >= end {
            return true;
        }
        unsafe { Sleep((end - now).min(50) as u32) };
    }
}

/// A word as cmd needs it written to stay one word. (No more than that: `echo n=1` shows any quotes.)
pub fn quote(a: &str) -> String {
    if a.is_empty() || a.contains([' ', '\t', '&', '|', '<', '>', '^']) {
        format!("\"{a}\"")
    } else {
        a.to_string()
    }
}

/// Run words as a command: `time dir /s`, `xargs del`, `find -exec`. One quoted word with blanks in it is
/// a whole command line, pipes and all: `watch "dir | find /c ""x"""`.
pub fn run_words(sh: &mut Shell, words: &[Arg]) -> i32 {
    match words {
        [] => 0,
        [one] if one.quoted && one.text.contains([' ', '|', '&']) => sh.run_line(&one.text, &mut || None),
        [name, rest @ ..] => {
            let tail: String = rest.iter().map(|a| format!(" {}", quote(&a.text))).collect();
            sh.run_command(&quote(&name.text), &tail)
        }
    }
}

pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Days since 1970-01-01 for a date.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// The time now, as a file time.
pub fn now_ft() -> u64 {
    let mut f = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut f) };
    f.as_u64()
}

/// A file time as seconds since 1970.
pub fn unix_secs(ft: u64) -> i64 {
    (ft / 10_000_000) as i64 - 11_644_473_600
}

/// A file time as local wall-clock time, and how far that is from UTC in seconds.
pub fn local(ft: u64) -> (SYSTEMTIME, i64) {
    let st = local_time(ft);
    let secs = days_from_civil(st.wYear as i64, st.wMonth as i64, st.wDay as i64) * 86400
        + st.wHour as i64 * 3600
        + st.wMinute as i64 * 60
        + st.wSecond as i64;
    (st, secs - unix_secs(ft))
}

/// +0100, -0530
pub fn zone(offset: i64) -> String {
    format!("{}{:02}{:02}", if offset < 0 { '-' } else { '+' }, offset.abs() / 3600, offset.abs() % 3600 / 60)
}

/// 2026-12-10 12:34:56.123456700 +0000
pub fn full_stamp(ft: u64) -> String {
    let (st, off) = local(ft);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:07}00 {}",
        st.wYear,
        st.wMonth,
        st.wDay,
        st.wHour,
        st.wMinute,
        st.wSecond,
        ft % 10_000_000,
        zone(off)
    )
}

pub type Run = fn(&mut Shell, &str, &str) -> i32;

pub struct Cmd {
    pub name: &'static str,
    pub run: Run,
    pub usage: &'static str,
}

macro_rules! cmds {
    ($table:ident: $($name:literal => $run:path, $usage:literal;)*) => {
        pub static $table: &[Cmd] = &[$(Cmd { name: $name, run: $run, usage: $usage },)*];
    };
}

cmds! { COMMANDS:
    "alias" => sys::alias, "alias [name=command]\r\nShows the aliases, or defines one (a DOSKEY macro, which lasts as long as this window).";
    "apt" => sys::apt, "apt install|remove|search|show|list|update|upgrade [package]\r\nPasses the request to winget and shows the command it ran.";
    "apt-get" => sys::apt, "apt-get install|remove|update|upgrade [package]\r\nPasses the request to winget and shows the command it ran.";
    "awk" => awkrun::awk, "awk [-F separator] [-v name=value] [-f file | 'program'] [file...]\r\nRuns an awk program over the records of the files: pattern { action } rules, fields $1..$NF, arrays, functions, printf, getline, sub and gsub, and the usual gawk additions.";
    "base64" => text::base64, "base64 [-d] [-w columns] [file]\r\nEncodes to base64, or decodes with -d.";
    "basename" => files::basename, "basename path [suffix]\r\nThe last part of a path.";
    "battery" => maintenance::run, "battery\r\nShows power source and battery charge.";
    "cat" => text::cat, "cat [-n] [-b] [-s] [-A] [file...]\r\nWrites files (or standard input) to standard output. -n numbers the lines.";
    "chmod" => files::chmod, "chmod [-R] mode file...\r\nChanges what Windows has of the permission bits. The owner's w is the read-only attribute. A mode with nothing for group and others (600, 700, go-rwx) makes the file private: it is taken out of what its folder hands down and left to you alone, as an SSH key must be. A mode that gives them something (644, go+r) puts back what the folder hands down, if the file had been made private. x and the rest mean nothing here.";
    "clear" => sys::clear, "clear\r\nClears the screen.";
    "cmp" => extra::cmp, "cmp [-s] [-l] [-n bytes] file1 file2\r\nCompares two files byte by byte and says where they first differ.";
    "comm" => extra::comm, "comm [-1] [-2] [-3] file1 file2\r\nCompares two sorted files line by line: lines only in the first, only in the second, and in both.";
    "cp" => files::cp, "cp [-r] [-f] [-n] [-u] [-v] source... destination\r\nCopies files, and folders with -r.";
    "cut" => text::cut, "cut -f list [-d delimiter] [-s] | -c list | -b list [file...]\r\nSelects fields or characters from each line. A list is like 1,3-5,7-.";
    "df" => files::df, "df [-h] [-T]\r\nShows how full each drive is.";
    "diff" => diff::diff, "diff [-u] [-U lines] [-q] [-i] [-w] [-b] [-B] file1 file2\r\nShows the lines that differ between two files.";
    "dirname" => files::dirname, "dirname path\r\nA path without its last part.";
    "du" => files::du, "du [-s] [-h] [-a] [-c] [-b] [--apparent-size] [-d depth] [path...]\r\nShows how much room the files in folders take on the disk (whole clusters; what is really there for compressed, sparse and cloud files). -b and --apparent-size give the sizes of the files instead.";
    "egrep" => grep::grep, "egrep pattern [file...]\r\nThe same as grep -E.";
    "env" => sys::env, "env [-u name] [name=value...] [command]\r\nShows the environment, or runs a command with it changed.";
    "export" => sys::export, "export [name=value]\r\nSets an environment variable, or lists them all.";
    "false" => sys::falsy, "false\r\nDoes nothing, unsuccessfully.";
    "fgrep" => grep::grep, "fgrep text [file...]\r\nThe same as grep -F.";
    "file" => files::file, "file file...\r\nSays what kind of data a file holds.";
    "free" => sys::free, "free [-h] [-b] [-k] [-m] [-g]\r\nShows how much memory there is, how much is in use and how much is available; Swap is the page files.";
    "gedit" => sys::editor, "gedit [file]\r\nOpens the file in Notepad.";
    "grep" => grep::grep, "grep [-EFivnclLwxoqsrHh] [-A n] [-B n] [-C n] [-m n] [-e pattern] [-f file] [--include=glob] [--exclude=glob] [--exclude-dir=glob] [--color=when] pattern [file...]\r\nPrints the lines that match a regular expression.";
    "halt" => sys::power, "halt [--yes]\r\nShuts the computer down, after asking.";
    "head" => text::head, "head [-n lines] [-c bytes] [-q] [file...]\r\nThe first lines of each file (10 unless told otherwise). -n -5 is all but the last 5.";
    "hexdump" => text::xxd, "hexdump [-C] [-n length] [-s skip] [file]\r\nShows a file as hexadecimal bytes.";
    "history" => sys::history, "history\r\nShows the commands typed in this window.";
    "id" => sys::id, "id [-u] [-g] [-n] [-G]\r\nShows who you are and the groups you are in.";
    "ifconfig" => sys::ifconfig, "ifconfig\r\nPasses the request to ipconfig.";
    "kill" => sys::kill, "kill [-s signal | -signal] pid...\r\nEnds processes by number. Plain kill (TERM, and HUP, INT, QUIT) asks a program with a window to close, as its X would; a program with no window is ended. kill -9 (KILL) ends it at once. kill -0 only checks that the process exists.";
    "killall" => sys::killall, "killall [-9] name...\r\nCloses every process with that name: asked first if it has a window, ended at once with -9.";
    "la" => files::ls, "la [file...]\r\nThe same as ls -A.";
    "largest" => largest::run, "largest [--all | path ...] [-n COUNT] [-j THREADS] [--watch | --reuse] [--plain] [--min SIZE] [--allocated] [-b] [--progress | --quiet] [--mft | --raw]\r\nLists the 10 largest files under the current directory, by logical size.\r\nhelp, -h, -help, --help or /? shows this guide. all, -all or --all scans fixed local drives.\r\nLong options accept one or two dashes. Use largest -- all or largest -- help for literal paths.\r\n-n, --top COUNT sets the result count. -j, --threads COUNT sets workers. -q, --quiet hides progress.\r\nTry largest all -top 5 -min 1G or largest -all -reuse.\r\n--plain prints full paths without the table. Redirected output and -b always use tab-separated rows.\r\n--watch follows changes until Ctrl+C. Use directory roots.\r\n--reuse tracks changes between directory scans in this shell. largest --clear releases it.\r\nFor a fresh scan omit --reuse. Do not combine --reuse with --raw, --mft or --watch.\r\n--allocated ranks by storage allocated to the file instead of its logical length.\r\nUse -b or --bytes for bytes, --min 1G for at least 1 GiB (K/M/G), -n 1-10000, -j 1-32. Skips reparse points.\r\n--raw reads NTFS records directly on fixed drive roots with volume access. Falls back to a directory scan.\r\nWith -b --progress, --stream sends provisional rankings to stderr. CMDRS_LARGEST_NAME filters those scans by literal filename substring.\r\nProgress and timing go to stderr. --mft tries NTFS volume metadata for drive roots and falls back to walking.";
    "less" => pager::less, "less [-N] [-S] [file]\r\nShows text a screen at a time. Space and b page, arrows and j k scroll, g and G jump, / searches, n and N repeat, q quits.";
    "ll" => files::ls, "ll [file...]\r\nThe same as ls -alF.";
    "ln" => files::ln, "ln [-s] [-f] target link\r\nMakes a hard link, or a symbolic link with -s.";
    "ls" => files::ls, "ls [-l] [-a] [-A] [-h] [-t] [-S] [-X] [-r] [-R] [-1] [-d] [-F] [-p] [--color=when] [file...]\r\nLists files.";
    "man" => sys::man, "man command\r\nShows the help for a command.";
    "md5sum" => text::hashsum, "md5sum [-c] [file...]\r\nPrints the MD5 checksum of each file, or checks a list of them with -c.";
    "motd" => sys::motd, "motd\r\nShows the welcome again: who and when, and how the machine is. Your own words go in the file .cmdrs_motd of your folder; a file .hushlogin there, or CMDRS_WELCOME=0, keeps the welcome away when a window opens.";
    "mv" => files::mv, "mv [-f] [-n] [-v] source... destination\r\nMoves or renames files and folders.";
    "nano" => sys::editor, "nano [file]\r\nOpens the file in Notepad.";
    "nl" => text::nl, "nl [-b a|t] [-w width] [-s separator] [-v first] [file...]\r\nNumbers the lines (those that are not empty, unless -b a).";
    "nproc" => sys::nproc, "nproc\r\nThe number of processors.";
    "open" => sys::open, "open [file|folder|url]\r\nOpens something with the program registered for it.";
    "paste" => extra::paste, "paste [-d list] [-s] [file...]\r\nJoins the lines of files side by side, a tab between them.";
    "pgrep" => sys::pgrep, "pgrep [-l] [-a] [-x] [-f] [-i] pattern\r\nLists the processes whose name matches.";
    "pkill" => sys::killall, "pkill [-9] [-x] [-f] [-i] pattern\r\nCloses the processes whose name matches: asked first if they have a window, ended at once with -9.";
    "poweroff" => sys::power, "poweroff [--yes]\r\nShuts the computer down, after asking.";
    "printenv" => sys::env, "printenv [name...]\r\nShows the environment, or the value of the names given.";
    "printf" => text::printf, "printf format [argument...]\r\nFormats text: %s %d %u %x %X %o %c %f %e %g %b %% and the escapes \\n \\t \\r \\\\ \\xHH.";
    "ps" => sys::ps, "ps [-e | -A | aux | -ef] [-f] [-p pid]\r\nLists the processes of this console, or all of them.";
    "pwd" => files::pwd, "pwd\r\nThe current folder.";
    "readlink" => files::readlink, "readlink [-f] link\r\nWhere a symbolic link or junction points; with -f, the full path of any name.";
    "realpath" => files::realpath, "realpath path...\r\nThe full path of each name.";
    "reboot" => sys::power, "reboot [--yes]\r\nRestarts the computer, after asking.";
    "restartneeded" => maintenance::run, "restartneeded\r\nChecks whether Windows Update requires a restart.";
    "rev" => text::rev, "rev [file...]\r\nReverses the characters of each line.";
    "rm" => files::rm, "rm [-r] [-f] [-i] [-v] [-d] file...\r\nDeletes files, and folders with -r. A drive's root folder is refused.";
    "sed" => grep::sed, "sed [-n] [-E] [-i[suffix]] [-e script] [-f file] script [file...]\r\nEdits text line by line: s/re/new/flags d p q a i c y = n N h H g G x, with line numbers, $, /re/ and ranges as addresses, ! to negate and { } to group.";
    "seq" => text::seq, "seq [-s separator] [-w] [first [step]] last\r\nPrints a run of numbers.";
    "session" => crate::recovery::command, "session [list] | save NAME | restore [NAME] | undo | delete NAME | off\r\nAt the enhanced prompt, restore the last closed window or a named save. List shows closed windows and saved names.\r\nRecovers local folders, cd -, pushd and recent history suggestions. Never reruns commands or restores programs.\r\nClaude and Codex launches can offer a resume command. Right fills it and Enter runs it.\r\nNames use 1-32 letters, digits, - or _. The auto- prefix is reserved. Off discards this window's automatic checkpoint.\r\nSet CMDRS_RECOVERY=0 before launch to disable recovery. This is separate from /session.";
    "sha1sum" => text::hashsum, "sha1sum [-c] [file...]\r\nPrints the SHA-1 checksum of each file.";
    "sha256sum" => text::hashsum, "sha256sum [-c] [file...]\r\nPrints the SHA-256 checksum of each file.";
    "sha512sum" => text::hashsum, "sha512sum [-c] [file...]\r\nPrints the SHA-512 checksum of each file.";
    "sleep" => sys::sleep, "sleep number[s|m|h|d]...\r\nWaits. Fractions are fine.";
    "stat" => files::stat_cmd, "stat [-c format] file...\r\nShows a file's size, kind, owner and times.";
    "sudo" => sys::sudo, "sudo command\r\nRuns a command as administrator, in a window of its own.";
    "sysinfo" => maintenance::run, "sysinfo\r\nShows Windows version, CPU, memory, graphics and system disk space.";
    "tac" => text::tac, "tac [file...]\r\nPrints the lines last to first.";
    "tail" => text::tail, "tail [-n lines] [-c bytes] [-f] [-q] [file...]\r\nThe last lines of each file. -n +5 starts at line 5; -f keeps following.";
    "tee" => text::tee, "tee [-a] file...\r\nCopies standard input to standard output and to files.";
    "top" => sys::top, "top [-d seconds] [-n times] [-b] [-o %MEM]\r\nShows the busiest processes, looked at again every few seconds. q leaves, M sorts by memory, P by processor.";
    "touch" => files::touch, "touch [-c] [-a] [-m] [-r file] [-d date] [-t stamp] file...\r\nSets a file's time, creating the file if need be: to now, to another file's time (-r), to a date as date -d takes it (-d \"2 days ago\"), or to [[CC]YY]MMDDhhmm[.ss] (-t).";
    "tr" => text::tr, "tr [-d] [-s] [-c] set1 [set2]\r\nTranslates, squeezes or deletes characters: a-z, [:upper:], \\n.";
    "traceroute" => sys::traceroute, "traceroute host\r\nPasses the request to tracert.";
    "true" => sys::truthy, "true\r\nDoes nothing, successfully.";
    "unalias" => sys::alias, "unalias name\r\nRemoves an alias.";
    "uname" => sys::uname, "uname [-a] [-s] [-n] [-r] [-v] [-m] [-o]\r\nNames the system.";
    "uniq" => text::uniq, "uniq [-c] [-d] [-u] [-i] [-f fields] [-s chars] [-w chars] [input [output]]\r\nDrops repeated neighbouring lines.";
    "unset" => sys::unset, "unset name...\r\nRemoves environment variables.";
    "unzip" => sys::unzip, "unzip [-l] archive [-d folder]\r\nExtracts a zip file (through tar).";
    "update" => maintenance::run, "update [all|windows|apps|store|games] | update self [--check]\r\nChecks Windows, WinGet applications, Store matches and Steam flags without installing them.\r\nUpdate self checks GitHub or the PhoenixxLabs CDN. Type Y to install, or press Enter to decline.\r\nUse --check for a preview only. The new version starts in the next shell.\r\nExit 1 indicates a failed or incomplete operation, 2 invalid arguments.";
    "uptime" => sys::uptime, "uptime [-p] [-s]\r\nHow long the system has been running.";
    "vi" => sys::editor, "vi [file]\r\nOpens the file in Notepad.";
    "vim" => sys::editor, "vim [file]\r\nOpens the file in Notepad.";
    "watch" => sys::watch, "watch [-n seconds] command\r\nRuns a command again and again until Ctrl+C.";
    "wc" => text::wc, "wc [-l] [-w] [-c] [-m] [-L] [file...]\r\nCounts lines, words and bytes.";
    "wget" => sys::wget, "wget [-q] [-O file] url\r\nDownloads a file (through curl).";
    "which" => sys::which, "which [-a] command...\r\nSays what a command name would run.";
    "xargs" => text::xargs, "xargs [-n count] [-I text] [-d delimiter] [-0] [-t] [-r] [command...]\r\nRuns a command with arguments read from standard input.";
    "xdg-open" => sys::open, "xdg-open file|url\r\nOpens something with the program registered for it.";
    "xxd" => text::xxd, "xxd [-l length] [-s skip] [-c columns] [-p] [-u] [file]\r\nShows a file as hexadecimal bytes.";
    "yes" => text::yes, "yes [text]\r\nRepeats a line until stopped.";
    "zip" => sys::zip, "zip [-r] archive file...\r\nMakes a zip file (through tar). An archive that is already there is replaced.";
}

// Names that mean something to cmd.exe already. Their Unix meaning is tried only at the prompt, and only
// when the arguments are plainly Unix ones.
cmds! { OVERRIDES:
    "find" => files::find, "find [path...] [-name glob] [-iname glob] [-path glob] [-regex re] [-type f|d|l] [-maxdepth n] [-mindepth n] [-size [+-]n[ckMG]] [-mtime [+-]days] [-mmin [+-]minutes] [-newer file] [-empty] [! | -not] [-a] [-o] [( )] [-prune] [-print] [-print0] [-delete] [-quit] [-exec command {} ;]\r\nWalks folders and lists what matches. (FIND \"text\" is still the Windows command.)";
    "sort" => text::sort, "sort [-r] [-n] [-h] [-V] [-u] [-f] [-b] [-s] [-k field[,field]] [-t separator] [-o file] [file...]\r\nSorts lines, in the order of your language unless LC_ALL=C is set. (SORT with / switches is still the Windows command.)";
    "date" => sys::date, "date [-u] [-I] [-R] [-d date] [-r file] [+format]\r\nPrints the date: %Y %m %d %H %M %S %a %A %b %B %j %s %F %T %z and more. -d takes 2026-07-04, \"2026-07-04 12:00\", yesterday, \"2 days ago\", \"next month\", @seconds. (DATE alone is still the Windows command.)";
    "time" => sys::time, "time command\r\nRuns a command and says how long it took: on the clock (real), and in processor time (user, sys) for the command and the programs it started. (TIME alone is still the Windows command.)";
    "mkdir" => files::mkdir, "mkdir [-p] [-v] folder...\r\nMakes folders, with any missing parents.";
}

pub fn lookup(name: &str) -> Option<&'static Cmd> {
    COMMANDS.iter().chain(OVERRIDES.iter()).find(|c| c.name == name)
}

/// The names that only exist here, for Tab completion.
pub fn names() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|c| c.name)
}

fn dispatch(sh: &mut Shell, cmd: &Cmd, tail: &str) -> i32 {
    let args = split(tail);
    let help = if cmd.name == "largest" { largest::wants_help(&args) } else { args.iter().any(|a| !a.quoted && a.text == "--help") };
    let r = if help {
        crate::terminal::help(cmd.usage);
        0
    } else {
        (cmd.run)(sh, cmd.name, tail)
    };
    sh.errorlevel = r;
    r
}

/// A command that cmd.exe does not have and no program on PATH provides. `None`: not one of ours.
pub fn run(sh: &mut Shell, name: &str, tail: &str) -> Option<i32> {
    let lower = name.to_ascii_lowercase();
    if lower == "session" && (!sh.fancy || !sh.interactive || !sh.batch.is_empty()) {
        return None;
    }
    let cmd = COMMANDS.iter().find(|c| c.name == lower)?;
    Some(dispatch(sh, cmd, tail))
}

/// A cmd.exe name given plainly Unix arguments at the prompt: `find . -name x`, `sort -n`, `date +%F`,
/// `time cargo build`, `mkdir -p a/b`. `None` leaves the command to cmd's own meaning.
pub fn takes_over(sh: &mut Shell, name: &str, tail: &str) -> Option<i32> {
    Some(dispatch(sh, wanted(name, tail)?, tail))
}

/// Which of those commands a name and its arguments ask for, if any.
pub fn wanted(name: &str, tail: &str) -> Option<&'static Cmd> {
    if name.len() > 5 {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    let cmd = OVERRIDES.iter().find(|c| c.name == lower)?;
    let args = split(tail);
    let first = args.first();
    let dashed =
        |a: &Arg| !a.quoted && a.text.len() > 1 && a.text.starts_with('-') && !a.text[1..].starts_with(|c: char| c.is_ascii_digit());
    let wanted = match cmd.name {
        // Windows FIND wants a quoted string, after its switches; a path or an option first is the Unix one
        "find" => first.is_none_or(|a| {
            !a.quoted && !["/v", "/c", "/n", "/i", "/off", "/offline", "/?"].contains(&a.text.to_ascii_lowercase().as_str())
        }),
        // SORT's own switches are /R, /+3, /O file: without one of those the two commands ask for the same
        // thing, and this one copes with Unix line endings (SORT.EXE can take short ones for UTF-16)
        "sort" => !args.iter().any(|a| !a.quoted && a.text.starts_with('/') && !a.text[1..].contains('/')),
        "date" => first.is_some_and(|a| a.text.starts_with('+') || dashed(a)),
        // TIME takes a time of day or /T; anything else here is a command to be timed
        "time" => first.is_some_and(|a| !a.text.starts_with('/') && !a.text.starts_with(|c: char| c.is_ascii_digit())),
        "mkdir" => args.iter().any(dashed),
        _ => false,
    };
    wanted.then_some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        split(s).into_iter().map(|a| a.text).collect()
    }

    #[test]
    fn splitting() {
        assert_eq!(words(" -n 5  \"a b\" 'c d' e"), ["-n", "5", "a b", "c d", "e"]);
        assert_eq!(words("s/a/b/ don't"), ["s/a/b/", "don't"]);
        assert_eq!(words("\"say \\\"hi\\\"\" --x='y z'"), ["say \"hi\"", "--x=y z"]);
        assert_eq!(words("''"), [""]);
        assert_eq!(words("-d',' -f2 -t' ' it's 'a b'"), ["-d,", "-f2", "-t ", "it's", "a b"]);
        assert_eq!(words("s/it's/its/ O'Brien's"), ["s/it's/its/", "O'Brien's"]);
        assert_eq!(words("-e's/a/b/' x'y z'"), ["-es/a/b/", "x'y", "z'"]);
        assert!(split("\"-x\"")[0].quoted);
    }

    #[test]
    fn options() {
        let o = getopt(split("-n5 -c 3 --lines=7 -vq file -- -x"), &["n", "c", "lines"], Numbers::Flags).unwrap();
        assert_eq!(o.val(&["n"]), Some("5"));
        assert_eq!(o.val(&["c"]), Some("3"));
        assert_eq!(o.val(&["lines"]), Some("7"));
        assert!(o.has("v") && o.has("q"));
        assert_eq!(o.texts(), ["file", "-x"]);
        let o = getopt(split("-20 x"), &["n"], Numbers::Count).unwrap();
        assert_eq!(o.val(&["n"]), Some("20"));
        let o = getopt(split("-3 5"), &[], Numbers::Operands).unwrap();
        assert_eq!(o.texts(), ["-3", "5"]);
        assert!(getopt(split("-n"), &["n"], Numbers::Flags).is_err());
        let o = getopt(split("-i.bak -n x"), &["i?"], Numbers::Flags).unwrap();
        assert_eq!(o.val(&["i"]), Some(".bak"));
        assert!(o.has("n"));
        let o = getopt(split("-ni x"), &["i?"], Numbers::Flags).unwrap();
        assert_eq!(o.val(&["i"]), Some(""));
    }

    #[test]
    fn wildcards() {
        assert!(wild_str("*.rs", "main.rs", false));
        assert!(!wild_str("*.rs", "main.rc", false));
        assert!(wild_str("a?c*", "abcdef", false));
        assert!(wild_str("[a-c]x[!0-9]", "bxz", false));
        assert!(!wild_str("[a-c]x[!0-9]", "bx5", false));
        assert!(wild_str("*.TXT", "notes.txt", true));
        assert!(wild_str("**", "", false));
        assert!(wild_str("file[1].txt", "file1.txt", false));
        assert!(wild_str("a[b", "a[b", false));
    }

    #[test]
    fn lines_and_sizes() {
        let v: Vec<_> = Lines::new(b"a\r\nb\n\nc").collect();
        assert_eq!(v, [(&b"a"[..], &b"\r\n"[..]), (b"b", b"\n"), (b"", b"\n"), (b"c", b"")]);
        assert_eq!(eol_of(b"a\nb"), b"\n");
        assert_eq!(eol_of(b"a\r\nb"), b"\r\n");
        assert_eq!(size("3"), Some(3));
        assert_eq!(size("2K"), Some(2048));
        assert_eq!(size("x"), None);
        assert_eq!(human(999), "999");
        assert_eq!(human(1536), "1.5K");
        assert_eq!(human(10 << 20), "10M");
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote("ab"), "ab");
        assert_eq!(base_name("a\\b\\c.txt"), "c.txt");
        assert_eq!(base_name("a/b/"), "b");
        assert_eq!(join("a", "b"), "a\\b");
        assert_eq!(join("C:\\", "b"), "C:\\b");
    }
}
