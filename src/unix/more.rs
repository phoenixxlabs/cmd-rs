//! More of what a Unix user reaches for: mktemp, truncate, shuf, fold, strings, od, split, column, expr and
//! test. Each takes what its GNU (or util-linux, or binutils) namesake takes, or says that it does not.

use super::*;
use crate::terminal;
use std::collections::HashMap;
use std::io::Write;

/// Why a file operation of the standard library failed, in the words these commands use.
fn why(e: &std::io::Error) -> String {
    os_error(e.raw_os_error().unwrap_or(0) as u32)
}

/// Numbers nobody can foretell, as far as shuffling lines and naming temporary files needs them: the
/// standard library's own random keys, which the system gives it, stirred.
struct Dice(u64);

impl Dice {
    fn new() -> Dice {
        use std::hash::{BuildHasher, Hasher};
        Dice(std::collections::hash_map::RandomState::new().build_hasher().finish())
    }

    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (which is not 0), each as likely as any other.
    fn below(&mut self, n: u64) -> u64 {
        // the numbers at the top that do not make a whole round would favour the small ones
        let limit = u64::MAX - u64::MAX % n;
        loop {
            let x = self.next();
            if x < limit {
                return x % n;
            }
        }
    }
}

// ---- mktemp ----------------------------------------------------------------------------------------

/// A template taken apart: what stands before its run of X's, how many there are, and what follows.
fn template_parts<'a>(template: &'a str, suffix: Option<&'a str>) -> Result<(&'a str, usize, String), String> {
    let (stem, after) = match suffix {
        Some(_) if !template.ends_with('X') => return Err(format!("with --suffix, template '{template}' must end in X")),
        Some(s) => (template, s.to_string()),
        None => {
            let end = template.rfind('X').map_or(0, |i| i + 1);
            (&template[..end], template[end..].to_string())
        }
    };
    if after.contains(['/', '\\']) {
        return Err(format!("invalid suffix '{after}', contains directory separator"));
    }
    let count = stem.len() - stem.trim_end_matches('X').len();
    if count < 3 {
        return Err(format!("too few X's in template '{template}'"));
    }
    Ok((&stem[..stem.len() - count], count, after))
}

pub fn mktemp(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["p", "tmpdir?", "suffix"], Numbers::Flags, "d directory u dry-run q quiet t");
    let quiet = o.any(&["q", "quiet"]);
    let oops = |why: &str| {
        if !quiet {
            fail(cmd, why);
        }
        1
    };
    let words = o.texts();
    if words.len() > 1 {
        return fail(cmd, "too many templates");
    }
    // with no template, or when asked to, the file goes where temporary files go
    let in_temp = words.is_empty() || o.any(&["p", "tmpdir", "t"]);
    let template = words.first().map_or("tmp.XXXXXXXXXX".to_string(), |t| to_windows(t));
    let (head, count, after) = match template_parts(&template, o.val(&["suffix"])) {
        Ok(parts) => parts,
        Err(e) => return oops(&e),
    };
    let mut prefix = head.to_string();
    if in_temp {
        if o.has("t") && template.contains(['/', '\\']) {
            return oops(&format!("invalid template, '{template}', contains directory separator"));
        }
        if template.starts_with(['/', '\\']) || template.contains(':') {
            return oops(&format!("invalid template, '{template}'; with --tmpdir, it may not be absolute"));
        }
        let folder = match o.val(&["p", "tmpdir"]).filter(|d| !d.is_empty()) {
            Some(d) => to_windows(d),
            None => ["TMPDIR", "TEMP", "TMP"].iter().find_map(|v| get_env(v).filter(|d| !d.is_empty())).unwrap_or_else(|| ".".to_string()),
        };
        prefix = join(&folder, head);
    }
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let (folder, dry) = (o.any(&["d", "directory"]), o.any(&["u", "dry-run"]));
    let mut dice = Dice::new();
    let mut last = String::new();
    for _ in 0..100 {
        let random: String = (0..count).map(|_| LETTERS[dice.below(LETTERS.len() as u64) as usize] as char).collect();
        let name = format!("{prefix}{random}{after}");
        let real = exact(&name);
        // Made only if there is nothing of that name: what somebody else put there is never taken over.
        let made = if dry {
            if exists(&real) {
                continue;
            }
            Ok(())
        } else if folder {
            std::fs::create_dir(&*real)
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&*real).map(drop)
        };
        match made {
            Ok(()) => {
                Out::new().line(&name);
                return 0;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = why(&e),
            Err(e) => {
                last = why(&e);
                break;
            }
        }
    }
    oops(&format!("failed to create {} via template '{template}': {last}", if folder { "directory" } else { "file" }))
}

// ---- truncate --------------------------------------------------------------------------------------

/// The size a file is to have: `how` is the sign in front of the number that was asked for (`=` for none).
fn new_size(old: i64, how: char, amount: i64) -> Option<i64> {
    match how {
        '+' => old.checked_add(amount),
        '-' => Some(old.saturating_sub(amount).max(0)),
        '<' => Some(old.min(amount)),
        '>' => Some(old.max(amount)),
        '/' => Some(old - old % amount),
        '%' => old.checked_add((amount - old % amount) % amount),
        _ => Some(amount),
    }
}

pub fn truncate(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "size", "r", "reference"], Numbers::Flags, "c no-create");
    let asked = match o.val(&["s", "size"]) {
        None => None,
        Some(text) => {
            let t = text.trim_start();
            let (how, digits) = match t.chars().next() {
                Some(c @ ('+' | '-' | '<' | '>' | '/' | '%')) => (c, &t[1..]),
                _ => ('=', t),
            };
            match count(digits).and_then(|n| i64::try_from(n).ok()) {
                Some(0) if matches!(how, '/' | '%') => return fail(cmd, "division by zero"),
                Some(n) => Some((how, n)),
                None => return fail(cmd, &format!("Invalid number: '{text}'")),
            }
        }
    };
    let like = match o.val(&["r", "reference"]) {
        None => None,
        Some(name) => match stat(&exact(&to_windows(name))) {
            Some(e) => Some(i64::try_from(e.size).unwrap_or(i64::MAX)),
            None => return fail(cmd, &format!("cannot stat '{name}': No such file or directory")),
        },
    };
    match (asked, like) {
        (None, None) => return fail(cmd, "you must specify either '--size' or '--reference'"),
        (Some(('=', _)), Some(_)) => return fail(cmd, "you must specify a relative '--size' with '--reference'"),
        _ => {}
    }
    let names = operands(&o.args);
    if names.is_empty() {
        return fail(cmd, "missing file operand");
    }
    let create = !o.any(&["c", "no-create"]);
    let mut r = 0;
    for name in &names {
        let f = match std::fs::OpenOptions::new().write(true).create(create).open(&*exact(name)) {
            Ok(f) => f,
            // -c: a file that is not there is left alone, and that is no failure
            Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                r = fail(cmd, &format!("cannot open '{name}' for writing: {}", why(&e)));
                continue;
            }
        };
        let old = match (like, f.metadata()) {
            (Some(size), _) => size,
            (None, Ok(m)) => i64::try_from(m.len()).unwrap_or(i64::MAX),
            (None, Err(e)) => {
                r = fail(cmd, &format!("cannot fstat '{name}': {}", why(&e)));
                continue;
            }
        };
        let Some(new) = asked.map_or(Some(old), |(how, amount)| new_size(old, how, amount)) else {
            r = fail(cmd, &format!("overflow extending size of file '{name}'"));
            continue;
        };
        if let Err(e) = f.set_len(new as u64) {
            r = fail(cmd, &format!("failed to truncate '{name}' at {new} bytes: {}", why(&e)));
        }
    }
    r
}

// ---- shuf ------------------------------------------------------------------------------------------

/// `count` of the numbers below `n`, none of them twice, in an order that chance decides. Only the places
/// that were moved are remembered, so the three numbers out of a million million cost three.
fn drawn(n: u64, count: u64, dice: &mut Dice, mut each: impl FnMut(u64) -> bool) {
    let mut moved: HashMap<u64, u64> = HashMap::new();
    for k in 0..count.min(n) {
        let j = k + dice.below(n - k);
        let at_j = moved.get(&j).copied().unwrap_or(j);
        let at_k = moved.remove(&k).unwrap_or(k);
        if j != k {
            moved.insert(j, at_k);
        }
        if !each(at_j) {
            return;
        }
    }
}

pub fn shuf(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // More numbers than this are not shuffled at once: every one that was drawn has to be remembered.
    const MOST_AT_ONCE: u64 = 1 << 26;
    let o =
        options!(cmd, tail, &["n", "head-count", "o", "output", "i", "input-range"], Numbers::Flags, "e echo r repeat z zero-terminated");
    let mut most = None;
    for v in o.vals(&["n", "head-count"]) {
        if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
            return fail(cmd, &format!("invalid line count: '{v}'"));
        }
        // the smallest of them, and more than there could ever be is as many as there are
        most = Some(most.unwrap_or(u64::MAX).min(v.parse().unwrap_or(u64::MAX)));
    }
    let (repeat, zero) = (o.any(&["r", "repeat"]), o.any(&["z", "zero-terminated"]));
    let target = o.val(&["o", "output"]);
    if repeat && most.is_none() && target.is_some() {
        return fail(cmd, "-r without -n never ends, and a file that never ends cannot be written with -o");
    }
    let words = o.texts();
    let data;
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut end: &[u8] = if zero { b"\0" } else { b"\r\n" };
    let mut range = None;
    if let Some(text) = o.val(&["i", "input-range"]) {
        if o.any(&["e", "echo"]) {
            return fail(cmd, "cannot combine -e and -i options");
        }
        if let Some(extra) = words.first() {
            return fail(cmd, &format!("extra operand '{extra}'"));
        }
        let ends = text.split_once('-').and_then(|(lo, hi)| Some((lo.parse::<u64>().ok()?, hi.parse::<u64>().ok()?)));
        // from 5 to 4 is nothing, which is no mistake; from 5 to 3 is one
        match ends.and_then(|(lo, hi)| Some((lo, hi.checked_add(1)?.checked_sub(lo)?))) {
            Some(found) => range = Some(found),
            None => return fail(cmd, &format!("invalid input range: '{text}'")),
        }
    } else if o.any(&["e", "echo"]) {
        lines = words.iter().map(|w| w.as_bytes()).collect();
    } else {
        if let Some(extra) = words.get(1) {
            return fail(cmd, &format!("extra operand '{extra}'"));
        }
        data = match slurp(&inputs(&o.args).swap_remove(0)) {
            Ok(d) => d,
            Err(e) => return fail(cmd, &e),
        };
        if !zero {
            end = eol_of(&data);
        }
        lines = Lines::zero(&data, zero).map(|(body, _)| body).collect();
    }
    let n = range.map_or(lines.len() as u64, |(_, n)| n);
    if repeat && n == 0 && most != Some(0) {
        return fail(cmd, "no lines to repeat");
    }
    let wanted = if repeat { most.unwrap_or(u64::MAX) } else { most.unwrap_or(n).min(n) };
    if range.is_some() && !repeat && wanted > MOST_AT_ONCE {
        return fail(cmd, &format!("{wanted} numbers are too many to shuffle at once: -n takes some of them"));
    }
    let mut out = Out::new();
    let mut kept: Vec<u8> = Vec::new();
    let mut shown = 0u64;
    let mut show = |k: u64| {
        let number;
        let line = match range {
            Some((lo, _)) => {
                number = (lo + k).to_string();
                number.as_bytes()
            }
            None => lines[k as usize],
        };
        if target.is_some() {
            kept.extend_from_slice(line);
            kept.extend_from_slice(end);
        } else {
            out.bytes(line);
            out.bytes(end);
        }
        shown += 1;
        // now and then: has the reader gone, was Ctrl+C pressed?
        !shown.is_multiple_of(512) || !out.stop()
    };
    let mut dice = Dice::new();
    if repeat {
        let mut left = wanted;
        while left > 0 && show(dice.below(n)) {
            left -= 1;
        }
    } else {
        drawn(n, wanted, &mut dice, &mut show);
    }
    match target.map(|name| replace_file(&to_windows(name), &kept)) {
        Some(Err(e)) => fail(cmd, &e),
        _ => 0,
    }
}

// ---- fold ------------------------------------------------------------------------------------------

/// Where the next character of a line would end, in columns: a tab goes to the next stop, a backspace one
/// back, a carriage return to the start. With `bytes` every byte is a column.
fn column_after(column: usize, c: &[u8], bytes: bool) -> usize {
    if bytes {
        return column.saturating_add(c.len());
    }
    match c {
        [8] => column.saturating_sub(1),
        [b'\r'] => 0,
        [b'\t'] => (column / 8).saturating_add(1).saturating_mul(8),
        [_] => column.saturating_add(1),
        _ => column.saturating_add(std::str::from_utf8(c).map_or(1, terminal::width)),
    }
}

/// The characters of a line, none of them cut apart: a byte that is no UTF-8 is one by itself.
fn characters(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut i = 0;
    std::iter::from_fn(move || {
        let first = *line.get(i)?;
        let len = match first {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        let len = if line.len() >= i + len && std::str::from_utf8(&line[i..i + len]).is_ok() { len } else { 1 };
        i += len;
        Some(&line[i - len..i])
    })
}

/// One line in pieces no wider than `width`, `end` after each piece but the last. With `spaces` a piece
/// ends after the last blank that still fits, if there is one.
fn folded(line: &[u8], width: usize, bytes: bool, spaces: bool, end: &[u8], out: &mut impl FnMut(&[u8])) {
    let mut piece: Vec<u8> = Vec::new();
    let mut column = 0;
    for c in characters(line) {
        // until it has a place: the piece may have to be cut, at a blank and then once more
        loop {
            let after = column_after(column, c, bytes);
            // a character that is wider than a line by itself has to stand somewhere
            if after <= width || piece.is_empty() {
                piece.extend_from_slice(c);
                column = after;
                break;
            }
            let cut = match piece.iter().rposition(|b| matches!(b, b' ' | b'\t')) {
                Some(blank) if spaces => blank + 1,
                _ => piece.len(),
            };
            out(&piece[..cut]);
            out(end);
            piece.drain(..cut);
            column = characters(&piece).fold(0, |column, c| column_after(column, c, bytes));
        }
    }
    out(&piece);
}

pub fn fold(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["w", "width"], Numbers::Flags, "b bytes s spaces #");
    let digits = o.digits().map(|d| d.to_string());
    let width = match o.val(&["w", "width"]).or(digits.as_deref()) {
        None => 80,
        Some(v) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) && v.bytes().any(|b| b != b'0') => {
            v.parse().unwrap_or(usize::MAX)
        }
        Some(v) => return fail(cmd, &format!("invalid number of columns: '{v}'")),
    };
    let (bytes, spaces) = (o.any(&["b", "bytes"]), o.any(&["s", "spaces"]));
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, false, r);
        while let Some(line) = src.line() {
            folded(line.body, width, bytes, spaces, line.end, &mut |piece| out.bytes(piece));
            out.bytes(line.eol);
            if out.stop() {
                return r;
            }
        }
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

// ---- strings ---------------------------------------------------------------------------------------

/// What `strings` looks for, and how far it has come: the text is found as it arrives, so that a string of
/// any length, and a file of any size, is shown without being held.
struct Texts<'a> {
    least: usize,
    /// two bytes to a character, the first of them the high one or not; None for one byte
    wide: Option<bool>,
    /// -e S: the bytes above 127 are characters too
    eight: bool,
    /// -w: line feeds and their like are part of a string
    white: bool,
    radix: Option<char>,
    label: Option<String>,
    between: &'a [u8],
    /// the start of a string that is not yet long enough to be shown, and where it began
    held: Vec<u8>,
    start: u64,
    /// in a string that is being shown
    shown: bool,
    /// a byte that waits for the other half of its character
    rest: Vec<u8>,
}

impl Texts<'_> {
    fn printable(&self, b: u8) -> bool {
        matches!(b, 0x20..=0x7E | b'\t') || (self.eight && b >= 0x80) || (self.white && matches!(b, b'\n' | b'\r' | 0x0B | 0x0C))
    }

    /// Characters of a string, the first of them at `at`.
    fn take(&mut self, text: &[u8], at: u64, out: &mut dyn FnMut(&[u8])) {
        if self.shown {
            return out(text);
        }
        if self.held.is_empty() {
            self.start = at;
        }
        if self.held.len() + text.len() < self.least {
            return self.held.extend_from_slice(text);
        }
        if let Some(name) = &self.label {
            out(format!("{name}: ").as_bytes());
        }
        match self.radix {
            Some('o') => out(format!("{:7o} ", self.start).as_bytes()),
            Some('d') => out(format!("{:7} ", self.start).as_bytes()),
            Some(_) => out(format!("{:7x} ", self.start).as_bytes()),
            None => {}
        }
        out(&self.held);
        out(text);
        self.held.clear();
        self.shown = true;
    }

    /// What is no character ends a string.
    fn stop(&mut self, out: &mut dyn FnMut(&[u8])) {
        if self.shown {
            out(self.between);
        }
        self.shown = false;
        self.held.clear();
    }

    /// The next bytes of the file, the first of them at `base`.
    fn feed(&mut self, chunk: &[u8], base: u64, out: &mut dyn FnMut(&[u8])) {
        let Some(big) = self.wide else {
            let mut i = 0;
            while i < chunk.len() {
                let run = chunk[i..].iter().take_while(|b| self.printable(**b)).count();
                if run > 0 {
                    self.take(&chunk[i..i + run], base + i as u64, out);
                    i += run;
                } else {
                    self.stop(out);
                    i += 1;
                }
            }
            return;
        };
        // Two bytes at a time. After a pair that is no character the next try starts one byte on, not two:
        // the text may lie at an odd place.
        let mut all = std::mem::take(&mut self.rest);
        let base = base - all.len() as u64;
        all.extend_from_slice(chunk);
        let mut i = 0;
        while i + 2 <= all.len() {
            let (low, high) = if big { (all[i + 1], all[i]) } else { (all[i], all[i + 1]) };
            if high == 0 && self.printable(low) {
                self.take(&[low], base + i as u64, out);
                i += 2;
            } else {
                self.stop(out);
                i += 1;
            }
        }
        self.rest = all[i..].to_vec();
    }
}

pub fn strings(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -a: all of a file is looked at in any case
    let o = options!(
        cmd,
        tail,
        &["n", "bytes", "t", "radix", "e", "encoding", "s", "output-separator"],
        Numbers::Flags,
        "a all f print-file-name o w include-all-whitespace #"
    );
    let digits = o.digits().map(|d| d.to_string());
    let least = match o.val(&["n", "bytes"]).or(digits.as_deref()) {
        None => 4,
        Some(v) => match v.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => return fail(cmd, &format!("invalid minimum string length {v}")),
        },
    };
    let radix = match o.val(&["t", "radix"]) {
        None => o.has("o").then_some('o'),
        Some(r @ ("o" | "d" | "x")) => r.chars().next(),
        Some(other) => return fail(cmd, &format!("invalid radix '{other}': it is o, d or x")),
    };
    let (wide, eight) = match o.val(&["e", "encoding"]) {
        None | Some("s") => (None, false),
        Some("S") => (None, true),
        Some("l") => (Some(false), false),
        Some("b") => (Some(true), false),
        Some(other) => {
            return fail(cmd, &format!("invalid encoding '{other}': it is s, S, l or b (characters of four bytes are not looked for)"))
        }
    };
    let between = o.val(&["s", "output-separator"]).map_or(b"\r\n".to_vec(), |s| s.as_bytes().to_vec());
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, false, r);
        let mut texts = Texts {
            least,
            wide,
            eight,
            white: o.any(&["w", "include-all-whitespace"]),
            radix,
            label: o.any(&["f", "print-file-name"]).then(|| if name == "-" { "{standard input}".to_string() } else { name.clone() }),
            between: &between,
            held: Vec::new(),
            start: 0,
            shown: false,
            rest: Vec::new(),
        };
        let mut at = 0u64;
        while let Some(chunk) = src.chunk() {
            texts.feed(chunk, at, &mut |bytes| out.bytes(bytes));
            at += chunk.len() as u64;
            if out.stop() {
                return r;
            }
        }
        texts.stop(&mut |bytes| out.bytes(bytes));
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

// ---- od --------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Named,
    Char,
    Signed,
    Unsigned,
    Octal,
    Hex,
    Float,
}

/// One way of showing the bytes of a line.
#[derive(Debug, PartialEq)]
struct Field {
    shape: Shape,
    /// bytes to a number
    size: usize,
    /// the room the widest number takes
    width: usize,
    /// `z`: the bytes as text after the numbers
    text: bool,
    /// blanks to spread over a line, so that the numbers of every way stand under one another
    pad: usize,
}

/// The types in a word of `-t`: `x1`, `dS`, `fD`, `acz`, any number of them one after another.
fn od_types(word: &str, into: &mut Vec<Field>) -> Result<(), String> {
    let c: Vec<char> = word.chars().collect();
    let bad = || format!("invalid type string '{word}'");
    if c.is_empty() {
        return Err(bad());
    }
    let mut i = 0;
    while i < c.len() {
        let (shape, mut size): (Shape, usize) = match c[i] {
            'a' => (Shape::Named, 1),
            'c' => (Shape::Char, 1),
            'd' => (Shape::Signed, 4),
            'u' => (Shape::Unsigned, 4),
            'o' => (Shape::Octal, 4),
            'x' => (Shape::Hex, 4),
            'f' => (Shape::Float, 8),
            _ => return Err(bad()),
        };
        i += 1;
        if !matches!(shape, Shape::Named | Shape::Char) {
            let digits: String = c[i..].iter().take_while(|d| d.is_ascii_digit()).collect();
            let named = match (shape, c.get(i)) {
                (Shape::Float, Some('F')) => Some(4),
                (Shape::Float, Some('D')) => Some(8),
                (Shape::Float, Some('L')) => Some(16),
                (Shape::Float, _) => None,
                (_, Some('C')) => Some(1),
                (_, Some('S')) => Some(2),
                (_, Some('I')) => Some(4),
                (_, Some('L')) => Some(8),
                _ => None,
            };
            if !digits.is_empty() {
                i += digits.len();
                size = digits.parse().unwrap_or(0);
            } else if let Some(named) = named {
                i += 1;
                size = named;
            }
            let (fits, kind) = match shape {
                Shape::Float => (matches!(size, 4 | 8), "floating point"),
                _ => (matches!(size, 1 | 2 | 4 | 8), "integral"),
            };
            if !fits {
                return Err(format!("{}; this system doesn't provide a {size}-byte {kind} type", bad()));
            }
        }
        let text = c.get(i) == Some(&'z');
        i += usize::from(text);
        let by_size = |widths: [usize; 4]| widths[size.trailing_zeros() as usize];
        let width = match shape {
            Shape::Named | Shape::Char => 3,
            Shape::Octal => by_size([3, 6, 11, 22]),
            Shape::Signed => by_size([4, 6, 11, 20]),
            Shape::Unsigned => by_size([3, 5, 10, 20]),
            Shape::Hex => size * 2,
            Shape::Float if size == 4 => 15,
            Shape::Float => 24,
        };
        into.push(Field { shape, size, width, text, pad: 0 });
    }
    Ok(())
}

/// A number as C's %g writes it when it is given just the digits that tell the number from its neighbours:
/// `sci` is those digits with their power of ten (1.5e0), `least` the digits %g starts out with.
fn general(sci: &str, least: i32) -> String {
    let Some((mantissa, power)) = sci.split_once('e') else { return sci.to_lowercase() };
    let power: i32 = power.parse().unwrap_or(0);
    let (sign, mantissa) = mantissa.strip_prefix('-').map_or(("", mantissa), |m| ("-", m));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    if power < -4 || power >= (digits.len() as i32).max(least) {
        let point = if digits.len() > 1 { "." } else { "" };
        return format!("{sign}{}{point}{}e{}{:02}", &digits[..1], &digits[1..], if power < 0 { '-' } else { '+' }, power.abs());
    }
    if power < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-power - 1) as usize));
    }
    let whole = power as usize + 1;
    if digits.len() <= whole {
        format!("{sign}{digits}{}", "0".repeat(whole - digits.len()))
    } else {
        format!("{sign}{}.{}", &digits[..whole], &digits[whole..])
    }
}

/// One number of a line. `big`: the first of its bytes is the one that counts most.
fn od_value(f: &Field, bytes: &[u8], big: bool) -> String {
    const NAMES: [&str; 33] = [
        "nul", "soh", "stx", "etx", "eot", "enq", "ack", "bel", "bs", "ht", "nl", "vt", "ff", "cr", "so", "si", "dle", "dc1", "dc2", "dc3",
        "dc4", "nak", "syn", "etb", "can", "em", "sub", "esc", "fs", "gs", "rs", "us", "sp",
    ];
    let mut raw = [0u8; 8];
    for (k, b) in bytes.iter().enumerate() {
        raw[if big { bytes.len() - 1 - k } else { k }] = *b;
    }
    let n = u64::from_le_bytes(raw);
    let nan = |negative: bool| if negative { "-nan" } else { "nan" }.to_string();
    match (f.shape, bytes[0]) {
        // the eighth bit is not part of the name
        (Shape::Named, b) => match b & 0x7F {
            0x7F => "del".to_string(),
            c @ 0..=0x20 => NAMES[c as usize].to_string(),
            c => (c as char).to_string(),
        },
        (Shape::Char, 0) => "\\0".to_string(),
        (Shape::Char, 7) => "\\a".to_string(),
        (Shape::Char, 8) => "\\b".to_string(),
        (Shape::Char, 9) => "\\t".to_string(),
        (Shape::Char, 10) => "\\n".to_string(),
        (Shape::Char, 11) => "\\v".to_string(),
        (Shape::Char, 12) => "\\f".to_string(),
        (Shape::Char, 13) => "\\r".to_string(),
        (Shape::Char, b @ 0x20..=0x7E) => (b as char).to_string(),
        (Shape::Char, b) => format!("{b:03o}"),
        (Shape::Octal, _) => format!("{n:0w$o}", w = f.width),
        (Shape::Hex, _) => format!("{n:0w$x}", w = f.width),
        (Shape::Unsigned, _) => n.to_string(),
        (Shape::Signed, _) => {
            let unused = 64 - 8 * f.size as u32;
            (((n << unused) as i64) >> unused).to_string()
        }
        (Shape::Float, _) if f.size == 4 => match f32::from_bits(n as u32) {
            v if v.is_nan() => nan(v.is_sign_negative()),
            v => general(&format!("{v:e}"), 6),
        },
        (Shape::Float, _) => match f64::from_bits(n) {
            v if v.is_nan() => nan(v.is_sign_negative()),
            v => general(&format!("{v:e}"), 15),
        },
    }
}

/// A block of bytes as lines of text, one for each way of showing it. `block` is as long as a line holds,
/// of which the first `n` bytes were read; `lead` is where in the file it stands.
fn od_lines(lead: &str, block: &[u8], n: usize, fields: &[Field], big: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for (k, f) in fields.iter().enumerate() {
        let mut line = if k == 0 { lead.to_string() } else { " ".repeat(lead.len()) };
        let all = block.len() / f.size;
        let blank = (block.len() - n) / f.size;
        let mut left = f.pad;
        for i in (blank + 1..=all).rev() {
            let next = f.pad * (i - 1) / all;
            let at = (all - i) * f.size;
            let width = left - next + f.width;
            line.push_str(&format!("{:>width$}", od_value(f, &block[at..at + f.size], big)));
            left = next;
        }
        if f.text {
            line.push_str(&" ".repeat(blank * f.width + f.pad * blank / all));
            line.push_str("  >");
            line.extend(block[..n].iter().map(|b| if (0x20..0x7F).contains(b) { *b as char } else { '.' }));
            line.push('<');
        }
        lines.push(line);
    }
    lines
}

/// A count of bytes as od takes it: 0x for hexadecimal, a 0 in front for octal, and the units of `count`.
fn od_count(text: &str) -> Option<u64> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return u64::from_str_radix(hex, 16).ok();
    }
    if text.len() > 1 && text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit()) {
        return u64::from_str_radix(text, 8).ok();
    }
    count(text)
}

/// Several files as one run of bytes.
struct Feed<'a> {
    cmd: &'a str,
    names: std::vec::IntoIter<String>,
    src: Option<Source>,
    held: Vec<u8>,
    /// how much of `held` was taken already
    used: usize,
}

impl Feed<'_> {
    /// More of the bytes; false after the last of the last file.
    fn more(&mut self, out: &mut Out, r: &mut i32) -> bool {
        self.held.drain(..self.used);
        self.used = 0;
        loop {
            let Some(src) = self.src.as_mut() else {
                let Some(name) = self.names.next() else { return false };
                match Source::open(&name, false) {
                    Ok(src) => self.src = Some(src),
                    Err(e) => *r = out.fail(self.cmd, &e),
                }
                continue;
            };
            if let Some(chunk) = src.chunk() {
                self.held.extend_from_slice(chunk);
                return true;
            }
            ended(out, self.cmd, src, r);
            self.src = None;
        }
    }

    /// Up to `want` bytes: fewer only when there are no more.
    fn take(&mut self, want: usize, out: &mut Out, r: &mut i32) -> Vec<u8> {
        while self.held.len() - self.used < want && self.more(out, r) {}
        let n = want.min(self.held.len() - self.used);
        self.used += n;
        self.held[self.used - n..self.used].to_vec()
    }
}

pub fn od(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // A line longer than this is no line to read.
    const WIDEST: usize = 1 << 16;
    let o = options!(
        cmd,
        tail,
        &["A", "address-radix", "t", "format", "j", "skip-bytes", "N", "read-bytes", "w?", "width?", "endian"],
        Numbers::Flags,
        "a b c d f i l o s x e F h B D H X I L O v output-duplicates"
    );
    let mut fields = Vec::new();
    // in the order they were asked for
    for (name, value) in o.given() {
        let types = match name {
            "t" | "format" => value.unwrap_or(""),
            "a" => "a",
            "b" => "o1",
            "c" => "c",
            "d" => "u2",
            "o" | "B" => "o2",
            "s" => "d2",
            "x" | "h" => "x2",
            "i" => "dI",
            "l" | "I" | "L" => "dL",
            "f" => "fF",
            "e" | "F" => "fD",
            "D" => "u4",
            "H" | "X" => "x4",
            "O" => "o4",
            _ => continue,
        };
        if let Err(e) = od_types(types, &mut fields) {
            return fail(cmd, &e);
        }
    }
    if fields.is_empty() {
        fields.push(Field { shape: Shape::Octal, size: 2, width: 6, text: false, pad: 0 });
    }
    // every size is a power of two, so the largest holds them all
    let unit = fields.iter().map(|f| f.size).max().unwrap_or(1);
    let per = match (o.any(&["w", "width"]), o.val(&["w", "width"]).filter(|v| !v.is_empty())) {
        (false, _) => unit.max(16),
        (true, None) => unit.max(32),
        (true, Some(v)) => match v.parse::<usize>() {
            Ok(n) if n > WIDEST => return fail(cmd, &format!("a line of {n} bytes is more than can be shown ({WIDEST})")),
            Ok(n) if n > 0 && n % unit == 0 => n,
            Ok(n) => {
                io::errln(&format!("{cmd}: warning: invalid width {n}; using {unit} instead"));
                unit
            }
            Err(_) => return fail(cmd, &format!("invalid -w argument '{v}'")),
        },
    };
    let widest = fields.iter().map(|f| (f.width + 1) * (per / f.size)).max().unwrap_or(0);
    for f in &mut fields {
        f.pad = widest - f.width * (per / f.size);
    }
    let radix = match o.val(&["A", "address-radix"]) {
        None => 'o',
        Some(r @ ("d" | "o" | "x" | "n")) => r.chars().next().unwrap_or('o'),
        Some(other) => {
            let first = other.chars().next().map_or(String::new(), String::from);
            return fail(cmd, &format!("invalid output address radix '{first}'; it must be one character from [doxn]"));
        }
    };
    let place = |at: u64| match radix {
        'd' => format!("{at:07}"),
        'x' => format!("{at:06x}"),
        'n' => String::new(),
        _ => format!("{at:07o}"),
    };
    let big = match o.val(&["endian"]) {
        None | Some("little") => false,
        Some("big") => true,
        Some(other) => return fail(cmd, &format!("invalid argument '{other}' for '--endian'")),
    };
    let amount = |names: &[&str]| match o.val(names) {
        None => Ok(None),
        Some(v) => od_count(v).map(Some).ok_or(format!("invalid -{} argument '{v}'", names[0])),
    };
    let (mut skip, mut left) = match (amount(&["j", "skip-bytes"]), amount(&["N", "read-bytes"])) {
        (Ok(skip), Ok(most)) => (skip.unwrap_or(0), most),
        (Err(e), _) | (_, Err(e)) => return fail(cmd, &e),
    };
    let verbose = o.any(&["v", "output-duplicates"]);
    let mut out = Out::new();
    let mut r = 0;
    let mut feed = Feed { cmd, names: inputs(&o.args).into_iter(), src: None, held: Vec::new(), used: 0 };
    let mut at = skip;
    while skip > 0 {
        let passed = feed.take(skip.min(1 << 16) as usize, &mut out, &mut r).len() as u64;
        if passed == 0 {
            return out.fail(cmd, "cannot skip past end of combined input");
        }
        skip -= passed;
    }
    let mut before: Option<Vec<u8>> = None;
    let mut starred = false;
    loop {
        let want = left.map_or(per, |l| l.min(per as u64) as usize);
        let mut block = feed.take(want, &mut out, &mut r);
        let n = block.len();
        if n == 0 {
            break;
        }
        // a number that the file ends in the middle of is filled up with zeros
        block.resize(per, 0);
        if !verbose && n == per && before.as_ref() == Some(&block) {
            // lines like the one before them are one star
            if !starred {
                out.line("*");
            }
            starred = true;
        } else {
            starred = false;
            for line in od_lines(&place(at), &block, n, &fields, big) {
                out.line(&line);
            }
        }
        before = Some(block);
        at += n as u64;
        left = left.map(|l| l - n as u64);
        if n < per || out.stop() {
            break;
        }
    }
    if radix != 'n' {
        out.line(&place(at));
    }
    r
}

// ---- split -----------------------------------------------------------------------------------------

/// The names of the pieces: a prefix, then letters or digits that count up.
struct PieceNames {
    prefix: String,
    after: String,
    letters: &'static [u8],
    /// how many of them; None for two, and more when those run out
    length: Option<usize>,
    first: u64,
    made: u64,
}

impl PieceNames {
    /// A number in the letters, `length` of them; None when it needs more.
    fn written(&self, mut n: u64, length: usize) -> Option<String> {
        let base = self.letters.len() as u64;
        let mut text = vec![self.letters[0]; length];
        for place in text.iter_mut().rev() {
            *place = self.letters[(n % base) as usize];
            n /= base;
        }
        (n == 0).then(|| String::from_utf8_lossy(&text).into_owned())
    }

    fn next(&mut self) -> Option<String> {
        let base = self.letters.len() as u64;
        let mut n = self.made.checked_add(self.first)?;
        self.made += 1;
        let suffix = match self.length {
            Some(length) => self.written(n, length)?,
            None => {
                // aa to yz, then zaaa to zyzz, then zzaaaa: a name that starts with the last letter says that
                // longer names follow, so the pieces sort in their order however many there are
                let mut lead = 0;
                loop {
                    let block = (base - 1).checked_mul(base.checked_pow(lead as u32 + 1)?)?;
                    if n < block {
                        break;
                    }
                    n -= block;
                    lead += 1;
                }
                let last = self.letters[self.letters.len() - 1] as char;
                format!("{}{}", last.to_string().repeat(lead), self.written(n, lead + 2)?)
            }
        };
        Some(format!("{}{suffix}{}", self.prefix, self.after))
    }
}

/// The pieces as they are written, one at a time.
struct Pieces<'a> {
    names: PieceNames,
    input: &'a str,
    verbose: bool,
    file: Option<std::io::BufWriter<std::fs::File>>,
    name: String,
}

impl Pieces<'_> {
    /// Finish the piece that is open and start the next one.
    fn open(&mut self, out: &mut Out) -> Result<(), String> {
        self.close()?;
        if out.stop() {
            return Err("interrupted".to_string());
        }
        let name = self.names.next().ok_or("output file suffixes exhausted")?;
        if self.input != "-" && files::same_file(&name, self.input) {
            return Err(format!("'{name}' would overwrite input; aborting"));
        }
        if self.verbose {
            out.line(&format!("creating file '{name}'"));
        }
        let file = std::fs::File::create(&*exact(&name)).map_err(|e| format!("{name}: {}", why(&e)))?;
        self.file = Some(std::io::BufWriter::new(file));
        self.name = name;
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        match &mut self.file {
            Some(f) => f.write_all(data).map_err(|e| format!("{}: {}", self.name, why(&e))),
            None => Ok(()),
        }
    }

    fn close(&mut self) -> Result<(), String> {
        match self.file.take() {
            Some(mut f) => f.flush().map_err(|e| format!("{}: {}", self.name, why(&e))),
            None => Ok(()),
        }
    }
}

enum Way {
    Lines(u64),
    Bytes(u64),
    /// whole lines, as many as fit in so many bytes
    LineBytes(u64),
    /// so many pieces of the same size
    Parts(u64),
    /// the same, but no line is cut in two
    LineParts(u64),
    /// so many pieces, the lines dealt out to them in turn
    Dealt(u64),
}

fn split_into(way: &Way, pieces: &mut Pieces, elide: bool, out: &mut Out) -> Result<(), String> {
    if let Way::Parts(n) | Way::LineParts(n) | Way::Dealt(n) = *way {
        let data = slurp(pieces.input)?;
        // a piece is one byte at the least: with more pieces than bytes the last ones are empty
        let size = (data.len() as u64).max(n);
        let lines: Vec<&[u8]> = if matches!(way, Way::Dealt(_)) { data.split_inclusive(|b| *b == b'\n').collect() } else { Vec::new() };
        let mut from = 0;
        for k in 0..n {
            let end = (if k + 1 == n { size } else { (size / n) * (k + 1) }).min(data.len() as u64) as usize;
            let mut mine = lines.iter().skip(usize::try_from(k).unwrap_or(usize::MAX)).step_by(usize::try_from(n).unwrap_or(usize::MAX));
            let piece: &[u8] = match way {
                Way::Dealt(_) => mine.next().copied().unwrap_or(&[]),
                Way::Parts(_) => &data[from..end],
                // up to the end of the line that is being read where the piece would end
                _ if from >= end || k + 1 == n => &data[from.min(end)..end],
                _ => {
                    let stop = data[end - 1..].iter().position(|b| *b == b'\n').map_or(data.len(), |p| end + p);
                    &data[from..stop]
                }
            };
            from += if matches!(way, Way::Dealt(_)) { 0 } else { piece.len() };
            if piece.is_empty() && elide {
                continue;
            }
            pieces.open(out)?;
            pieces.write(piece)?;
            for line in mine {
                pieces.write(line)?;
            }
        }
        return pieces.close();
    }
    let mut src = Source::open(pieces.input, false)?;
    // how much of the piece that is open is filled
    let mut filled = 0u64;
    match *way {
        Way::Lines(n) => {
            while let Some(line) = src.line() {
                if filled == 0 {
                    pieces.open(out)?;
                }
                pieces.write(line.body)?;
                pieces.write(line.eol)?;
                filled = (filled + 1) % n;
            }
        }
        Way::Bytes(n) => {
            while let Some(mut chunk) = src.chunk() {
                while !chunk.is_empty() {
                    if filled == 0 {
                        pieces.open(out)?;
                    }
                    let (now, later) = chunk.split_at((chunk.len() as u64).min(n - filled) as usize);
                    pieces.write(now)?;
                    chunk = later;
                    filled = (filled + now.len() as u64) % n;
                }
            }
        }
        _ => {
            let Way::LineBytes(n) = *way else { return Ok(()) };
            while let Some(line) = src.line() {
                let whole = [line.body, line.eol].concat();
                let mut rest = &whole[..];
                // a line that does not fit any more starts a piece; one that is longer than a piece is cut
                if filled + rest.len() as u64 > n {
                    filled = 0;
                }
                while !rest.is_empty() {
                    if filled == 0 {
                        pieces.open(out)?;
                    }
                    let (now, later) = rest.split_at((rest.len() as u64).min(n - filled) as usize);
                    pieces.write(now)?;
                    rest = later;
                    filled = (filled + now.len() as u64) % n;
                }
            }
        }
    }
    match src.error() {
        Some(e) => Err(e),
        None => pieces.close(),
    }
}

pub fn split_file(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // A file name has no room for more.
    const LONGEST: usize = 200;
    // The most pieces `-n` makes.
    const MOST: u64 = 100_000;
    let o = options!(
        cmd,
        tail,
        &[
            "l",
            "lines",
            "b",
            "bytes",
            "C",
            "line-bytes",
            "n",
            "number",
            "a",
            "suffix-length",
            "additional-suffix",
            "numeric-suffixes?",
            "hex-suffixes?"
        ],
        Numbers::Flags,
        "d x e elide-empty-files verbose #"
    );
    let digits = o.digits().map(|d| d.to_string());
    let ways: [&[&str]; 4] = [&["l", "lines"], &["b", "bytes"], &["C", "line-bytes"], &["n", "number"]];
    let asked: Vec<(usize, &str)> =
        ways.iter().enumerate().filter_map(|(k, names)| o.val(names).map(|v| (k, v))).chain(digits.as_deref().map(|d| (0, d))).collect();
    if asked.len() > 1 {
        return fail(cmd, "cannot split in more than one way");
    }
    let whole =
        |v: &str| (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).then(|| v.parse().unwrap_or(u64::MAX)).filter(|n| *n > 0);
    let way = match asked.first().copied() {
        None => Way::Lines(1000),
        Some((0, v)) => match whole(v) {
            Some(n) => Way::Lines(n),
            None => return fail(cmd, &format!("invalid number of lines: '{v}'")),
        },
        Some((k @ (1 | 2), v)) => match count(v).filter(|n| *n > 0) {
            Some(n) if k == 1 => Way::Bytes(n),
            Some(n) => Way::LineBytes(n),
            None => return fail(cmd, &format!("invalid number of bytes: '{v}'")),
        },
        Some((_, v)) => {
            let (kind, number) = v.split_once('/').unwrap_or(("", v));
            match (kind, whole(number)) {
                // every piece is a file, also an empty one: a number that has no end would fill the folder
                (_, Some(n)) if n > MOST => return fail(cmd, &format!("invalid number of chunks: '{number}' (the most is {MOST})")),
                ("", Some(n)) => Way::Parts(n),
                ("l", Some(n)) => Way::LineParts(n),
                ("r", Some(n)) => Way::Dealt(n),
                (_, None) => return fail(cmd, &format!("invalid number of chunks: '{number}'")),
                _ => return fail(cmd, &format!("invalid number of chunks: '{v}' (N, l/N and r/N are what is done here)")),
            }
        }
    };
    let counted = o.last(&["d", "numeric-suffixes", "x", "hex-suffixes"]);
    let letters: &'static [u8] = match counted.map(|(name, _)| name) {
        Some("d" | "numeric-suffixes") => b"0123456789",
        Some(_) => b"0123456789abcdef",
        None => b"abcdefghijklmnopqrstuvwxyz",
    };
    let base = letters.len() as u64;
    let first = match counted.and_then(|(_, from)| from) {
        None => None,
        Some(from) => match u64::from_str_radix(from, base as u32) {
            Ok(n) if !from.starts_with(['+', '-']) => Some(n),
            _ => {
                return fail(
                    cmd,
                    &format!("{from}: invalid start value for {} suffix", if base == 10 { "numerical" } else { "hexadecimal" }),
                )
            }
        },
    };
    let length = match o.val(&["a", "suffix-length"]).map(|v| (v, v.parse::<usize>())) {
        None | Some((_, Ok(0))) => None,
        Some((_, Ok(n))) if n <= LONGEST => Some(n),
        Some((v, _)) => return fail(cmd, &format!("invalid suffix length: '{v}'")),
    };
    // when the number of pieces is known, so is the room their numbers need
    let needed = match way {
        Way::Parts(n) | Way::LineParts(n) | Way::Dealt(n) => {
            let mut last = (n - 1).saturating_add(first.filter(|f| *f < n).unwrap_or(0));
            let mut places = 1;
            while last >= base {
                last /= base;
                places += 1;
            }
            Some(places)
        }
        _ => None,
    };
    let length = match (length, needed) {
        (Some(asked), Some(needed)) if asked < needed => return fail(cmd, &format!("the suffix length needs to be at least {needed}")),
        (Some(asked), _) => Some(asked),
        (None, Some(needed)) => Some(needed.max(2)),
        // names that start somewhere else than at the beginning do not grow
        (None, None) => first.map(|_| 2),
    };
    let after = o.val(&["additional-suffix"]).unwrap_or("");
    if after.contains(['/', '\\']) {
        return fail(cmd, &format!("invalid suffix '{after}', contains directory separator"));
    }
    let words = operands(&o.args);
    let (input, prefix) = match words.as_slice() {
        [] => ("-", "x"),
        [input] => (input.as_str(), "x"),
        [input, prefix] => (input.as_str(), prefix.as_str()),
        [_, _, extra, ..] => return fail(cmd, &format!("extra operand '{extra}'")),
    };
    let names = PieceNames { prefix: prefix.to_string(), after: after.to_string(), letters, length, first: first.unwrap_or(0), made: 0 };
    let mut pieces = Pieces { names, input, verbose: o.has("verbose"), file: None, name: String::new() };
    let mut out = Out::new();
    match split_into(&way, &mut pieces, o.any(&["e", "elide-empty-files"]), &mut out) {
        Ok(()) => 0,
        Err(e) => {
            // what was written so far is whole
            let _ = pieces.close();
            out.fail(cmd, &e)
        }
    }
}

// ---- column ----------------------------------------------------------------------------------------

/// Names side by side in columns that tabs line up, as `column` has written them since BSD: down the
/// columns, or along the rows.
fn in_columns(entries: &[String], width: usize, along: bool) -> Vec<String> {
    let longest = entries.iter().map(|e| terminal::width(e)).max().unwrap_or(0);
    if longest >= width {
        return entries.to_vec();
    }
    // to the next tab stop
    let cell = (longest + 8) & !7;
    let columns = (width / cell).max(1);
    let rows = entries.len().div_ceil(columns);
    let mut lines = Vec::new();
    for row in 0..rows {
        let mut line = String::new();
        let (mut used, mut end) = (0, cell);
        for column in 0..columns {
            let k = if along { row * columns + column } else { column * rows + row };
            let Some(entry) = entries.get(k) else { break };
            line.push_str(entry);
            used += terminal::width(entry);
            let next = if along { k + 1 } else { k + rows };
            if next >= entries.len() || (along && column + 1 == columns) {
                break;
            }
            while (used + 8) & !7 <= end {
                line.push('\t');
                used = (used + 8) & !7;
            }
            end += cell;
        }
        lines.push(line);
    }
    lines
}

/// The cells of a table with every column as wide as its widest cell. Only the last column of the table is
/// not filled up: a row that has fewer cells is as wide as the others up to there.
fn in_table(rows: &[Vec<&str>], between: &str) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> =
        (0..columns).map(|k| rows.iter().filter_map(|r| r.get(k)).map(|c| terminal::width(c)).max().unwrap_or(0)).collect();
    rows.iter()
        .map(|row| {
            let mut line = String::new();
            for (k, width) in widths.iter().enumerate() {
                let cell = row.get(k).copied().unwrap_or("");
                line.push_str(cell);
                if k + 1 < columns {
                    line.push_str(&" ".repeat(width - terminal::width(cell)));
                    line.push_str(between);
                }
            }
            line
        })
        .collect()
}

pub fn column(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "separator", "o", "output-separator", "c", "output-width"], Numbers::Flags, "t table x fillrows");
    let width = match o.val(&["c", "output-width"]).map(|v| (v, v.parse::<usize>())) {
        None if io::is_console(io::stdout()) => terminal::columns(),
        None => 80,
        Some((_, Ok(n))) => n,
        Some((v, _)) => return fail(cmd, &format!("invalid columns argument: '{v}'")),
    };
    let mut r = 0;
    // lines with nothing on them are not part of it
    let mut lines: Vec<String> = Vec::new();
    for name in inputs(&o.args) {
        match text_of(&name) {
            Ok(data) => lines.extend(Lines::new(&data).map(|(body, _)| decode(body).into_owned()).filter(|l| !l.trim().is_empty())),
            Err(e) => r = fail(cmd, &e),
        }
    }
    let shown = if o.any(&["t", "table"]) {
        let rows: Vec<Vec<&str>> = lines
            .iter()
            .map(|l| match o.val(&["s", "separator"]) {
                // each one of them ends a cell, so that two in a row have an empty cell between them
                Some(set) => l.split(|c| set.contains(c)).collect(),
                None => l.split([' ', '\t']).filter(|c| !c.is_empty()).collect(),
            })
            .collect();
        in_table(&rows, o.val(&["o", "output-separator"]).unwrap_or("  "))
    } else {
        in_columns(&lines, width, o.any(&["x", "fillrows"]))
    };
    let mut out = Out::new();
    for line in &shown {
        out.line(line);
        if out.stop() {
            break;
        }
    }
    r
}

// ---- expr ------------------------------------------------------------------------------------------

/// What went wrong, and the exit code that says which kind of wrong it was.
type Reckoned = Result<String, (i32, String)>;

/// A whole number, if the text is one.
fn integer(s: &str) -> Option<i128> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Nothing, or zero: what `expr` takes for no.
fn is_null(s: &str) -> bool {
    s.is_empty() || integer(s) == Some(0)
}

/// How many brackets, or words that take words, may stand inside one another: they are read by a function
/// that calls itself, and the stack has an end.
const DEEPEST: usize = 50;

struct Sum<'a> {
    t: &'a [String],
    i: usize,
    /// inside a part whose answer does not count (the right of `1 | ...`): nothing in it is an error
    idle: u32,
    nested: usize,
}

impl Sum<'_> {
    fn peek(&self) -> Option<&str> {
        self.t.get(self.i).map(String::as_str)
    }

    fn eat<'o>(&mut self, ops: &[&'o str]) -> Option<&'o str> {
        let found = ops.iter().find(|op| Some(**op) == self.peek()).copied()?;
        self.i += 1;
        Some(found)
    }

    fn or(&mut self) -> Reckoned {
        let mut l = self.and()?;
        while self.eat(&["|"]).is_some() {
            let answered = u32::from(!is_null(&l));
            self.idle += answered;
            let r = self.and()?;
            self.idle -= answered;
            if answered == 0 {
                l = if is_null(&r) { "0".to_string() } else { r };
            }
        }
        Ok(l)
    }

    fn and(&mut self) -> Reckoned {
        let mut l = self.compare()?;
        while self.eat(&["&"]).is_some() {
            let answered = u32::from(is_null(&l));
            self.idle += answered;
            let r = self.compare()?;
            self.idle -= answered;
            if answered == 1 || is_null(&r) {
                l = "0".to_string();
            }
        }
        Ok(l)
    }

    fn compare(&mut self) -> Reckoned {
        let mut l = self.add()?;
        while let Some(op) = self.eat(&["<", "<=", "=", "==", "!=", ">=", ">"]) {
            let r = self.add()?;
            let order = match (integer(&l), integer(&r)) {
                (Some(a), Some(b)) => a.cmp(&b),
                _ => l.cmp(&r),
            };
            let holds = match op {
                "<" => order.is_lt(),
                "<=" => order.is_le(),
                "=" | "==" => order.is_eq(),
                "!=" => order.is_ne(),
                ">=" => order.is_ge(),
                _ => order.is_gt(),
            };
            l = u8::from(holds).to_string();
        }
        Ok(l)
    }

    fn add(&mut self) -> Reckoned {
        let mut l = self.multiply()?;
        while let Some(op) = self.eat(&["+", "-"]) {
            let r = self.multiply()?;
            l = self.number(&l, &r, op)?;
        }
        Ok(l)
    }

    fn multiply(&mut self) -> Reckoned {
        let mut l = self.matched()?;
        while let Some(op) = self.eat(&["*", "/", "%"]) {
            let r = self.matched()?;
            l = self.number(&l, &r, op)?;
        }
        Ok(l)
    }

    fn number(&self, l: &str, r: &str, op: &str) -> Reckoned {
        if self.idle > 0 {
            return Ok("0".to_string());
        }
        let (Some(a), Some(b)) = (integer(l), integer(r)) else { return Err((2, "non-integer argument".to_string())) };
        let n = match op {
            "+" => a.checked_add(b),
            "-" => a.checked_sub(b),
            "*" => a.checked_mul(b),
            _ if b == 0 => return Err((2, "division by zero".to_string())),
            "/" => a.checked_div(b),
            _ => a.checked_rem(b),
        };
        n.map(|n| n.to_string()).ok_or((3, format!("{op}: Numerical result out of range")))
    }

    fn matched(&mut self) -> Reckoned {
        let mut l = self.primary()?;
        while self.eat(&[":"]).is_some() {
            let r = self.primary()?;
            l = self.matching(&l, &r)?;
        }
        Ok(l)
    }

    /// `text : pattern`: how much of the start of the text the pattern takes, or what its first \( \) took.
    fn matching(&self, text: &str, pattern: &str) -> Reckoned {
        if self.idle > 0 {
            return Ok("0".to_string());
        }
        let re = regex::Regex::new(pattern, false, false).map_err(|e| (2, e))?;
        let chars: Vec<char> = text.chars().collect();
        // only a match that starts with the first character counts
        let found = re.find(&chars, 0).filter(|caps| caps[0].is_some_and(|(from, _)| from == 0));
        Ok(match (found, pattern.contains("\\(")) {
            (Some(caps), true) => caps.get(1).copied().flatten().map_or(String::new(), |(a, b)| chars[a..b].iter().collect()),
            (Some(caps), false) => caps[0].map_or(0, |(a, b)| b - a).to_string(),
            (None, true) => String::new(),
            (None, false) => "0".to_string(),
        })
    }

    fn primary(&mut self) -> Reckoned {
        self.nested += 1;
        // the word in the innermost of them is one more
        let answer = match self.nested > DEEPEST + 1 {
            true => Err((2, format!("syntax error: more than {DEEPEST} brackets or words like 'length' inside one another"))),
            false => self.operand(),
        };
        self.nested -= 1;
        answer
    }

    fn operand(&mut self) -> Reckoned {
        let Some(word) = self.t.get(self.i).cloned() else {
            return Err((
                2,
                match self.i.checked_sub(1).and_then(|k| self.t.get(k)) {
                    Some(before) => format!("syntax error: missing argument after '{before}'"),
                    None => "missing operand".to_string(),
                },
            ));
        };
        self.i += 1;
        let at_most = |n: i128| usize::try_from(n).unwrap_or(usize::MAX);
        match word.as_str() {
            "(" => {
                let inner = self.or()?;
                match (self.eat(&[")"]), self.peek()) {
                    (Some(_), _) => Ok(inner),
                    (None, Some(found)) => Err((2, format!("syntax error: expecting ')' instead of '{found}'"))),
                    (None, None) => Err((2, format!("syntax error: expecting ')' after '{}'", self.t[self.i - 1]))),
                }
            }
            ")" => Err((2, "syntax error: unexpected ')'".to_string())),
            // the next word is a word, whatever it looks like
            "+" => match self.t.get(self.i).cloned() {
                Some(next) => {
                    self.i += 1;
                    Ok(next)
                }
                None => Err((2, "syntax error: missing argument after '+'".to_string())),
            },
            "length" => Ok(self.primary()?.chars().count().to_string()),
            "match" => {
                let (text, pattern) = (self.primary()?, self.primary()?);
                self.matching(&text, &pattern)
            }
            "index" => {
                let (text, set) = (self.primary()?, self.primary()?);
                Ok(text.chars().position(|c| set.contains(c)).map_or(0, |p| p + 1).to_string())
            }
            "substr" => {
                let (text, from, length) = (self.primary()?, self.primary()?, self.primary()?);
                Ok(match (integer(&from), integer(&length)) {
                    (Some(from), Some(length)) if from > 0 && length > 0 => {
                        text.chars().skip(at_most(from - 1)).take(at_most(length)).collect()
                    }
                    _ => String::new(),
                })
            }
            _ => Ok(word),
        }
    }
}

fn reckon(words: &[String]) -> Reckoned {
    let mut sum = Sum { t: words, i: 0, idle: 0, nested: 0 };
    let answer = sum.or()?;
    match sum.peek() {
        Some(extra) => Err((2, format!("syntax error: unexpected argument '{extra}'"))),
        None => Ok(answer),
    }
}

pub fn expr(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let mut words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    if words.first().is_some_and(|w| w == "--") {
        words.remove(0);
    }
    match reckon(&words) {
        Ok(answer) => {
            Out::new().line(&answer);
            i32::from(is_null(&answer))
        }
        Err((code, why)) => {
            fail(cmd, &why);
            code
        }
    }
}

// ---- test and [ ------------------------------------------------------------------------------------

const BINARY: &[&str] = &["=", "==", "!=", "-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-nt", "-ot", "-ef"];
const UNARY: &[&str] =
    &["-e", "-f", "-d", "-s", "-r", "-w", "-x", "-L", "-h", "-n", "-z", "-t", "-b", "-p", "-S", "-g", "-k", "-u", "-c", "-O", "-G", "-N"];

/// The words of a test, read the way POSIX lays down for one to four of them and by the rules of
/// precedence for more.
struct Check<'a> {
    w: &'a [String],
    i: usize,
    nested: usize,
}

impl Check<'_> {
    fn word(&self, ahead: usize) -> &str {
        self.w.get(self.i + ahead).map_or("", String::as_str)
    }

    fn left(&self) -> usize {
        self.w.len() - self.i
    }

    fn of(&mut self, words: usize) -> Result<bool, String> {
        match words {
            0 => Err(format!("missing argument after '{}'", self.w.last().map_or("", String::as_str))),
            1 => Ok(self.one()),
            2 => self.two(),
            3 => self.three(),
            4 if self.word(0) == "!" => {
                self.i += 1;
                Ok(!self.three()?)
            }
            4 if self.word(0) == "(" && self.word(3) == ")" => {
                self.i += 1;
                let inner = self.two()?;
                self.i += 1;
                Ok(inner)
            }
            _ => self.or(),
        }
    }

    fn one(&mut self) -> bool {
        self.i += 1;
        !self.w[self.i - 1].is_empty()
    }

    fn two(&mut self) -> Result<bool, String> {
        if self.word(0) == "!" {
            self.i += 1;
            return Ok(!self.one());
        }
        if UNARY.contains(&self.word(0)) {
            return self.unary();
        }
        Err(format!("{}: unary operator expected", self.word(0)))
    }

    fn three(&mut self) -> Result<bool, String> {
        if BINARY.contains(&self.word(1)) {
            return self.binary();
        }
        if self.word(0) == "!" {
            self.i += 1;
            return Ok(!self.two()?);
        }
        if self.word(0) == "(" && self.word(2) == ")" {
            self.i += 1;
            let inner = self.one();
            self.i += 1;
            return Ok(inner);
        }
        if matches!(self.word(1), "-a" | "-o") {
            return self.or();
        }
        Err(format!("{}: binary operator expected", self.word(1)))
    }

    fn or(&mut self) -> Result<bool, String> {
        let mut holds = self.and()?;
        while self.left() > 0 && self.word(0) == "-o" {
            self.i += 1;
            holds |= self.and()?;
        }
        Ok(holds)
    }

    fn and(&mut self) -> Result<bool, String> {
        let mut holds = self.term()?;
        while self.left() > 0 && self.word(0) == "-a" {
            self.i += 1;
            holds &= self.term()?;
        }
        Ok(holds)
    }

    fn term(&mut self) -> Result<bool, String> {
        let mut negated = false;
        while self.left() > 0 && self.word(0) == "!" {
            self.i += 1;
            negated = !negated;
        }
        if self.left() == 0 {
            return Err(format!("missing argument after '{}'", self.w.last().map_or("", String::as_str)));
        }
        let holds = if self.word(0) == "(" {
            self.nested += 1;
            if self.nested > DEEPEST {
                return Err(format!("more than {DEEPEST} brackets inside one another"));
            }
            self.i += 1;
            // what stands in the brackets, if they close within four words; else all that is left
            let inside = (1..=4).find(|n| self.word(*n) == ")").unwrap_or(self.left());
            let inner = self.of(inside)?;
            if self.left() == 0 {
                return Err("')' expected".to_string());
            }
            if self.word(0) != ")" {
                return Err(format!("')' expected, found {}", self.word(0)));
            }
            self.i += 1;
            self.nested -= 1;
            inner
        } else if self.left() >= 3 && BINARY.contains(&self.word(1)) {
            self.binary()?
        } else if self.word(0).len() == 2 && self.word(0).starts_with('-') {
            // what looks like a question about one word has to be one, and to have its word
            if !UNARY.contains(&self.word(0)) {
                return Err(format!("{}: unary operator expected", self.word(0)));
            }
            if self.left() < 2 {
                return Err(format!("missing argument after '{}'", self.word(0)));
            }
            self.unary()?
        } else {
            self.one()
        };
        Ok(holds != negated)
    }

    fn binary(&mut self) -> Result<bool, String> {
        let (l, op, r) = (self.word(0).to_string(), self.word(1).to_string(), self.word(2).to_string());
        self.i += 3;
        let number = |s: &str| integer(s.trim().strip_prefix('+').unwrap_or(s.trim())).ok_or(format!("invalid integer '{s}'"));
        let file = |s: &str| stat(&exact(&to_windows(s)));
        Ok(match op.as_str() {
            "=" | "==" => l == r,
            "!=" => l != r,
            "-nt" => file(&l).is_some_and(|a| file(&r).is_none_or(|b| a.mtime > b.mtime)),
            "-ot" => file(&r).is_some_and(|b| file(&l).is_none_or(|a| a.mtime < b.mtime)),
            "-ef" => {
                exists(&exact(&to_windows(&l))) && exists(&exact(&to_windows(&r))) && files::same_file(&to_windows(&l), &to_windows(&r))
            }
            _ => {
                let order = number(&l)?.cmp(&number(&r)?);
                match op.as_str() {
                    "-eq" => order.is_eq(),
                    "-ne" => order.is_ne(),
                    "-lt" => order.is_lt(),
                    "-le" => order.is_le(),
                    "-gt" => order.is_gt(),
                    _ => order.is_ge(),
                }
            }
        })
    }

    fn unary(&mut self) -> Result<bool, String> {
        let (op, value) = (self.word(0).to_string(), self.word(1).to_string());
        self.i += 2;
        let path = exact(&to_windows(&value)).into_owned();
        let folder = |a: u32| a & FILE_ATTRIBUTE_DIRECTORY != 0;
        // a program is a file that PATHEXT knows
        let runs = || {
            let known = get_env("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string());
            let name = base_name(&path);
            name.rfind('.').is_some_and(|dot| known.split(';').any(|e| e.eq_ignore_ascii_case(&name[dot..])))
        };
        Ok(match op.as_str() {
            "-n" => !value.is_empty(),
            "-z" => value.is_empty(),
            // what is there can be read, as far as can be told without trying
            "-e" | "-r" => !value.is_empty() && exists(&path),
            "-f" => attrs(&path).is_some_and(|a| !folder(a)),
            "-d" => attrs(&path).is_some_and(folder),
            "-s" => stat(&path).is_some_and(|e| e.size > 0),
            "-L" | "-h" => attrs(&path).is_some_and(|a| is_link(&path, a)),
            "-w" => attrs(&path).is_some_and(|a| folder(a) || a & FILE_ATTRIBUTE_READONLY == 0),
            "-x" => attrs(&path).is_some_and(|a| folder(a) || runs()),
            "-t" => match value.trim().parse::<u32>() {
                Ok(0) => io::is_console(io::stdin()),
                Ok(1) => io::is_console(io::stdout()),
                Ok(2) => io::is_console(io::stderr()),
                Ok(_) => false,
                Err(_) => return Err(format!("invalid integer '{value}'")),
            },
            // set-user-ID and its like, block devices, and pipes and sockets with names: there are none to find
            "-g" | "-k" | "-u" | "-b" | "-p" | "-S" => false,
            _ => return Err(format!("{op}: that is not asked of a file on Windows")),
        })
    }
}

/// Whether the words of a test hold.
fn holds(words: &[String]) -> Result<bool, String> {
    if words.is_empty() {
        return Ok(false);
    }
    let mut check = Check { w: words, i: 0, nested: 0 };
    let answer = check.of(words.len())?;
    match check.left() {
        0 => Ok(answer),
        _ => Err(format!("extra argument '{}'", check.word(0))),
    }
}

pub fn test_cmd(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let mut words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    if cmd == "[" && words.pop().as_deref() != Some("]") {
        fail(cmd, "missing ']'");
        return 2;
    }
    match holds(&words) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(why) => {
            fail(cmd, &why);
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn chance() {
        let mut dice = Dice::new();
        assert!((0..1000).all(|_| dice.below(7) < 7));
        // every number once, and not in the order they came in
        let mut seen = Vec::new();
        drawn(1000, 1000, &mut dice, |k| {
            seen.push(k);
            true
        });
        assert_ne!(seen, (0..1000).collect::<Vec<u64>>());
        seen.sort_unstable();
        assert_eq!(seen, (0..1000).collect::<Vec<u64>>());
        // three of a number that no memory holds
        let mut few = Vec::new();
        drawn(u64::MAX, 3, &mut dice, |k| {
            few.push(k);
            true
        });
        assert!(few.len() == 3 && few[0] != few[1] && few[1] != few[2] && few[0] != few[2]);
    }

    #[test]
    fn templates_and_sizes() {
        assert_eq!(template_parts("tmp.XXXXXX", None), Ok(("tmp.", 6, String::new())));
        assert_eq!(template_parts("aXXXb.txt", None), Ok(("a", 3, "b.txt".to_string())));
        assert_eq!(template_parts("aXXX", Some(".log")), Ok(("a", 3, ".log".to_string())));
        assert!(template_parts("aXX", None).is_err());
        assert!(template_parts("aXXXb", Some(".log")).is_err());
        assert!(template_parts("aXXX", Some("b/c")).is_err());
        assert_eq!(new_size(10, '=', 4), Some(4));
        assert_eq!(new_size(10, '+', 4), Some(14));
        assert_eq!(new_size(10, '-', 40), Some(0));
        assert_eq!(new_size(10, '<', 4), Some(4));
        assert_eq!(new_size(10, '>', 4), Some(10));
        assert_eq!(new_size(10, '/', 4), Some(8));
        assert_eq!(new_size(10, '%', 4), Some(12));
        assert_eq!(new_size(12, '%', 4), Some(12));
        assert_eq!(new_size(i64::MAX, '+', 1), None);
    }

    fn fold_text(line: &str, width: usize, bytes: bool, spaces: bool) -> String {
        let mut all = Vec::new();
        folded(line.as_bytes(), width, bytes, spaces, b"\n", &mut |piece| all.extend_from_slice(piece));
        String::from_utf8(all).unwrap_or_default()
    }

    #[test]
    fn folding() {
        assert_eq!(fold_text("abcdefghij", 4, false, false), "abcd\nefgh\nij");
        assert_eq!(fold_text("ab cd ef gh", 5, false, true), "ab \ncd \nef gh");
        assert_eq!(fold_text("abcdefgh ij", 5, false, true), "abcde\nfgh \nij");
        // a tab goes to the next stop, in columns; in bytes it is one
        assert_eq!(fold_text("a\tb", 8, false, false), "a\t\nb");
        assert_eq!(fold_text("a\tb", 3, true, false), "a\tb");
        // a character is not cut apart, and one that is too wide by itself still gets a line
        assert_eq!(fold_text("\u{e9}\u{e9}\u{e9}", 2, false, false), "\u{e9}\u{e9}\n\u{e9}");
        assert_eq!(fold_text("\u{4e16}\u{754c}", 1, false, false), "\u{4e16}\n\u{754c}");
        assert_eq!(fold_text("", 4, false, false), "");
    }

    #[test]
    fn dumps() {
        let mut fields = Vec::new();
        assert!(od_types("x1z", &mut fields).is_ok() && od_types("c", &mut fields).is_ok());
        assert!(fields[0].text && fields[0].size == 1 && fields[1].shape == Shape::Char);
        for bad in ["", "q", "d3", "fL", "f2", "x16"] {
            assert!(od_types(bad, &mut Vec::new()).is_err(), "{bad}");
        }
        let field = |word: &str| {
            let mut one = Vec::new();
            od_types(word, &mut one).unwrap_or_default();
            one.remove(0)
        };
        assert_eq!(od_value(&field("d2"), &[0xFE, 0xFF], false), "-2");
        assert_eq!(od_value(&field("u2"), &[0xFE, 0xFF], false), "65534");
        assert_eq!(od_value(&field("x4"), &[1, 2, 3, 4], false), "04030201");
        assert_eq!(od_value(&field("x4"), &[1, 2, 3, 4], true), "01020304");
        assert_eq!(od_value(&field("o1"), &[8], false), "010");
        assert_eq!(od_value(&field("a"), &[0x8A], false), "nl");
        assert_eq!(od_value(&field("c"), &[0x8A], false), "212");
        assert_eq!(od_value(&field("fF"), &1.5f32.to_le_bytes(), false), "1.5");
        assert_eq!(od_value(&field("fD"), &0.1f64.to_le_bytes(), false), "0.1");
        assert_eq!(general("1e15", 15), "1e+15");
        assert_eq!(general("1.2345e14", 15), "123450000000000");
        assert_eq!(general("5e-324", 15), "5e-324");
        assert_eq!(general("-1.25e-5", 15), "-1.25e-05");
        assert_eq!(general("1e-4", 15), "0.0001");
        assert_eq!(general("inf", 15), "inf");
        // two ways of showing a line stand under one another, and a short last line is filled with blanks
        let mut two = vec![field("x1z"), field("c")];
        for f in &mut two {
            f.pad = 4 * 4 - f.width * 4;
        }
        assert_eq!(
            od_lines("0000000", b"ab\n\0", 3, &two, false),
            ["0000000  61  62  0a      >ab.<", &format!("{}   a   b  \\n", " ".repeat(7))]
        );
        assert_eq!(od_count("0x10"), Some(16));
        assert_eq!(od_count("010"), Some(8));
        assert_eq!(od_count("1k"), Some(1024));
        assert_eq!(od_count("x"), None);
    }

    #[test]
    fn text_in_bytes() {
        let found = |texts: &mut Texts, pieces: &[&[u8]]| {
            let mut all = Vec::new();
            let mut at = 0;
            for piece in pieces {
                texts.feed(piece, at, &mut |bytes| all.extend_from_slice(bytes));
                at += piece.len() as u64;
            }
            texts.stop(&mut |bytes| all.extend_from_slice(bytes));
            String::from_utf8(all).unwrap_or_default()
        };
        let texts = |least, wide, radix| Texts {
            least,
            wide,
            eight: false,
            white: false,
            radix,
            label: None,
            between: b"\n",
            held: Vec::new(),
            start: 0,
            shown: false,
            rest: Vec::new(),
        };
        // a string may come in pieces, and one that is too short is none
        assert_eq!(found(&mut texts(4, None, None), &[b"\x01ab", b"cd\0xyz\0hello", b" you\x02"]), "abcd\nhello you\n");
        assert_eq!(found(&mut texts(4, None, Some('d')), &[b"\0\0abcde"]), "      2 abcde\n");
        // two bytes to a character, at an odd place too, and with a piece that ends between the two
        assert_eq!(found(&mut texts(3, Some(false), None), &[b"\x07a\0b\0", b"c\0d", b"\0\x01\x01"]), "abcd\n");
        assert_eq!(found(&mut texts(3, Some(true), None), &[b"\0a\0b\0c\x01"]), "abc\n");
    }

    #[test]
    fn piece_names() {
        let mut names = PieceNames {
            prefix: "x".to_string(),
            after: String::new(),
            letters: b"abcdefghijklmnopqrstuvwxyz",
            length: None,
            first: 0,
            made: 0,
        };
        let all: Vec<String> = (0..652).filter_map(|_| names.next()).collect();
        assert_eq!([&all[0], &all[1], &all[26], &all[649], &all[650], &all[651]], ["xaa", "xab", "xba", "xyz", "xzaaa", "xzaab"]);
        let mut names =
            PieceNames { prefix: "p".to_string(), after: ".txt".to_string(), letters: b"0123456789", length: Some(2), first: 98, made: 0 };
        assert_eq!([names.next(), names.next(), names.next()], [Some("p98.txt".to_string()), Some("p99.txt".to_string()), None]);
        let mut names =
            PieceNames { prefix: String::new(), after: String::new(), letters: b"0123456789", length: None, first: 0, made: 89 };
        assert_eq!([names.next(), names.next()], [Some("89".to_string()), Some("9000".to_string())]);
    }

    #[test]
    fn tables() {
        let rows = vec![vec!["a", "bbb", "c"], vec!["dddd", "e"], vec!["f"]];
        assert_eq!(in_table(&rows, "  "), ["a     bbb  c", "dddd  e    ", "f          "]);
        assert_eq!(in_table(&rows, "|"), ["a   |bbb|c", "dddd|e  |", "f   |   |"]);
        let entries: Vec<String> = ["a", "bb", "ccc", "dddd", "eeeee"].iter().map(|e| e.to_string()).collect();
        assert_eq!(in_columns(&entries, 24, false), ["a\tccc\teeeee", "bb\tdddd"]);
        assert_eq!(in_columns(&entries, 24, true), ["a\tbb\tccc", "dddd\teeeee"]);
        assert_eq!(in_columns(&entries, 5, false), entries);
    }

    #[test]
    fn sums() {
        let answer = |text: &str| reckon(&words(text));
        let ok = |text: &str| Ok(text.to_string());
        let inside = |n: usize| format!("{}1{}", "( ".repeat(n), " )".repeat(n));
        assert_eq!(answer(&inside(DEEPEST)), ok("1"));
        assert_eq!(answer(&inside(DEEPEST + 1)).map_err(|e| e.0), Err(2));
        assert_eq!(answer(&format!("{}abc", "length ".repeat(DEEPEST))), ok("1"));
        assert_eq!(answer(&format!("{}abc", "length ".repeat(DEEPEST + 1))).map_err(|e| e.0), Err(2));
        assert_eq!(answer("1 + 2 * 3"), ok("7"));
        assert_eq!(answer("( 1 + 2 ) * 3"), ok("9"));
        assert_eq!(answer("7 / 2"), ok("3"));
        assert_eq!(answer("-7 % 3"), ok("-1"));
        assert_eq!(answer("10 < 9"), ok("0"));
        assert_eq!(answer("abc < abd"), ok("1"));
        assert_eq!(answer("0 | 5"), ok("5"));
        assert_eq!(answer("0 | 0"), ok("0"));
        assert_eq!(answer("3 & 0"), ok("0"));
        assert_eq!(answer("3 & 4"), ok("3"));
        // what does not count is not reckoned
        assert_eq!(answer("1 | 1 / 0"), ok("1"));
        assert_eq!(answer("0 & 1 / 0"), ok("0"));
        assert_eq!(answer("abcde : abc"), ok("3"));
        assert_eq!(answer("abcde : bcd"), ok("0"));
        assert_eq!(answer("abcde : a\\(.*\\)e"), ok("bcd"));
        assert_eq!(answer("abcde : x\\(.*\\)"), ok(""));
        assert_eq!(answer("length hello"), ok("5"));
        assert_eq!(answer("substr hello 2 3"), ok("ell"));
        assert_eq!(answer("substr hello 0 3"), ok(""));
        assert_eq!(answer("index hello l"), ok("3"));
        assert_eq!(answer("match hello h.l"), ok("3"));
        assert_eq!(answer("+ length"), ok("length"));
        assert_eq!(answer("170141183460469231731687303715884105727 + 1").map_err(|e| e.0), Err(3));
        assert_eq!(answer("1 / 0").map_err(|e| e.0), Err(2));
        assert_eq!(answer("a + 1").map_err(|e| e.0), Err(2));
        assert_eq!(answer("1 +").map_err(|e| e.0), Err(2));
        assert_eq!(answer("1 2").map_err(|e| e.0), Err(2));
        assert_eq!(answer("( 1").map_err(|e| e.0), Err(2));
        assert!(is_null("") && is_null("0") && is_null("-00") && !is_null("0x") && !is_null(" "));
    }

    #[test]
    fn tests() {
        let check = |text: &str| holds(&words(text));
        let inside = |n: usize| format!("{}a = a{}", "( ".repeat(n), " )".repeat(n));
        assert_eq!(check(&inside(DEEPEST)), Ok(true));
        assert!(check(&inside(DEEPEST + 1)).is_err());
        assert_eq!(check(&format!("{}a", "! ".repeat(3001))), Ok(false));
        assert_eq!(holds(&[]), Ok(false));
        assert_eq!(holds(&[String::new()]), Ok(false));
        assert_eq!(check("a"), Ok(true));
        assert_eq!(check("! a"), Ok(false));
        assert_eq!(check("-n a"), Ok(true));
        assert_eq!(check("-z a"), Ok(false));
        assert_eq!(check("a = a"), Ok(true));
        assert_eq!(check("a != a"), Ok(false));
        assert_eq!(check("! a = b"), Ok(true));
        assert_eq!(check("( a )"), Ok(true));
        assert_eq!(check("( a = b )"), Ok(false));
        assert_eq!(check("2 -lt 10"), Ok(true));
        assert_eq!(check("10 -le 9"), Ok(false));
        assert_eq!(check("-5 -eq -5"), Ok(true));
        assert_eq!(check("a = a -a b = c"), Ok(false));
        assert_eq!(check("a = a -o b = c"), Ok(true));
        assert_eq!(check("! ( a = b -o c = c )"), Ok(false));
        assert_eq!(check("a = b -o c = d -o e = e"), Ok(true));
        // a word that looks like an operator is a word where one is wanted
        assert_eq!(check("-n = -n"), Ok(true));
        assert_eq!(check("! = !"), Ok(true));
        assert!(check("a b").is_err());
        assert!(check("a b c").is_err());
        assert!(check("1 -eq x").is_err());
        assert!(check("( a = a").is_err());
        assert!(check("a = a b").is_err());
        assert!(check("-O a").is_err());
        assert_eq!(check("-e C:\\"), Ok(true));
        assert_eq!(check("-d C:\\"), Ok(true));
        assert_eq!(check("-f C:\\"), Ok(false));
        assert_eq!(check("-e C:\\no\\such\\file"), Ok(false));
    }
}
