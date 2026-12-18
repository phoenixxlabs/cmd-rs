//! awk, running: values, records and fields, the built-in functions, and where the output goes.
//!
//! Text is handled as the other commands handle it. A record's CR LF is its line end and is not part of
//! it, and each newline the program prints leaves as the kind of line end the input has (CR LF when there
//! is no input to go by), so a file keeps its line endings through `awk '{...}' file > other`.

use super::awk::*;
use super::regex::Regex;
use super::{as_text, decode, eol_of, fail, interrupted, leading, operands, slurp, Out, Source};
use crate::bridge::to_windows;
use crate::io;
use crate::shell::{console_cp, Shell};
use crate::win::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

#[derive(Clone, Debug)]
enum Val {
    Uninit,
    Num(f64),
    Str(Rc<str>),
    /// text that came from outside (a field, a line, the command line): a number if it looks like one
    Input(Rc<str>),
}

/// An array: by key, and in the order the keys were first used (which is the order `for (k in a)` gives).
#[derive(Default)]
struct Map {
    index: HashMap<Rc<str>, usize>,
    items: Vec<Option<(Rc<str>, Val)>>,
}

impl Map {
    fn get(&self, key: &str) -> Option<&Val> {
        self.index.get(key).and_then(|&k| self.items[k].as_ref()).map(|kv| &kv.1)
    }
    fn has(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }
    /// The element, made empty if it was not there: looking at one creates it, as awk has it.
    fn entry(&mut self, key: &str) -> &mut Val {
        let k = match self.index.get(key) {
            Some(&k) => k,
            None => {
                let key: Rc<str> = key.into();
                self.items.push(Some((key.clone(), Val::Uninit)));
                self.index.insert(key, self.items.len() - 1);
                self.items.len() - 1
            }
        };
        &mut self.items[k].as_mut().unwrap().1
    }
    fn remove(&mut self, key: &str) {
        if let Some(k) = self.index.remove(key) {
            self.items[k] = None;
            if self.items.len() > 32 && self.items.len() > self.index.len() * 2 {
                self.items.retain(Option::is_some);
                for (k, item) in self.items.iter().enumerate() {
                    self.index.insert(item.as_ref().unwrap().0.clone(), k);
                }
            }
        }
    }
    fn clear(&mut self) {
        self.index.clear();
        self.items.clear();
    }
    fn len(&self) -> usize {
        self.index.len()
    }
    fn keys(&self) -> Vec<Rc<str>> {
        self.items.iter().flatten().map(|kv| kv.0.clone()).collect()
    }
}

type Array = Rc<RefCell<Map>>;

enum Cell {
    Val(Val),
    Arr(Array),
}

/// Why a statement did not simply finish.
enum Flow {
    Break,
    Continue,
    Next,
    NextFile,
    Exit(i32),
    Return(Val),
    Error(String),
}

type R<T> = Result<T, Flow>;

fn err<T>(msg: impl Into<String>) -> R<T> {
    Err(Flow::Error(msg.into()))
}

enum Place {
    Var(Var),
    Field(usize),
    Elem(Array, Rc<str>),
}

/// The number a text begins with, and how much of the text it takes (blanks before it included).
fn num_prefix(s: &str) -> (f64, usize) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    let start = i;
    if i < b.len() && matches!(b[i], b'+' | b'-') {
        i += 1;
    }
    let digits = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut seen = i > digits;
    if i < b.len() && b[i] == b'.' {
        let dot = i;
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        seen |= i > dot + 1;
        if !seen {
            return (0.0, start);
        }
    }
    if !seen {
        return (0.0, start);
    }
    if i < b.len() && matches!(b[i], b'e' | b'E') {
        let mut k = i + 1;
        if k < b.len() && matches!(b[k], b'+' | b'-') {
            k += 1;
        }
        if k < b.len() && b[k].is_ascii_digit() {
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            i = k;
        }
    }
    (s[start..i].parse().unwrap_or(0.0), i)
}

fn str_num(s: &str) -> f64 {
    num_prefix(s).0
}

/// Is the whole text a number, blanks around it aside?
fn looks_numeric(s: &str) -> bool {
    let (_, used) = num_prefix(s);
    let rest = s[used..].trim_matches([' ', '\t', '\n', '\r']);
    rest.is_empty() && s[..used].bytes().any(|b| b.is_ascii_digit())
}

// ---- printf ------------------------------------------------------------------------------------------

/// 1.500000e+03, as C writes it.
/// More places than a number has digits: past them there are only zeros. (Rust's own formatting takes no
/// precision above 65535, and gives up loudly.)
const DIGITS: usize = 1100;
/// The widest a field may be, and the most places: what the printf of C takes.
const WIDEST: f64 = i32::MAX as f64;

/// A number in three parts, to be read one after the other: digits, a count of zeros, and an exponent.
/// The zeros are those a precision of a million asks for, which are written out only where they go.
type Digits = (String, usize, String);

fn fixed(x: f64, prec: usize) -> Digits {
    (format!("{:.*}", prec.min(DIGITS), x), prec.saturating_sub(DIGITS), String::new())
}

fn fmt_e(x: f64, prec: usize, upper: bool) -> Digits {
    let s = format!("{:.*e}", prec.min(DIGITS), x);
    let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let tail = format!("{}{}{:02}", if upper { 'E' } else { 'e' }, if exp < 0 { '-' } else { '+' }, exp.abs());
    (mantissa.to_string(), prec.saturating_sub(DIGITS), tail)
}

/// %g: the shorter of the two forms, without the zeros that say nothing.
fn fmt_g(x: f64, prec: usize, alt: bool, upper: bool) -> Digits {
    let p = prec.max(1);
    let exp: i64 =
        if x == 0.0 { 0 } else { format!("{:.*e}", p.min(DIGITS) - 1, x).split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0) };
    let (digits, zeros, tail) =
        if exp < -4 || exp >= p as i64 { fmt_e(x, p - 1, upper) } else { fixed(x, (p as i64 - 1 - exp).max(0) as usize) };
    if alt || !digits.contains('.') {
        return (digits, zeros, tail);
    }
    (digits.trim_end_matches('0').trim_end_matches('.').to_string(), 0, tail)
}

fn whole((digits, zeros, tail): Digits) -> String {
    digits + &"0".repeat(zeros) + &tail
}

/// A number as text: whole numbers as they are, the rest by the format (CONVFMT or OFMT).
fn num_str(n: f64, format: &str) -> String {
    // as gawk writes them
    if n.is_nan() {
        return if n.is_sign_negative() { "-nan".into() } else { "+nan".into() };
    }
    if n.is_infinite() {
        return if n > 0.0 { "+inf".into() } else { "-inf".into() };
    }
    if n == n.trunc() {
        return if n.abs() < 1e16 { format!("{}", n as i64) } else { format!("{n:.0}") };
    }
    if format == "%.6g" {
        return whole(fmt_g(n, 6, false, false));
    }
    // a format that cannot be used leaves the number as it would have been without one
    sprintf(format, &[Val::Num(n)], "%.6g").unwrap_or_else(|_| whole(fmt_g(n, 6, false, false)))
}

fn val_num(v: &Val) -> f64 {
    match v {
        Val::Uninit => 0.0,
        Val::Num(n) => *n,
        Val::Str(s) | Val::Input(s) => str_num(s),
    }
}

fn val_str(v: &Val, format: &str) -> Rc<str> {
    match v {
        Val::Uninit => "".into(),
        Val::Num(n) => num_str(*n, format).into(),
        Val::Str(s) | Val::Input(s) => s.clone(),
    }
}

/// So many of one character on the end of a text, or why not: asked for a field of two thousand million,
/// printf says no and the shell stays.
fn pad(out: &mut String, c: char, n: usize) -> Result<(), String> {
    out.try_reserve(n).map_err(|_| format!("printf: there is not the memory for a field of {n} characters"))?;
    out.extend(std::iter::repeat_n(c, n));
    Ok(())
}

fn sprintf(format: &str, args: &[Val], convfmt: &str) -> Result<String, String> {
    let f: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut next = 0;
    let arg = |next: &mut usize| -> Val {
        *next += 1;
        args.get(*next - 1).cloned().unwrap_or(Val::Uninit)
    };
    let mut i = 0;
    while i < f.len() {
        if f[i] != '%' {
            out.push(f[i]);
            i += 1;
            continue;
        }
        i += 1;
        if f.get(i) == Some(&'%') {
            out.push('%');
            i += 1;
            continue;
        }
        let (mut left, mut plus, mut space, mut alt, mut zero) = (false, false, false, false, false);
        while let Some(c) = f.get(i) {
            match c {
                '-' => left = true,
                '+' => plus = true,
                ' ' => space = true,
                '#' => alt = true,
                '0' => zero = true,
                _ => break,
            }
            i += 1;
        }
        // a width or a precision: written out, or `*` for the next argument. As a float, so that no row
        // of digits is too long to read
        let number = |i: &mut usize, next: &mut usize| -> Option<f64> {
            if f.get(*i) == Some(&'*') {
                *i += 1;
                let n = val_num(&arg(next)).trunc();
                return Some(if n.is_nan() { 0.0 } else { n });
            }
            let start = *i;
            while f.get(*i).is_some_and(char::is_ascii_digit) {
                *i += 1;
            }
            (*i > start).then(|| f[start..*i].iter().collect::<String>().parse().unwrap_or(f64::INFINITY))
        };
        let mut width = number(&mut i, &mut next).unwrap_or(0.0);
        if width < 0.0 {
            left = true;
            width = -width;
        }
        let prec = if f.get(i) == Some(&'.') {
            i += 1;
            // one below nothing (`%.*f` with -1) is no precision at all
            Some(number(&mut i, &mut next).unwrap_or(0.0)).filter(|p| *p >= 0.0)
        } else {
            None
        };
        if let Some(n) = [Some(width), prec].into_iter().flatten().find(|n| *n > WIDEST) {
            return Err(format!("printf: {n:e} is more than a width or a precision can be"));
        }
        let (width, prec) = (width as usize, prec.map(|p| p as usize));
        // h, l, L, q, j, z, t mean nothing here
        while f.get(i).is_some_and(|c| "hlLqjzt".contains(*c)) {
            i += 1;
        }
        let Some(&conv) = f.get(i) else {
            out.push('%');
            break;
        };
        i += 1;
        // the sign, zeros a precision puts before the digits, the digits themselves with the zeros and
        // the exponent that may follow them, and whether zeros may pad
        let (mut sign, mut lead, mut body, mut numeric) = (String::new(), 0, Digits::default(), true);
        match conv {
            'd' | 'i' | 'o' | 'x' | 'X' | 'u' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G'
                if !val_num(args.get(next).unwrap_or(&Val::Uninit)).is_finite() =>
            {
                // not a number at all: written as gawk writes it whatever the conversion, +inf or -nan
                let s = num_str(val_num(&arg(&mut next)), convfmt);
                body.0 = if conv.is_ascii_uppercase() { s.to_uppercase() } else { s };
                numeric = false;
            }
            'd' | 'i' => {
                let x = val_num(&arg(&mut next));
                let t = x.trunc();
                body.0 = if t.abs() < 9.2e18 { format!("{}", (t.abs()) as u64) } else { format!("{:.0}", t.abs()) };
                if let Some(p) = prec {
                    lead = p.saturating_sub(body.0.len());
                    zero = false;
                }
                sign = if x < 0.0 {
                    "-".into()
                } else if plus {
                    "+".into()
                } else if space {
                    " ".into()
                } else {
                    String::new()
                };
            }
            'o' | 'x' | 'X' | 'u' => {
                let x = val_num(&arg(&mut next)).trunc();
                let n = if x < 0.0 { x as i64 as u64 } else { x as u64 };
                body.0 = match conv {
                    'o' => format!("{n:o}"),
                    'x' => format!("{n:x}"),
                    'X' => format!("{n:X}"),
                    _ => n.to_string(),
                };
                if let Some(p) = prec {
                    lead = p.saturating_sub(body.0.len());
                    zero = false;
                }
                if alt && n != 0 {
                    sign = match conv {
                        'x' => "0x".into(),
                        'X' => "0X".into(),
                        'o' => "0".into(),
                        _ => String::new(),
                    };
                }
            }
            'e' | 'E' | 'f' | 'F' | 'g' | 'G' => {
                let x = val_num(&arg(&mut next));
                let a = x.abs();
                let p = prec.unwrap_or(6);
                body = match conv {
                    'e' | 'E' => fmt_e(a, p, conv == 'E'),
                    'f' | 'F' => fixed(a, p),
                    _ => fmt_g(a, p, alt, conv == 'G'),
                };
                if alt && p == 0 && conv != 'g' && conv != 'G' && !body.0.contains('.') {
                    body.0.push('.');
                }
                sign = if x.is_sign_negative() {
                    "-".into()
                } else if plus {
                    "+".into()
                } else if space {
                    " ".into()
                } else {
                    String::new()
                };
            }
            'c' => {
                numeric = false;
                match arg(&mut next) {
                    Val::Num(n) => body.0.push(char::from_u32(n as u32).unwrap_or('?')),
                    v => {
                        let s = val_str(&v, convfmt);
                        // text from outside that is a number is a character code, as a number is
                        if matches!(v, Val::Input(_)) && looks_numeric(&s) {
                            body.0.push(char::from_u32(str_num(&s) as u32).unwrap_or('?'));
                        } else {
                            // of no text at all, the character that ends one
                            body.0.push(s.chars().next().unwrap_or('\0'));
                        }
                    }
                }
            }
            's' => {
                numeric = false;
                let s = val_str(&arg(&mut next), convfmt);
                match prec {
                    Some(p) => body.0.extend(s.chars().take(p)),
                    None => body.0.push_str(&s),
                }
            }
            '%' => {
                out.push('%');
                continue;
            }
            other => {
                // not a conversion: as it was written
                out.push('%');
                out.push(other);
                continue;
            }
        }
        let (digits, zeros, tail) = body;
        let len = sign.chars().count() + digits.chars().count() + tail.len();
        let gap = width.saturating_sub(len).saturating_sub(lead).saturating_sub(zeros);
        if !left && !(zero && numeric) {
            pad(&mut out, ' ', gap)?;
        }
        out.push_str(&sign);
        if !left && zero && numeric {
            pad(&mut out, '0', gap)?;
        }
        pad(&mut out, '0', lead)?;
        out.push_str(&digits);
        pad(&mut out, '0', zeros)?;
        out.push_str(&tail);
        if left {
            pad(&mut out, ' ', gap)?;
        }
    }
    Ok(out)
}

// ---- where output goes ---------------------------------------------------------------------------------

enum Sink {
    File(HANDLE),
    /// what is meant for a command, kept until the command is run with it
    Cmd(Vec<u8>),
}

struct Reader {
    source: Source,
    /// the file a command's output was put in, to be removed afterwards
    temp: Option<String>,
}

struct Awk<'s, 'p> {
    sh: &'s mut Shell,
    prog: &'p Program,
    globals: Vec<Cell>,
    frames: Vec<Vec<Cell>>,
    record: Rc<str>,
    fields: Vec<Rc<str>>,
    split_done: bool,
    /// where the fields lie in the record, while none of them has been changed: a field is only made
    /// into a text of its own when it is asked for
    spans: Vec<(u32, u32)>,
    lazy: bool,
    regexes: HashMap<Rc<str>, Rc<Regex>>,
    out: Out,
    sinks: Vec<(String, Sink)>,
    readers: Vec<(String, Reader)>,
    /// the main input: which argument is next, the file being read, and records already cut
    arg_at: usize,
    src: Option<Source>,
    queue: VecDeque<String>,
    used_file: bool,
    /// nothing more is waiting on a pipe: show what there is
    idle: bool,
    /// the line end to give the lines printed
    eol: &'static [u8],
    /// input that was not UTF-8 has been seen: output to a file goes back to the code page
    legacy: bool,
    in_range: Vec<bool>,
    status: i32,
    seed: f64,
    rng: u64,
    temps: u32,
    /// the lowest the machine's stack may come: see `stack_floor`
    floor: usize,
    /// the function being run, for the complaint when it has called itself too often
    inside: Option<usize>,
}

fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) | 1
}

/// `name=value` among the file names.
fn assignment(arg: &str) -> Option<(&str, &str)> {
    let (name, value) = arg.split_once('=')?;
    let mut c = name.chars();
    let first = c.next()?;
    ((first.is_ascii_alphabetic() || first == '_') && c.all(|x| x.is_ascii_alphanumeric() || x == '_')).then_some((name, value))
}

/// The byte position of the `n`th character.
fn byte_at(s: &str, n: usize) -> usize {
    if s.is_ascii() {
        return n.min(s.len());
    }
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

fn chars_in(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.chars().count()
    }
}

impl<'s, 'p> Awk<'s, 'p> {
    // ---- values and variables ------------------------------------------------------------------

    fn global_str(&self, slot: usize) -> Rc<str> {
        match &self.globals[slot] {
            Cell::Val(Val::Num(n)) => num_str(*n, "%.6g").into(),
            Cell::Val(v) => val_str(v, "%.6g"),
            Cell::Arr(_) => "".into(),
        }
    }

    fn global_num(&self, slot: usize) -> f64 {
        match &self.globals[slot] {
            Cell::Val(v) => val_num(v),
            Cell::Arr(_) => 0.0,
        }
    }

    fn to_str(&self, v: &Val) -> Rc<str> {
        match v {
            Val::Num(n) if *n != n.trunc() => num_str(*n, &self.global_str(CONVFMT)).into(),
            _ => val_str(v, "%.6g"),
        }
    }

    /// As print shows it: numbers by OFMT.
    fn out_str(&self, v: &Val) -> Rc<str> {
        match v {
            Val::Num(n) if *n != n.trunc() => num_str(*n, &self.global_str(OFMT)).into(),
            _ => val_str(v, "%.6g"),
        }
    }

    fn truth(v: &Val) -> bool {
        match v {
            Val::Uninit => false,
            Val::Num(n) => *n != 0.0,
            Val::Str(s) => !s.is_empty(),
            Val::Input(s) => {
                if looks_numeric(s) {
                    str_num(s) != 0.0
                } else {
                    !s.is_empty()
                }
            }
        }
    }

    fn compare(&self, a: &Val, b: &Val) -> Ordering {
        let numeric = |v: &Val| match v {
            Val::Uninit | Val::Num(_) => true,
            Val::Input(s) => looks_numeric(s),
            Val::Str(_) => false,
        };
        if numeric(a) && numeric(b) {
            return val_num(a).partial_cmp(&val_num(b)).unwrap_or(Ordering::Less);
        }
        self.to_str(a).as_bytes().cmp(self.to_str(b).as_bytes())
    }

    fn ensure_split(&mut self) {
        if self.split_done {
            return;
        }
        let record = self.record.clone();
        let fs = self.global_str(FS);
        self.lazy = false;
        // the usual separators: only note where the fields are
        let one = if fs.len() == 1 && &*fs != "\\" { Some(fs.as_bytes()[0]) } else { None };
        if let Some(sep) = one.filter(|_| record.len() < u32::MAX as usize) {
            if sep == b' ' || !self.global_str(RS).is_empty() {
                let bytes = record.as_bytes();
                self.spans.clear();
                if sep == b' ' {
                    let mut k = 0;
                    while k < bytes.len() {
                        while k < bytes.len() && matches!(bytes[k], b' ' | b'\t' | b'\n') {
                            k += 1;
                        }
                        let start = k;
                        while k < bytes.len() && !matches!(bytes[k], b' ' | b'\t' | b'\n') {
                            k += 1;
                        }
                        if k > start {
                            self.spans.push((start as u32, k as u32));
                        }
                    }
                } else if !bytes.is_empty() {
                    let mut start = 0;
                    for (k, &c) in bytes.iter().enumerate() {
                        if c == sep {
                            self.spans.push((start as u32, k as u32));
                            start = k + 1;
                        }
                    }
                    self.spans.push((start as u32, bytes.len() as u32));
                }
                self.lazy = true;
                self.globals[NF] = Cell::Val(Val::Num(self.spans.len() as f64));
                self.split_done = true;
                return;
            }
        }
        let mut fields = std::mem::take(&mut self.fields);
        fields.clear();
        self.split_text(&record, &fs, None, &mut fields);
        self.fields = fields;
        self.globals[NF] = Cell::Val(Val::Num(self.fields.len() as f64));
        self.split_done = true;
    }

    /// The fields as texts of their own, for when one of them is about to be changed.
    fn solid(&mut self) {
        self.ensure_split();
        if self.lazy {
            self.lazy = false;
            self.fields.clear();
            let record = self.record.clone();
            self.fields.extend(self.spans.iter().map(|&(a, b)| Rc::from(&record[a as usize..b as usize])));
        }
    }

    /// Cut text into fields: by blanks, by one character, or by a regular expression.
    fn split_text(&mut self, s: &str, fs: &str, re: Option<&Regex>, into: &mut Vec<Rc<str>>) {
        if s.is_empty() {
            return;
        }
        if let Some(re) = re {
            let mut at = 0;
            let mut from = 0;
            while let Some((a, b)) = re.span(s, from) {
                if b == a {
                    // nothing matched here: look further on
                    if a >= s.len() {
                        break;
                    }
                    from = a + s[a..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                into.push(s[at..a].into());
                at = b;
                from = b;
            }
            into.push(s[at..].into());
            return;
        }
        let paragraphs = self.global_str(RS).is_empty();
        if fs == " " {
            into.extend(s.split([' ', '\t', '\n']).filter(|p| !p.is_empty()).map(Rc::from));
        } else if fs.is_empty() {
            into.extend(s.chars().map(|c| Rc::from(c.to_string())));
        } else if fs.chars().count() == 1 && fs != "\\" {
            let sep = fs.chars().next().unwrap_or(' ');
            if paragraphs {
                into.extend(s.split([sep, '\n']).map(Rc::from));
            } else {
                into.extend(s.split(sep).map(Rc::from));
            }
        } else {
            let pattern = if paragraphs { format!("({fs})|\n") } else { fs.to_string() };
            match self.regex(&pattern) {
                Ok(re) => self.split_text(s, fs, Some(&re), into),
                Err(_) => into.push(s.into()),
            }
        }
    }

    fn set_record(&mut self, text: Rc<str>) {
        self.record = text;
        self.split_done = false;
    }

    fn field(&mut self, n: f64) -> R<Val> {
        if n < 0.0 {
            return err(format!("there is no field ${n}"));
        }
        let n = n as usize;
        if n == 0 {
            return Ok(Val::Input(self.record.clone()));
        }
        self.ensure_split();
        if self.lazy {
            return Ok(self.spans.get(n - 1).map_or(Val::Uninit, |&(a, b)| Val::Input(Rc::from(&self.record[a as usize..b as usize]))));
        }
        Ok(self.fields.get(n - 1).map_or(Val::Uninit, |f| Val::Input(f.clone())))
    }

    fn rebuild(&mut self) {
        let ofs = self.global_str(OFS);
        let parts: Vec<&str> = self.fields.iter().map(|f| &**f).collect();
        self.record = parts.join(&ofs).into();
        self.globals[NF] = Cell::Val(Val::Num(self.fields.len() as f64));
    }

    /// Make the record `n` fields long. `NF = 1e12` and `$1e12 = 1` are slips of the hand, and are told so.
    fn resize(&mut self, n: usize) -> R<()> {
        self.solid();
        if self.fields.try_reserve(n.saturating_sub(self.fields.len())).is_err() {
            return err(format!("there is not the memory for a record of {n} fields"));
        }
        self.fields.resize(n, "".into());
        Ok(())
    }

    fn set_field(&mut self, n: usize, text: Rc<str>) -> R<()> {
        if n == 0 {
            self.set_record(text);
            return Ok(());
        }
        self.solid();
        if self.fields.len() < n {
            self.resize(n)?;
        }
        self.fields[n - 1] = text;
        self.rebuild();
        Ok(())
    }

    fn get_var(&mut self, v: Var) -> R<Val> {
        let cell = match v {
            Var::Global(k) => {
                if k == NF {
                    self.ensure_split();
                }
                &self.globals[k]
            }
            Var::Local(k) => &self.frames.last().unwrap()[k],
        };
        match cell {
            Cell::Val(v) => Ok(v.clone()),
            Cell::Arr(_) => err(format!("the array {} is used where a value is wanted", self.name_of(v))),
        }
    }

    fn name_of(&self, v: Var) -> String {
        match v {
            Var::Global(k) => self.prog.globals[k].clone(),
            Var::Local(k) => format!("(parameter {})", k + 1),
        }
    }

    fn set_var(&mut self, v: Var, value: Val) -> R<()> {
        if v == Var::Global(NF) {
            self.resize(val_num(&value).max(0.0) as usize)?;
            self.rebuild();
            return Ok(());
        }
        if v == Var::Global(FS) {
            // the record in hand was cut by the old separator
            self.ensure_split();
        }
        let name = self.name_of(v);
        let cell = match v {
            Var::Global(k) => &mut self.globals[k],
            Var::Local(k) => &mut self.frames.last_mut().unwrap()[k],
        };
        if matches!(cell, Cell::Arr(_)) {
            return err(format!("the array {name} cannot be given a value"));
        }
        *cell = Cell::Val(value);
        Ok(())
    }

    fn array(&mut self, v: Var) -> R<Array> {
        let name = self.name_of(v);
        let cell = match v {
            Var::Global(k) => &mut self.globals[k],
            Var::Local(k) => &mut self.frames.last_mut().unwrap()[k],
        };
        match cell {
            Cell::Arr(a) => Ok(a.clone()),
            Cell::Val(Val::Uninit) => {
                let a: Array = Rc::default();
                *cell = Cell::Arr(a.clone());
                Ok(a)
            }
            Cell::Val(_) => err(format!("{name} holds a value and cannot be used as an array")),
        }
    }

    fn key(&mut self, subs: &'p [Expr]) -> R<Rc<str>> {
        if let [one] = subs {
            let v = self.eval(one)?;
            return Ok(self.to_str(&v));
        }
        let sep = self.global_str(SUBSEP);
        let mut key = String::new();
        for (k, s) in subs.iter().enumerate() {
            if k > 0 {
                key.push_str(&sep);
            }
            let v = self.eval(s)?;
            key.push_str(&self.to_str(&v));
        }
        Ok(key.into())
    }

    fn place(&mut self, e: &'p Expr) -> R<Place> {
        Ok(match e {
            Expr::Var(v) => Place::Var(*v),
            Expr::Field(i) => {
                let n = self.num(i)?;
                if n < 0.0 {
                    return err(format!("there is no field ${n}"));
                }
                Place::Field(n as usize)
            }
            Expr::Index(v, subs) => {
                let key = self.key(subs)?;
                Place::Elem(self.array(*v)?, key)
            }
            Expr::Group(inner) => self.place(inner)?,
            _ => return err("that cannot be assigned to"),
        })
    }

    fn load(&mut self, p: &Place) -> R<Val> {
        match p {
            Place::Var(v) => self.get_var(*v),
            Place::Field(n) => self.field(*n as f64),
            Place::Elem(a, key) => Ok(a.borrow_mut().entry(key).clone()),
        }
    }

    fn store(&mut self, p: &Place, value: Val) -> R<()> {
        match p {
            Place::Var(v) => self.set_var(*v, value),
            Place::Field(n) => {
                let text = self.to_str(&value);
                self.set_field(*n, text)
            }
            Place::Elem(a, key) => {
                *a.borrow_mut().entry(key) = value;
                Ok(())
            }
        }
    }

    fn regex(&mut self, text: &str) -> R<Rc<Regex>> {
        if let Some(re) = self.regexes.get(text) {
            return Ok(re.clone());
        }
        let re = Rc::new(ere(text).or_else(err)?);
        if self.regexes.len() > 500 {
            self.regexes.clear();
        }
        self.regexes.insert(text.into(), re.clone());
        Ok(re)
    }

    /// An argument that is a regular expression: written as one, or text to be read as one.
    fn regex_of(&mut self, e: &'p Expr) -> R<Rc<Regex>> {
        if let Expr::Ere(re) = e {
            return Ok(re.clone());
        }
        let text = self.str(e)?;
        self.regex(&text)
    }

    // ---- expressions -----------------------------------------------------------------------------

    fn num(&mut self, e: &'p Expr) -> R<f64> {
        Ok(val_num(&self.eval(e)?))
    }

    fn str(&mut self, e: &'p Expr) -> R<Rc<str>> {
        let v = self.eval(e)?;
        Ok(self.to_str(&v))
    }

    /// Each call and each bracket uses the machine's own stack: the complaint made well before it runs out.
    fn deep<T>(&self) -> R<T> {
        match self.inside {
            Some(f) => err(format!("the function {} calls itself too deeply", self.prog.functions[f].name)),
            None => err(TOO_DEEP),
        }
    }

    fn eval(&mut self, e: &'p Expr) -> R<Val> {
        if too_deep(self.floor) {
            return self.deep();
        }
        let flag = |b: bool| Val::Num(if b { 1.0 } else { 0.0 });
        Ok(match e {
            Expr::Num(n) => Val::Num(*n),
            Expr::Str(s) => Val::Str(s.clone()),
            Expr::Ere(re) => flag(re.is_match(&self.record)),
            Expr::Var(v) => self.get_var(*v)?,
            Expr::Field(i) => {
                let n = self.num(i)?;
                self.field(n)?
            }
            Expr::Index(v, subs) => {
                let key = self.key(subs)?;
                let a = self.array(*v)?;
                let value = a.borrow_mut().entry(&key).clone();
                value
            }
            Expr::Assign(target, op, value) => {
                let place = self.place(target)?;
                let right = self.eval(value)?;
                let result = match op {
                    None => right,
                    Some(op) => {
                        let left = val_num(&self.load(&place)?);
                        Val::Num(arith(*op, left, val_num(&right))?)
                    }
                };
                self.store(&place, result.clone())?;
                result
            }
            Expr::Cond(c, yes, no) => {
                let c = self.eval(c)?;
                if Awk::truth(&c) {
                    self.eval(yes)?
                } else {
                    self.eval(no)?
                }
            }
            Expr::And(a, b) => {
                let a = self.eval(a)?;
                flag(Awk::truth(&a) && Awk::truth(&self.eval(b)?))
            }
            Expr::Or(a, b) => {
                let a = self.eval(a)?;
                flag(Awk::truth(&a) || Awk::truth(&self.eval(b)?))
            }
            Expr::Not(a) => {
                let a = self.eval(a)?;
                flag(!Awk::truth(&a))
            }
            Expr::Neg(a) => Val::Num(-self.num(a)?),
            Expr::Plus(a) => Val::Num(self.num(a)?),
            Expr::Bin(op, a, b) => {
                let a = self.num(a)?;
                let b = self.num(b)?;
                Val::Num(arith(*op, a, b)?)
            }
            Expr::Cmp(rel, a, b) => {
                let a = self.eval(a)?;
                let b = self.eval(b)?;
                let o = self.compare(&a, &b);
                flag(match rel {
                    Rel::Lt => o == Ordering::Less,
                    Rel::Le => o != Ordering::Greater,
                    Rel::Eq => o == Ordering::Equal,
                    Rel::Ne => o != Ordering::Equal,
                    Rel::Gt => o == Ordering::Greater,
                    Rel::Ge => o != Ordering::Less,
                })
            }
            Expr::Match(negated, text, pattern) => {
                let text = self.str(text)?;
                let re = self.regex_of(pattern)?;
                flag(re.is_match(&text) != *negated)
            }
            Expr::Concat(a, b) => {
                let a = self.str(a)?;
                let b = self.str(b)?;
                // `x = x x` in a loop doubles a text until no machine holds it: that ends the program, not the shell
                let mut s = String::new();
                if s.try_reserve_exact(a.len() + b.len()).is_err() {
                    return err(format!("there is not the memory for a text of {} bytes", a.len() as u64 + b.len() as u64));
                }
                s.push_str(&a);
                s.push_str(&b);
                Val::Str(s.into())
            }
            Expr::In(subs, v) => {
                let key = self.key(subs)?;
                let a = self.array(*v)?;
                let has = a.borrow().has(&key);
                flag(has)
            }
            Expr::IncDec(target, by, post) => {
                let place = self.place(target)?;
                let old = val_num(&self.load(&place)?);
                self.store(&place, Val::Num(old + by))?;
                Val::Num(if *post { old } else { old + by })
            }
            Expr::Call(name, args) => self.builtin(name, args)?,
            Expr::User(f, args) => self.call(*f, args)?,
            Expr::Getline(from, into) => self.getline(from, into.as_deref())?,
            Expr::Group(inner) => self.eval(inner)?,
        })
    }

    fn call(&mut self, f: usize, args: &'p [Expr]) -> R<Val> {
        let prog = self.prog;
        let func = &prog.functions[f];
        if args.len() > func.params {
            return err(format!("the function {} is given {} arguments and takes {}", func.name, args.len(), func.params));
        }

        let mut frame = Vec::with_capacity(func.params);
        for (k, &is_array) in func.arrays.iter().enumerate() {
            let cell = match args.get(k) {
                None => Cell::Val(Val::Uninit),
                Some(Expr::Var(v)) => {
                    let existing = match v {
                        Var::Global(g) => &self.globals[*g],
                        Var::Local(l) => &self.frames.last().unwrap()[*l],
                    };
                    match existing {
                        Cell::Arr(a) => Cell::Arr(a.clone()),
                        Cell::Val(Val::Uninit) if is_array => Cell::Arr(self.array(*v)?),
                        Cell::Val(_) => Cell::Val(self.get_var(*v)?),
                    }
                }
                Some(e) => Cell::Val(self.eval(e)?),
            };
            frame.push(cell);
        }
        self.frames.push(frame);
        let outer = self.inside.replace(f);
        let r = self.block(&func.body);
        self.inside = outer;
        self.frames.pop();
        match r {
            Ok(()) | Err(Flow::Break | Flow::Continue) => Ok(Val::Uninit),
            Err(Flow::Return(v)) => Ok(v),
            Err(other) => Err(other),
        }
    }

    // ---- built-in functions ----------------------------------------------------------------------

    fn builtin(&mut self, name: &'static str, args: &'p [Expr]) -> R<Val> {
        let want = |min: usize, max: usize| -> R<()> {
            if args.len() < min || args.len() > max {
                return err(format!("{name} is given {} arguments", args.len()));
            }
            Ok(())
        };
        let text = |s: String| Val::Str(s.into());
        Ok(match name {
            "length" => {
                want(0, 1)?;
                match args.first() {
                    None => Val::Num(chars_in(&self.record) as f64),
                    Some(Expr::Var(v)) => {
                        let is_array = match v {
                            Var::Global(k) => matches!(self.globals[*k], Cell::Arr(_)),
                            Var::Local(k) => matches!(self.frames.last().unwrap()[*k], Cell::Arr(_)),
                        };
                        if is_array {
                            Val::Num(self.array(*v)?.borrow().len() as f64)
                        } else {
                            let s = self.str(&args[0])?;
                            Val::Num(chars_in(&s) as f64)
                        }
                    }
                    Some(e) => {
                        let s = self.str(e)?;
                        Val::Num(chars_in(&s) as f64)
                    }
                }
            }
            "substr" => {
                want(2, 3)?;
                let s = self.str(&args[0])?;
                let len = chars_in(&s) as f64;
                // as gawk has it: fractions are dropped, and a start before the text is the start of it
                let m = self.num(&args[1])?.trunc();
                let start = if m.is_nan() { len + 1.0 } else { m.max(1.0) };
                let end = match args.get(2) {
                    Some(n) => {
                        let n = self.num(n)?.trunc();
                        if n.is_nan() {
                            0.0
                        } else {
                            (start + n).min(len + 1.0)
                        }
                    }
                    None => len + 1.0,
                };
                if end <= start {
                    text(String::new())
                } else {
                    let (a, b) = (byte_at(&s, start as usize - 1), byte_at(&s, end as usize - 1));
                    text(s[a..b].to_string())
                }
            }
            "index" => {
                want(2, 2)?;
                let s = self.str(&args[0])?;
                let t = self.str(&args[1])?;
                Val::Num(s.find(&*t).map_or(0.0, |b| chars_in(&s[..b]) as f64 + 1.0))
            }
            "split" => {
                want(2, 3)?;
                let s = self.str(&args[0])?;
                let Expr::Var(v) = &args[1] else { return err("split wants an array as its second argument") };
                let a = self.array(*v)?;
                let mut parts = Vec::new();
                match args.get(2) {
                    Some(Expr::Ere(re)) => self.split_text(&s, "", Some(re), &mut parts),
                    Some(e) => {
                        let fs = self.str(e)?;
                        self.split_text(&s, &fs, None, &mut parts);
                    }
                    None => {
                        let fs = self.global_str(FS);
                        self.split_text(&s, &fs, None, &mut parts);
                    }
                }
                let mut map = a.borrow_mut();
                map.clear();
                for (k, p) in parts.iter().enumerate() {
                    *map.entry(&(k + 1).to_string()) = Val::Input(p.clone());
                }
                Val::Num(parts.len() as f64)
            }
            "asort" | "asorti" => {
                // gawk's third argument, the order to sort in, is not known here: refused, not passed over
                want(1, 2)?;
                let (Expr::Var(from), None | Some(Expr::Var(_))) = (&args[0], args.get(1)) else {
                    return err(format!("{name} wants the name of an array"));
                };
                let source = self.array(*from)?;
                let mut items: Vec<Val> = {
                    let map = source.borrow();
                    let keys = map.keys();
                    if name == "asorti" {
                        keys.into_iter().map(Val::Str).collect()
                    } else {
                        keys.iter().filter_map(|k| map.get(k).cloned()).collect()
                    }
                };
                // numbers first, by their size, and then texts, by their characters: what gawk does unasked.
                // A field that was not there is an empty text
                let number = |v: &Val| match v {
                    Val::Num(_) => true,
                    Val::Input(s) => looks_numeric(s),
                    Val::Uninit | Val::Str(_) => false,
                };
                let convfmt = self.global_str(CONVFMT);
                items.sort_by(|a, b| match (number(a), number(b)) {
                    (true, true) => val_num(a).partial_cmp(&val_num(b)).unwrap_or(Ordering::Equal),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => val_str(a, &convfmt).as_bytes().cmp(val_str(b, &convfmt).as_bytes()),
                });
                let into = match args.get(1) {
                    Some(Expr::Var(v)) => self.array(*v)?,
                    _ => source,
                };
                let mut map = into.borrow_mut();
                map.clear();
                let n = items.len();
                for (k, v) in items.into_iter().enumerate() {
                    *map.entry(&(k + 1).to_string()) = v;
                }
                Val::Num(n as f64)
            }
            "sub" | "gsub" => {
                want(2, 3)?;
                let re = self.regex_of(&args[0])?;
                let with = self.str(&args[1])?;
                let place = match args.get(2) {
                    Some(target) => self.place(target)?,
                    None => Place::Field(0),
                };
                let old = self.load(&place)?;
                let old = self.to_str(&old);
                let (new, count) = replace(&re, &old, &with, name == "gsub");
                if count > 0 {
                    self.store(&place, Val::Str(new.into()))?;
                }
                Val::Num(count as f64)
            }
            "gensub" => {
                want(3, 4)?;
                let re = self.regex_of(&args[0])?;
                let with = self.str(&args[1])?;
                let how = self.str(&args[2])?;
                let target = match args.get(3) {
                    Some(t) => self.str(t)?,
                    None => self.record.clone(),
                };
                let which = if how.starts_with(['g', 'G']) { 0 } else { (str_num(&how) as usize).max(1) };
                text(gensub(&re, &target, &with, which))
            }
            "match" => {
                want(2, 2)?;
                let s = self.str(&args[0])?;
                let re = self.regex_of(&args[1])?;
                let (start, length) = match re.span(&s, 0) {
                    Some((a, b)) => (chars_in(&s[..a]) as f64 + 1.0, chars_in(&s[a..b]) as f64),
                    None => (0.0, -1.0),
                };
                self.globals[RSTART] = Cell::Val(Val::Num(start));
                self.globals[RLENGTH] = Cell::Val(Val::Num(length));
                Val::Num(start)
            }
            "sprintf" => {
                if args.is_empty() {
                    return err("sprintf wants a format");
                }
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                let format = self.to_str(&vals[0]);
                text(sprintf(&format, &vals[1..], &self.global_str(CONVFMT)).or_else(err)?)
            }
            "tolower" | "toupper" => {
                want(1, 1)?;
                let s = self.str(&args[0])?;
                text(if name == "tolower" { s.to_lowercase() } else { s.to_uppercase() })
            }
            "int" | "sqrt" | "exp" | "log" | "sin" | "cos" => {
                want(1, 1)?;
                let x = self.num(&args[0])?;
                Val::Num(match name {
                    "int" => x.trunc(),
                    "sqrt" => x.sqrt(),
                    "exp" => x.exp(),
                    "log" => x.ln(),
                    "sin" => x.sin(),
                    _ => x.cos(),
                })
            }
            "atan2" => {
                want(2, 2)?;
                let y = self.num(&args[0])?;
                let x = self.num(&args[1])?;
                Val::Num(y.atan2(x))
            }
            "rand" => {
                want(0, 0)?;
                // xorshift64*: plenty for a scripting language's dice
                self.rng ^= self.rng >> 12;
                self.rng ^= self.rng << 25;
                self.rng ^= self.rng >> 27;
                let bits = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
                Val::Num(bits as f64 / (1u64 << 53) as f64)
            }
            "srand" => {
                want(0, 1)?;
                let old = self.seed;
                self.seed = match args.first() {
                    Some(e) => self.num(e)?,
                    None => super::unix_secs(super::now_ft()) as f64,
                };
                self.rng = mix(self.seed.to_bits());
                Val::Num(old)
            }
            "system" => {
                want(1, 1)?;
                let command = self.str(&args[0])?;
                self.out.flush();
                Val::Num(self.sh.subshell(&command) as f64)
            }
            "close" => {
                want(1, 2)?;
                let name = self.str(&args[0])?;
                Val::Num(self.close(&name) as f64)
            }
            "fflush" => {
                self.out.flush();
                Val::Num(0.0)
            }
            "systime" => Val::Num(super::unix_secs(super::now_ft()) as f64),
            "strftime" => {
                want(0, 3)?;
                let format = match args.first() {
                    Some(e) => self.str(e)?,
                    None => "%a %b %e %H:%M:%S %Z %Y".into(),
                };
                let stamp = match args.get(1) {
                    Some(e) => self.num(e)? as i64,
                    None => super::unix_secs(super::now_ft()),
                };
                let utc = match args.get(2) {
                    Some(e) => Awk::truth(&self.eval(e)?),
                    None => false,
                };
                text(super::sys::time_text(&format, stamp, utc))
            }
            "mktime" => {
                want(1, 1)?;
                let spec = self.str(&args[0])?;
                let p: Vec<&str> = spec.split_whitespace().collect();
                let stamp = if p.len() >= 6 {
                    super::sys::when(&format!("{}-{:0>2}-{:0>2} {:0>2}:{:0>2}:{:0>2}", p[0], p[1], p[2], p[3], p[4], p[5]), false)
                } else {
                    None
                };
                Val::Num(stamp.map_or(-1.0, |ft| super::unix_secs(ft) as f64))
            }
            _ => return err(format!("{name} is not a function this awk has")),
        })
    }

    // ---- input -----------------------------------------------------------------------------------

    fn set_global(&mut self, slot: usize, v: Val) {
        self.globals[slot] = Cell::Val(v);
    }

    fn bump(&mut self, slot: usize) {
        let n = self.global_num(slot);
        self.set_global(slot, Val::Num(n + 1.0));
    }

    /// Open the next file named on the command line, doing the `name=value` words met on the way.
    fn open_next(&mut self) -> bool {
        loop {
            let argc = self.global_num(ARGC) as usize;
            if self.arg_at >= argc {
                if self.used_file {
                    return false;
                }
                self.used_file = true;
                self.src = Source::open("-", true).ok();
                return self.src.is_some();
            }
            let arg = match &self.globals[ARGV] {
                Cell::Arr(a) => a.borrow().get(&self.arg_at.to_string()).map_or("".into(), |v| val_str(v, "%.6g")),
                Cell::Val(_) => "".into(),
            };
            self.arg_at += 1;
            if arg.is_empty() {
                continue;
            }
            if let Some((name, value)) = assignment(&arg) {
                if let Some(slot) = self.prog.globals.iter().position(|g| g == name) {
                    let _ = self.set_var(Var::Global(slot), Val::Input(escaped(value).into()));
                }
                continue;
            }
            self.used_file = true;
            let path = if &*arg == "-" { "-".to_string() } else { to_windows(&arg) };
            match Source::open(&path, true) {
                Ok(s) => {
                    self.src = Some(s);
                    self.set_global(FILENAME, Val::Str(arg));
                    self.set_global(FNR, Val::Num(0.0));
                    return true;
                }
                Err(e) => {
                    self.out.flush();
                    io::errln(&format!("awk: {e}"));
                    self.status = 2;
                }
            }
        }
    }

    fn text_of(&mut self, bytes: &[u8]) -> String {
        match decode(bytes) {
            Cow::Borrowed(s) => s.to_string(),
            Cow::Owned(s) => {
                self.legacy = true;
                s
            }
        }
    }

    /// Cut everything that is left of a file into records, for an RS that is not the newline.
    fn cut_records(&mut self, text: &str, rs: &str) -> R<()> {
        if rs.is_empty() {
            // paragraphs: blank lines between them, any number
            for para in text.trim_matches('\n').split("\n\n") {
                let para = para.trim_matches('\n');
                if !para.is_empty() {
                    self.queue.push_back(para.to_string());
                }
            }
            return Ok(());
        }
        let mut parts: Vec<&str> = Vec::new();
        if rs.chars().count() == 1 {
            parts.extend(text.split(rs));
        } else {
            let re = self.regex(rs)?;
            let mut at = 0;
            let mut from = 0;
            while let Some((a, b)) = re.span(text, from) {
                if a == b {
                    if a >= text.len() {
                        break;
                    }
                    from = a + text[a..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                parts.push(&text[at..a]);
                at = b;
                from = b;
            }
            parts.push(&text[at..]);
        }
        // what follows the last separator is a record only if there is something in it
        if parts.last().is_some_and(|p| p.is_empty() || *p == "\n") {
            parts.pop();
        }
        self.queue.extend(parts.into_iter().map(str::to_string));
        Ok(())
    }

    fn next_record(&mut self) -> R<Option<Rc<str>>> {
        loop {
            if let Some(r) = self.queue.pop_front() {
                return Ok(Some(r.into()));
            }
            if self.src.is_none() && !self.open_next() {
                return Ok(None);
            }
            let rs = self.global_str(RS);
            if &*rs == "\n" {
                let src = self.src.as_mut().unwrap();
                let Some(line) = src.line() else {
                    // a file that could not be read to its end: said, and the run has failed
                    if let Some(e) = src.error() {
                        self.out.flush();
                        io::errln(&format!("awk: {e}"));
                        self.status = 2;
                    }
                    self.src = None;
                    continue;
                };
                let (body, end) = (line.body.to_vec(), line.end);
                self.idle = self.src.as_ref().is_some_and(Source::idle);
                self.eol = end;
                return Ok(Some(self.text_of(&body).into()));
            }
            let data = self.src.take().unwrap().rest().or_else(err)?;
            self.eol = eol_of(&data);
            let text = self.text_of(&data).replace("\r\n", "\n");
            self.cut_records(&text, &rs)?;
        }
    }

    /// A stream opened by `getline < file` or `command | getline`.
    fn reader(&mut self, name: &str, command: bool) -> Option<usize> {
        if let Some(k) = self.readers.iter().position(|r| r.0 == name) {
            return Some(k);
        }
        let reader = if command {
            let temp = self.temp_name();
            self.out.flush();
            self.sh.subshell(&format!("({name}) > \"{temp}\""));
            Reader { source: Source::open(&temp, true).ok()?, temp: Some(temp) }
        } else {
            let path = if name == "-" || name == "/dev/stdin" { "-".to_string() } else { to_windows(name) };
            Reader { source: Source::open(&path, true).ok()?, temp: None }
        };
        self.readers.push((name.to_string(), reader));
        Some(self.readers.len() - 1)
    }

    fn temp_name(&mut self) -> String {
        self.temps += 1;
        let dir = get_env("TEMP").or_else(|| get_env("TMP")).unwrap_or_else(|| ".".into());
        format!("{}\\cmd-rs-awk-{}-{}.tmp", dir.trim_end_matches('\\'), unsafe { GetCurrentProcessId() }, self.temps)
    }

    fn getline(&mut self, from: &'p Get, into: Option<&'p Expr>) -> R<Val> {
        let place = match into {
            Some(e) => Some(self.place(e)?),
            None => None,
        };
        let line: Rc<str> = match from {
            Get::Main => match self.next_record()? {
                Some(r) => {
                    self.bump(NR);
                    self.bump(FNR);
                    r
                }
                None => return Ok(Val::Num(0.0)),
            },
            Get::File(e) | Get::Cmd(e) => {
                let name = self.str(e)?;
                let Some(k) = self.reader(&name, matches!(from, Get::Cmd(_))) else { return Ok(Val::Num(-1.0)) };
                let Some(line) = self.readers[k].1.source.line() else {
                    // -1 for a file that could not be read on, 0 for its end
                    return Ok(Val::Num(if self.readers[k].1.source.error().is_some() { -1.0 } else { 0.0 }));
                };
                let body = line.body.to_vec();
                if matches!(from, Get::Cmd(_)) {
                    self.bump(NR);
                }
                self.text_of(&body).into()
            }
        };
        match place {
            Some(p) => self.store(&p, Val::Input(line))?,
            None => self.set_record(line),
        }
        Ok(Val::Num(1.0))
    }

    // ---- output ----------------------------------------------------------------------------------

    /// Text as the bytes to write: each newline as the input's kind of line end, and in the encoding the
    /// input came in.
    fn bytes_of(&self, text: &str) -> Vec<u8> {
        let text: Cow<str> = if self.eol == b"\r\n" && text.contains('\n') {
            let mut s = String::with_capacity(text.len() + 8);
            let mut last = '\0';
            for c in text.chars() {
                if c == '\n' && last != '\r' {
                    s.push('\r');
                }
                s.push(c);
                last = c;
            }
            Cow::Owned(s)
        } else {
            Cow::Borrowed(text)
        };
        if self.legacy && !text.is_ascii() {
            io::encode(&text, console_cp())
        } else {
            text.into_owned().into_bytes()
        }
    }

    fn write(&mut self, to: &'p Option<(&'static str, Expr)>, text: &str) -> R<()> {
        let Some((how, target)) = to else {
            let bytes = self.bytes_of(text);
            self.out.bytes(&bytes);
            return Ok(());
        };
        let name = self.str(target)?;
        let bytes = self.bytes_of(text);
        if *how != "|" && (&*name == "/dev/stdout" || &*name == "-") {
            self.out.bytes(&bytes);
            return Ok(());
        }
        if *how != "|" && &*name == "/dev/stderr" {
            self.out.flush();
            io::write_bytes(io::stderr(), &bytes);
            return Ok(());
        }
        // two spellings of one file are one file here
        let name: Rc<str> = if *how == "|" { name } else { to_windows(&name).to_lowercase().into() };
        let k = match self.sinks.iter().position(|s| s.0 == *name) {
            Some(k) => k,
            None => {
                let sink = if *how == "|" {
                    Sink::Cmd(Vec::new())
                } else {
                    match super::create(&name, *how == ">>") {
                        Ok(h) => Sink::File(h),
                        Err(e) => return err(format!("cannot write to {e}")),
                    }
                };
                self.sinks.push((name.to_string(), sink));
                self.sinks.len() - 1
            }
        };
        match &mut self.sinks[k].1 {
            Sink::File(h) => {
                if !io::write_bytes(*h, &bytes) {
                    return err(format!("writing to {name} failed"));
                }
            }
            Sink::Cmd(held) => held.extend_from_slice(&bytes),
        }
        Ok(())
    }

    fn finish(&mut self, name: &str, sink: Sink) -> i32 {
        match sink {
            Sink::File(h) => {
                unsafe { CloseHandle(h) };
                0
            }
            Sink::Cmd(held) => {
                let temp = self.temp_name();
                if super::write_file(&temp, &held).is_err() {
                    return -1;
                }
                self.out.flush();
                let code = self.sh.subshell(&format!("({name}) < \"{temp}\""));
                unsafe { DeleteFileW(w(&temp).as_ptr()) };
                code
            }
        }
    }

    fn close(&mut self, name: &str) -> i32 {
        let mut result = -1;
        let file = to_windows(name).to_lowercase();
        if let Some(k) = self.sinks.iter().position(|s| s.0 == name || (matches!(s.1, Sink::File(_)) && s.0 == file)) {
            let (name, sink) = self.sinks.remove(k);
            result = self.finish(&name, sink);
        }
        if let Some(k) = self.readers.iter().position(|r| r.0 == name) {
            let (_, reader) = self.readers.remove(k);
            let temp = reader.temp.clone();
            drop(reader);
            if let Some(t) = temp {
                unsafe { DeleteFileW(w(&t).as_ptr()) };
            }
            result = 0;
        }
        result
    }

    fn close_all(&mut self) {
        self.out.flush();
        while let Some((name, sink)) = self.sinks.pop() {
            self.finish(&name, sink);
        }
        while let Some((_, reader)) = self.readers.pop() {
            let temp = reader.temp.clone();
            drop(reader);
            if let Some(t) = temp {
                unsafe { DeleteFileW(w(&t).as_ptr()) };
            }
        }
    }

    // ---- statements ------------------------------------------------------------------------------

    fn block(&mut self, body: &'p [Stmt]) -> R<()> {
        for s in body {
            self.exec(s)?;
        }
        Ok(())
    }

    /// Run a loop's body; false when the loop is to stop.
    fn turn(&mut self, body: &'p Stmt) -> R<bool> {
        if self.out.stop() {
            return Err(Flow::Exit(if interrupted() { 130 } else { 0 }));
        }
        match self.exec(body) {
            Ok(()) | Err(Flow::Continue) => Ok(true),
            Err(Flow::Break) => Ok(false),
            Err(other) => Err(other),
        }
    }

    fn exec(&mut self, s: &'p Stmt) -> R<()> {
        if too_deep(self.floor) {
            return self.deep();
        }
        match s {
            Stmt::Expr(e) => {
                self.eval(e)?;
            }
            Stmt::Print(items, to) => {
                let mut text = String::new();
                if items.is_empty() {
                    text.push_str(&self.record);
                } else {
                    let ofs = self.global_str(OFS);
                    for (k, item) in items.iter().enumerate() {
                        if k > 0 {
                            text.push_str(&ofs);
                        }
                        let v = self.eval(item)?;
                        text.push_str(&self.out_str(&v));
                    }
                }
                text.push_str(&self.global_str(ORS));
                self.write(to, &text)?;
            }
            Stmt::Printf(items, to) => {
                let mut vals = Vec::with_capacity(items.len());
                for item in items {
                    vals.push(self.eval(item)?);
                }
                let format = self.to_str(&vals[0]);
                let text = sprintf(&format, &vals[1..], &self.global_str(CONVFMT)).or_else(err)?;
                self.write(to, &text)?;
            }
            Stmt::If(cond, yes, no) => {
                let c = self.eval(cond)?;
                if Awk::truth(&c) {
                    self.exec(yes)?;
                } else if let Some(no) = no {
                    self.exec(no)?;
                }
            }
            Stmt::While(cond, body) => loop {
                let c = self.eval(cond)?;
                if !Awk::truth(&c) || !self.turn(body)? {
                    break;
                }
            },
            Stmt::Do(body, cond) => loop {
                if !self.turn(body)? {
                    break;
                }
                let c = self.eval(cond)?;
                if !Awk::truth(&c) {
                    break;
                }
            },
            Stmt::For(init, cond, step, body) => {
                if let Some(init) = init {
                    self.exec(init)?;
                }
                loop {
                    if let Some(cond) = cond {
                        let c = self.eval(cond)?;
                        if !Awk::truth(&c) {
                            break;
                        }
                    }
                    if !self.turn(body)? {
                        break;
                    }
                    if let Some(step) = step {
                        self.exec(step)?;
                    }
                }
            }
            Stmt::ForIn(key, array, body) => {
                let a = self.array(*array)?;
                let keys = a.borrow().keys();
                for k in keys {
                    // one deleted on the way round is not visited
                    if !a.borrow().has(&k) {
                        continue;
                    }
                    self.set_var(*key, Val::Input(k))?;
                    if !self.turn(body)? {
                        break;
                    }
                }
            }
            Stmt::Block(body) => self.block(body)?,
            Stmt::Next => return Err(Flow::Next),
            Stmt::NextFile => return Err(Flow::NextFile),
            Stmt::Exit(code) => {
                let code = match code {
                    Some(e) => self.num(e)? as i32,
                    None => self.status,
                };
                return Err(Flow::Exit(code));
            }
            Stmt::Return(value) => {
                let v = match value {
                    Some(e) => self.eval(e)?,
                    None => Val::Uninit,
                };
                return Err(Flow::Return(v));
            }
            Stmt::Break => return Err(Flow::Break),
            Stmt::Continue => return Err(Flow::Continue),
            Stmt::Delete(array, subs) => {
                let a = self.array(*array)?;
                match subs {
                    Some(subs) => {
                        let key = self.key(subs)?;
                        a.borrow_mut().remove(&key);
                    }
                    None => a.borrow_mut().clear(),
                }
            }
        }
        Ok(())
    }

    /// Do the rules of one kind. `Ok(false)`: the program said exit (the code is in `status`).
    fn rules(&mut self, which: fn(&Pattern) -> bool) -> R<bool> {
        let prog = self.prog;
        for rule in prog.rules.iter().filter(|r| which(&r.pattern)) {
            if let Some(action) = &rule.action {
                match self.block(action) {
                    Ok(()) => {}
                    Err(Flow::Exit(code)) => {
                        self.status = code;
                        return Ok(false);
                    }
                    Err(Flow::Next | Flow::NextFile) => return err("next is for the rules that read records"),
                    Err(Flow::Break | Flow::Continue | Flow::Return(_)) => {}
                    Err(other) => return Err(other),
                }
            }
        }
        Ok(true)
    }

    /// One record through the main rules. `Ok(false)`: exit.
    fn record_rules(&mut self) -> R<bool> {
        let prog = self.prog;
        for (k, rule) in prog.rules.iter().enumerate() {
            let fits = match &rule.pattern {
                Pattern::Begin | Pattern::End => continue,
                Pattern::Always => true,
                Pattern::When(e) => {
                    let v = self.eval(e)?;
                    Awk::truth(&v)
                }
                Pattern::Range(first, last) => {
                    if !self.in_range[k] {
                        let v = self.eval(first)?;
                        self.in_range[k] = Awk::truth(&v);
                    }
                    if self.in_range[k] {
                        let v = self.eval(last)?;
                        if Awk::truth(&v) {
                            self.in_range[k] = false;
                        }
                        true
                    } else {
                        false
                    }
                }
            };
            if !fits {
                continue;
            }
            let done = match &rule.action {
                Some(action) => self.block(action),
                None => {
                    let mut text = self.record.to_string();
                    text.push_str(&self.global_str(ORS));
                    let bytes = self.bytes_of(&text);
                    self.out.bytes(&bytes);
                    Ok(())
                }
            };
            match done {
                Ok(()) | Err(Flow::Break | Flow::Continue | Flow::Return(_)) => {}
                Err(Flow::Next) => break,
                Err(Flow::NextFile) => {
                    self.src = None;
                    self.queue.clear();
                    break;
                }
                Err(Flow::Exit(code)) => {
                    self.status = code;
                    return Ok(false);
                }
                Err(other) => return Err(other),
            }
        }
        Ok(true)
    }

    fn run(&mut self) -> R<()> {
        // exit in BEGIN: nothing is read, and END is still done (as gawk has it)
        let mut go_on = self.rules(|p| matches!(p, Pattern::Begin))?;
        let reads = self.prog.rules.iter().any(|r| !matches!(r.pattern, Pattern::Begin));
        if !reads {
            return Ok(());
        }
        if !go_on {
        } else if self.prog.rules.iter().any(|r| !matches!(r.pattern, Pattern::Begin | Pattern::End)) {
            while let Some(record) = self.next_record()? {
                self.set_record(record);
                self.bump(NR);
                self.bump(FNR);
                go_on = self.record_rules()?;
                if !go_on {
                    break;
                }
                if self.idle {
                    self.out.flush();
                }
                if self.out.stop() {
                    self.status = if interrupted() { 130 } else { self.status };
                    return Ok(());
                }
            }
        } else {
            // only END: the records are still counted, and the last one is still there
            while let Some(record) = self.next_record()? {
                self.set_record(record);
                self.bump(NR);
                self.bump(FNR);
                if interrupted() {
                    self.status = 130;
                    return Ok(());
                }
            }
        }
        let _ = go_on;
        self.rules(|p| matches!(p, Pattern::End))?;
        Ok(())
    }
}

fn arith(op: Op, a: f64, b: f64) -> R<f64> {
    Ok(match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => {
            if b == 0.0 {
                return err("division by zero");
            }
            a / b
        }
        Op::Mod => {
            if b == 0.0 {
                return err("division by zero in %");
            }
            a % b
        }
        Op::Pow => a.powf(b),
    })
}

/// What sub and gsub put in: `&` is what matched, `\&` an ampersand, `\\` a backslash.
fn filled(with: &str, matched: &str, out: &mut String) {
    let mut c = with.chars().peekable();
    while let Some(ch) = c.next() {
        match ch {
            '\\' if matches!(c.peek(), Some('&' | '\\')) => out.push(c.next().unwrap()),
            '&' => out.push_str(matched),
            other => out.push(other),
        }
    }
}

/// sub and gsub: the new text and how many replacements were made.
fn replace(re: &Regex, s: &str, with: &str, all: bool) -> (String, usize) {
    let mut out = String::with_capacity(s.len() + 16);
    let mut count = 0;
    let mut pos = 0;
    let mut last_end = usize::MAX;
    while pos <= s.len() {
        let Some((a, b)) = re.span(s, pos) else { break };
        if a == b {
            let next = a + s[a..].chars().next().map_or(0, char::len_utf8);
            if a == last_end {
                // nothing, right behind a match: not a place of its own
                if a >= s.len() {
                    break;
                }
                out.push_str(&s[pos..next]);
                pos = next;
                continue;
            }
            out.push_str(&s[pos..a]);
            filled(with, "", &mut out);
            count += 1;
            out.push_str(&s[a..next]);
            pos = next;
            if a >= s.len() {
                pos = s.len() + 1;
                break;
            }
        } else {
            out.push_str(&s[pos..a]);
            filled(with, &s[a..b], &mut out);
            count += 1;
            pos = b;
            last_end = b;
        }
        if !all {
            break;
        }
    }
    if pos <= s.len() {
        out.push_str(&s[pos..]);
    }
    (out, count)
}

/// gensub: every match (`which` 0) or one of them replaced, with `\1`..`\9` and `\0`/`&` in the new text.
fn gensub(re: &Regex, s: &str, with: &str, which: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    let rep: Vec<char> = with.chars().collect();
    let mut out = String::new();
    let (mut pos, mut n, mut last_end) = (0, 0, usize::MAX);
    while pos <= chars.len() {
        let Some(caps) = re.find(&chars, pos) else { break };
        let (a, b) = caps[0].unwrap_or((pos, pos));
        if a == b && a == last_end {
            if a >= chars.len() {
                break;
            }
            out.push(chars[a]);
            pos = a + 1;
            continue;
        }
        out.extend(&chars[pos..a]);
        n += 1;
        if which == 0 || which == n {
            let mut i = 0;
            while i < rep.len() {
                match rep[i] {
                    '\\' if rep.get(i + 1).is_some_and(char::is_ascii_digit) => {
                        if let Some(Some((x, y))) = caps.get(rep[i + 1] as usize - '0' as usize) {
                            out.extend(&chars[*x..*y]);
                        }
                        i += 1;
                    }
                    '\\' if matches!(rep.get(i + 1), Some('&' | '\\')) => {
                        out.push(rep[i + 1]);
                        i += 1;
                    }
                    '&' => out.extend(&chars[a..b]),
                    c => out.push(c),
                }
                i += 1;
            }
        } else {
            out.extend(&chars[a..b]);
        }
        if a == b {
            if a >= chars.len() {
                pos = chars.len() + 1;
                break;
            }
            out.push(chars[a]);
            pos = a + 1;
        } else {
            pos = b;
            last_end = b;
        }
        if which != 0 && n >= which {
            break;
        }
    }
    if pos <= chars.len() {
        out.extend(&chars[pos..]);
    }
    out
}

pub fn awk(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let valued = ["F", "v", "f", "i", "field-separator", "assign", "file", "include"];
    let (o, mut rest) = match leading(cmd, tail, &valued, Some("")) {
        Ok(v) => v,
        Err(code) => return code,
    };
    // gawk's -i loads a library, and `-i inplace` rewrites the files: neither is done here, and taking the
    // word for a program would be worse than saying so
    if let Some(what) = o.val(&["i", "include"]) {
        return fail(cmd, &format!("-i {what} is not supported: write to another file and move it over the first")) + 1;
    }
    let mut source = String::new();
    for file in o.vals(&["f", "file"]) {
        match slurp(&to_windows(file)) {
            Ok(data) => {
                source.push_str(&decode(&as_text(data)));
                source.push('\n');
            }
            Err(e) => return fail(cmd, &e) + 1,
        }
    }
    if source.is_empty() {
        if rest.is_empty() {
            return fail(cmd, "usage: awk [-F separator] [-v name=value] 'program' [file...]");
        }
        source = rest.remove(0).text;
    }
    let prog = match parse(&source) {
        Ok(p) => p,
        Err(e) => return fail(cmd, &e),
    };
    let mut globals: Vec<Cell> = prog.globals.iter().map(|_| Cell::Val(Val::Uninit)).collect();
    let text = |s: &str| Cell::Val(Val::Str(s.into()));
    globals[NR] = Cell::Val(Val::Num(0.0));
    globals[NF] = Cell::Val(Val::Num(0.0));
    globals[FNR] = Cell::Val(Val::Num(0.0));
    globals[FS] = text(" ");
    globals[OFS] = text(" ");
    globals[ORS] = text("\n");
    globals[RS] = text("\n");
    globals[FILENAME] = text("");
    globals[SUBSEP] = text("\x1c");
    globals[RSTART] = Cell::Val(Val::Num(0.0));
    globals[RLENGTH] = Cell::Val(Val::Num(-1.0));
    globals[CONVFMT] = text("%.6g");
    globals[OFMT] = text("%.6g");
    let mut environ = Map::default();
    for (name, value) in super::sys::environment() {
        *environ.entry(&name) = Val::Input(value.into());
    }
    globals[ENVIRON] = Cell::Arr(Rc::new(RefCell::new(environ)));
    // the files: wildcards are opened up as a Unix shell would have done, name=value words are left alone
    let mut argv = Map::default();
    *argv.entry("0") = Val::Str("awk".into());
    let mut argc = 1;
    for a in rest {
        let words = if assignment(&a.text).is_some() || a.text == "-" { vec![a.text.clone()] } else { operands(std::slice::from_ref(&a)) };
        for word in words {
            *argv.entry(&argc.to_string()) = Val::Input(word.into());
            argc += 1;
        }
    }
    globals[ARGV] = Cell::Arr(Rc::new(RefCell::new(argv)));
    globals[ARGC] = Cell::Val(Val::Num(argc as f64));
    if let Some(fs) = o.val(&["F", "field-separator"]) {
        globals[FS] = text(&escaped(fs));
    }
    let mut awk = Awk {
        sh,
        prog: &prog,
        globals,
        frames: Vec::new(),
        record: "".into(),
        fields: Vec::new(),
        split_done: false,
        spans: Vec::new(),
        lazy: false,
        regexes: HashMap::new(),
        out: Out::new(),
        sinks: Vec::new(),
        readers: Vec::new(),
        arg_at: 1,
        src: None,
        queue: VecDeque::new(),
        used_file: false,
        idle: false,
        eol: b"\r\n",
        legacy: false,
        in_range: vec![false; prog.rules.len()],
        status: 0,
        seed: 0.0,
        rng: mix(0),
        temps: 0,
        floor: stack_floor(),
        inside: None,
    };
    for spec in o.vals(&["v", "assign"]) {
        let Some((name, value)) = assignment(spec) else {
            return fail(cmd, &format!("-v wants name=value, not '{spec}'"));
        };
        if let Some(slot) = prog.globals.iter().position(|g| g == name) {
            if awk.set_var(Var::Global(slot), Val::Input(escaped(value).into())).is_err() {
                return fail(cmd, &format!("-v cannot set '{name}'")) + 1;
            }
        }
    }
    let result = awk.run();
    awk.close_all();
    match result {
        Ok(()) => awk.status,
        Err(Flow::Exit(code)) => code,
        Err(Flow::Error(msg)) => {
            awk.out.flush();
            fail(cmd, &msg) + 1
        }
        Err(_) => awk.status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(str_num("  12abc"), 12.0);
        assert_eq!(str_num("-1.5e2x"), -150.0);
        assert_eq!(str_num(".5"), 0.5);
        assert_eq!(str_num("e5"), 0.0);
        assert_eq!(str_num("1e"), 1.0);
        assert!(looks_numeric(" 10 "));
        assert!(looks_numeric("-.5e-3"));
        assert!(!looks_numeric("10x"));
        assert!(!looks_numeric(""));
        assert!(!looks_numeric("."));
        assert_eq!(num_str(3.0, "%.6g"), "3");
        assert_eq!(num_str(0.1 + 0.2, "%.6g"), "0.3");
        assert_eq!(num_str(1e20, "%.6g"), "100000000000000000000");
        assert_eq!(num_str(123456789.5, "%.6g"), "1.23457e+08");
        assert_eq!(num_str(std::f64::consts::PI, "%.2f"), "3.14");
    }

    #[test]
    fn formats() {
        let n = |x: f64| Val::Num(x);
        let s = |x: &str| Val::Str(x.into());
        let f = |format: &str, args: &[Val]| sprintf(format, args, "%.6g").unwrap();
        assert_eq!(f("%5d|%-5d|%05d|%+d", &[n(42.0), n(42.0), n(42.0), n(42.0)]), "   42|42   |00042|+42");
        assert_eq!(f("%x %X %o %#x %c%c", &[n(255.0), n(255.0), n(8.0), n(255.0), n(65.0), s("hello")]), "ff FF 10 0xff Ah");
        assert_eq!(
            f("%.2f %8.3f %e %g %g %g", &[n(std::f64::consts::PI), n(2.5), n(1500.0), n(0.0001), n(1e-5), n(1234567.0)]),
            "3.14    2.500 1.500000e+03 0.0001 1e-05 1.23457e+06"
        );
        assert_eq!(f("[%5s][%-5s][%.2s] 100%% %d", &[s("ab"), s("ab"), s("abcdef"), s("7x")]), "[   ab][ab   ][ab] 100% 7");
        assert_eq!(f("%*d|%-*d|%.*f", &[n(4.0), n(7.0), n(4.0), n(7.0), n(1.0), n(2.55)]), "   7|7   |2.5");
        assert_eq!(f("%d %s", &[]), "0 ");
        assert_eq!(f("%05.1f %-8.3e|", &[n(-2.25), n(12345.678)]), "-02.2 1.235e+04|");
        assert_eq!(
            f("%.3d|%5.3d|%-5.3d|%05.3d|%.3x|%#.5x", &[n(7.0), n(7.0), n(7.0), n(7.0), n(10.0), n(255.0)]),
            "007|  007|007  |  007|00a|0x000ff"
        );
        // what gawk does at the edges: no precision for one below nothing, the sign of what is no number
        assert_eq!(f("%.*f|%*.*s|%5%|%c|", &[n(-1.0), n(2.5), n(3.0), n(-1.0), s("abcdef"), s("")]), "2.500000|abcdef|%|\0|");
        assert_eq!(
            f(
                "%d|%5.1f|%X|%+e|%05g|%-6i|",
                &[n(f64::INFINITY), n(f64::NEG_INFINITY), n(f64::INFINITY), n(f64::INFINITY), n(f64::INFINITY), n(f64::NEG_INFINITY)]
            ),
            "+inf| -inf|+INF|+inf| +inf|-inf  |"
        );
    }

    /// Widths and precisions that Rust's own formatting gives up on (the panic closed the shell), and those
    /// that no memory holds.
    #[test]
    fn long_formats() {
        let n = |x: f64| Val::Num(x);
        let f = |format: &str, args: &[Val]| sprintf(format, args, "%.6g");
        let long = f("%.70000f|%.70000e|%.70000g|%#.70000g|%70000d|%-70000d|%070000d|%.70000d|%.70000x", &vec![n(1.0); 9]).unwrap();
        let parts: Vec<&str> = long.split('|').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [70002, 70006, 1, 70001, 70000, 70000, 70000, 70000, 70000]);
        assert!(parts[0].starts_with("1.000") && parts[1].ends_with("000e+00") && parts[3].ends_with("000") && parts[4].ends_with("  1"));
        assert!(parts[5].starts_with("1  ") && parts[6].ends_with("0001") && parts[7].ends_with("0001"));
        // every digit a number has, and then zeros
        let tenth = f("%.1200f", &[n(0.1)]).unwrap();
        assert!(tenth.starts_with("0.1000000000000000055511151231257827021181583404541015625000") && tenth.len() == 1202);
        assert_eq!(f("%.1200e", &[n(0.5)]).unwrap().len(), 1206);
        assert_eq!(num_str(0.1, "%.70000g"), "0.1000000000000000055511151231257827021181583404541015625");
        for format in ["%99999999999d", "%.99999999999d", "%.99999999999f", "%99999999999999999999999s", "%*d", "%-*d", "%.*e"] {
            assert!(f(format, &[n(9.3e18), n(1.0)]).is_err(), "{format}");
        }
        assert!(f("%*d", &[n(-9.3e18), n(1.0)]).is_err());
        assert!(f("%*d", &[n(f64::INFINITY), n(1.0)]).is_err());
        assert_eq!(f("%*d|", &[n(f64::NAN), n(1.0)]).unwrap(), "1|");
        // a format that cannot be used leaves a number as it would be without one
        assert_eq!(num_str(0.5, "%99999999999d"), "0.5");
    }

    #[test]
    fn replacing() {
        let re = |p: &str| ere(p).unwrap();
        assert_eq!(replace(&re("x*"), "abc", "-", true), ("-a-b-c-".to_string(), 4));
        assert_eq!(replace(&re("a*"), "baaac", "x", true), ("xbxcx".to_string(), 3));
        assert_eq!(replace(&re("o"), "foo boo", "[&]", false), ("f[o]o boo".to_string(), 1));
        assert_eq!(replace(&re("o+"), "foo boo", "<\\&&>", true), ("f<&oo> b<&oo>".to_string(), 2));
        assert_eq!(replace(&re("z"), "abc", "y", true), ("abc".to_string(), 0));
        assert_eq!(replace(&re("^"), "abc", ">", true), (">abc".to_string(), 1));
        assert_eq!(replace(&re("$"), "abc", "<", true), ("abc<".to_string(), 1));
        assert_eq!(gensub(&re("(a)(b)"), "ab ab ab", "\\2\\1", 0), "ba ba ba");
        assert_eq!(gensub(&re("ab"), "ab ab ab", "[&]", 2), "ab [ab] ab");
    }
}
