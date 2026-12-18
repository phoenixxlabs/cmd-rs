//! Unix commands that are part of the shell itself: ls, grep, sed, head, tail, wc, sort, find, ps, kill...
//!
//! They run when no real program of that name is installed (a `grep.exe` on PATH wins), so a name that
//! cmd.exe would answer with "is not recognized" does something useful instead. A few names that already
//! mean something to cmd (`find`, `sort`, `date`, `time`, `mkdir`) switch to their Unix meaning only at the
//! prompt, and only when the arguments are plainly Unix ones.
//!
//! Text goes through unchanged: lines are matched as UTF-8 (or the console code page when they are not
//! valid UTF-8), UTF-16 files are read as text, and CRLF line endings are kept as they are.

/// The options of a command, or out with the error code when they are wrong. `$known` names the options
/// that take no value, separated by blanks. Anything else is refused before the command does its work:
/// `rm --dry-run x` must not delete x. Never list an option that changes what is written or deleted
/// unless the command acts on it.
macro_rules! options {
    ($cmd:expr, $tail:expr, $valued:expr, $numbers:expr, $known:expr) => {
        match opts($cmd, $tail, $valued, $numbers, Some($known)) {
            Ok(o) => o,
            Err(code) => return code,
        }
    };
}

/// An input opened for reading, or a complaint and on to the next one. A file that the output goes to is
/// refused: it would grow for as long as it is read.
macro_rules! source {
    ($out:expr, $cmd:expr, $name:expr, $text:expr, $r:ident) => {
        match Source::open($name, $text) {
            Ok(s) if s.is_output() => {
                $r = $out.fail($cmd, &format!("{}: input file is output file", $name));
                continue;
            }
            Ok(s) => s,
            Err(e) => {
                $r = $out.fail($cmd, &e);
                continue;
            }
        }
    };
}

pub mod regex;

mod archive;
mod awk;
mod awkrun;
mod diff;
mod extra;
mod files;
mod grep;
pub(crate) mod largest;
pub(crate) mod maintenance;
mod more;
mod pager;
mod sys;
mod text;

use files::beside;
pub use sys::alias_list;

use crate::bridge::to_windows;
use crate::io;
use crate::shell::{console_cp, Shell};
use crate::win::*;
use std::borrow::Cow;
use std::ptr::{null, null_mut};

/// One word of a command line, with its quotes taken off.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arg {
    pub text: String,
    /// it was in quotes, or some of it was
    pub quoted: bool,
    /// For a word quoted only in part (`"my dir"/*.txt`): which of its characters were. For a typed word
    /// with a name put into it: which of them are the name. Empty when that is all of them or none.
    mask: Vec<bool>,
    /// It is, or has in it, a name that was found or read (by find, by xargs), not typed. It stands for
    /// itself to the letter: no wildcard, no `~`, and never split into more than one word.
    pub given: bool,
}

impl Arg {
    /// A word as if it had been typed without quotes.
    pub fn typed(text: &str) -> Arg {
        Arg { text: text.to_string(), ..Default::default() }
    }

    /// A name from a file, a folder or a pipe.
    pub fn given(text: String) -> Arg {
        Arg { text, quoted: true, mask: Vec::new(), given: true }
    }

    /// This word with `what` in it replaced by a name.
    pub fn filled(&self, what: &str, name: &str) -> Arg {
        if what.is_empty() || !self.text.contains(what) {
            return self.clone();
        }
        let mut mask = Vec::new();
        for (i, typed) in self.text.split(what).enumerate() {
            if i > 0 {
                mask.resize(mask.len() + name.chars().count(), true);
            }
            mask.resize(mask.len() + typed.chars().count(), false);
        }
        if mask.iter().all(|&m| m) {
            mask.clear();
        }
        Arg { text: self.text.replace(what, name), quoted: true, mask, given: true }
    }

    /// The part of it that is a name and not something typed.
    fn name_part(&self) -> String {
        if self.given {
            self.marked().into_iter().filter(|c| c.1).map(|c| c.0).collect()
        } else {
            String::new()
        }
    }

    /// The characters, each with whether it was in quotes (or is part of a name).
    fn marked(&self) -> Vec<(char, bool)> {
        self.text.chars().enumerate().map(|(i, c)| (c, self.mask.get(i).copied().unwrap_or(self.quoted))).collect()
    }
}

/// Words that are split already, as the text after a command name. A command line cannot hold a NUL, so one
/// in front says that this is such a list and not something typed; `split` gives back the very same words.
/// Every command here reads its words through `split`, so they reach all of them untouched.
pub fn join_words(words: &[Arg]) -> String {
    let mut tail = String::new();
    for a in words {
        tail.push('\0');
        tail.push(match (a.given, a.quoted, a.mask.is_empty()) {
            (true, _, true) => 'g',
            (true, _, false) => 'm',
            (_, true, false) => 'p',
            (_, true, true) => 'q',
            _ => 'u',
        });
        if !a.mask.is_empty() {
            for (c, quoted) in a.marked() {
                tail.push(if quoted { '1' } else { '0' });
                tail.push(c);
            }
        } else {
            tail.push_str(&a.text);
        }
    }
    tail
}

/// Whether the text after a command name is a list of words already split (see `join_words`).
pub fn is_list(tail: &str) -> bool {
    tail.starts_with('\0')
}

fn listed_words(tail: &str) -> Vec<Arg> {
    tail.split('\0')
        .skip(1)
        .map(|item| {
            let (kind, text) = item.split_at(item.len().min(1));
            match kind {
                "g" => Arg::given(text.to_string()),
                "q" => Arg { text: text.to_string(), quoted: true, ..Default::default() },
                "p" | "m" => {
                    let c: Vec<char> = text.chars().collect();
                    Arg {
                        text: c.iter().skip(1).step_by(2).collect(),
                        quoted: true,
                        mask: c.iter().step_by(2).map(|&m| m == '1').collect(),
                        given: kind == "m",
                    }
                }
                _ => Arg::typed(text),
            }
        })
        .collect()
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
/// 'single' quotes group and are removed, and `\"` inside double quotes is a quote. Two backslashes before
/// a quote are not that, and neither is one before the last quote there is: `"my dir\"` is a folder.
pub fn split(tail: &str) -> Vec<Arg> {
    if is_list(tail) {
        return listed_words(tail);
    }
    let c: Vec<char> = tail.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    // for each character of the word so far, whether it was in quotes
    let mut mask: Vec<bool> = Vec::new();
    let (mut quoted, mut started) = (false, false);
    let mut finish = |cur: &mut String, mask: &mut Vec<bool>, quoted: bool| {
        if mask.iter().all(|&q| q == quoted) {
            mask.clear();
        }
        out.push(Arg { text: std::mem::take(cur), quoted, mask: std::mem::take(mask), given: false });
    };
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            ' ' | '\t' => {
                if started {
                    finish(&mut cur, &mut mask, quoted);
                    started = false;
                    quoted = false;
                }
            }
            '"' | '\'' => {
                let apostrophe = ch == '\'' && !opens_quote(&c[..i], &c[i + 1..]);
                started = true;
                if apostrophe {
                    cur.push(ch);
                    mask.push(false);
                } else {
                    quoted = true;
                    i += 1;
                    while i < c.len() && c[i] != ch {
                        let run = if ch == '"' { c[i..].iter().take_while(|b| **b == '\\').count() } else { 0 };
                        let after = i + run;
                        if run % 2 == 1 && c.get(after) == Some(&'"') && c[after + 1..].contains(&'"') {
                            // the last of them goes, and the quote stays
                            cur.extend(std::iter::repeat_n('\\', run - 1).chain(['"']));
                            mask.resize(mask.len() + run, true);
                            i = after + 1;
                        } else {
                            let n = run.max(1);
                            cur.extend(&c[i..i + n]);
                            mask.resize(mask.len() + n, true);
                            i += n;
                        }
                    }
                }
            }
            _ => {
                cur.push(ch);
                mask.push(false);
                started = true;
            }
        }
        i += 1;
    }
    if started {
        finish(&mut cur, &mut mask, quoted);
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
        // more than a number holds is as many as there can be, and not as if nothing had been said
        (!d.is_empty()).then(|| d.parse().unwrap_or(usize::MAX))
    }
    /// Which of these options was given last, for those that undo each other (`-i` and `-f`).
    pub fn last(&self, names: &[&str]) -> Option<(&str, Option<&str>)> {
        self.flags.iter().rev().find(|(n, _)| names.contains(&n.as_str())).map(|(n, v)| (n.as_str(), v.as_deref()))
    }
    pub fn texts(&self) -> Vec<String> {
        self.args.iter().map(|a| a.text.clone()).collect()
    }
    /// The options in the order they were given, where the order says something (`od -c -x`).
    pub fn given(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.flags.iter().map(|(n, v)| (n.as_str(), v.as_deref()))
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
///
/// `known` lists the other options, blanks between them; `#` stands for the digits. With it an option that
/// is in neither list is an error, and a long one can be cut short as far as it stays unique.
pub fn getopt(args: Vec<Arg>, valued: &[&str], numbers: Numbers, known: Option<&str>) -> Result<Opts, String> {
    let is_valued = |name: &str| valued.iter().any(|v| v.strip_suffix('?').unwrap_or(v) == name);
    let is_known = |name: &str| {
        known.is_none_or(|k| k.split(' ').any(|f| f == name || (f == "#" && name.len() == 1 && name.as_bytes()[0].is_ascii_digit())))
    };
    let full_name = |name: &str| -> Result<String, String> {
        if known.is_none() || name.len() > 1 && (is_valued(name) || is_known(name)) {
            return Ok(name.to_string());
        }
        let all = valued.iter().map(|v| v.strip_suffix('?').unwrap_or(v)).chain(known.unwrap_or("").split(' '));
        let mut fits: Vec<&str> = all.filter(|f| f.len() > 1 && !name.is_empty() && f.starts_with(name)).collect();
        fits.sort_unstable();
        fits.dedup();
        match fits.as_slice() {
            [one] => Ok(one.to_string()),
            [] => Err(format!("unrecognized option '--{name}'")),
            _ => Err(format!(
                "option '--{name}' is ambiguous; possibilities: {}",
                fits.iter().map(|f| format!("'--{f}'")).collect::<Vec<_>>().join(" ")
            )),
        }
    };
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
            let name = full_name(&name)?;
            if value.is_some() && known.is_some() && !is_valued(&name) {
                return Err(format!("option '--{name}' doesn't allow an argument"));
            }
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
            if !is_known(&name) {
                return Err(format!("invalid option -- '{name}'"));
            }
            o.flags.push((name, None));
            k += 1;
        }
    }
    Ok(o)
}

/// The options of a command, or its complaint already printed.
pub fn opts(cmd: &str, tail: &str, valued: &[&str], numbers: Numbers, known: Option<&str>) -> Result<Opts, i32> {
    getopt(split(tail), valued, numbers, known).map_err(|e| misused(cmd, &e))
}

/// Complain about the options and give the exit code for it: the one the GNU command uses.
fn misused(cmd: &str, what: &str) -> i32 {
    io::errln(&format!("{cmd}: {what}\r\nTry '{cmd} --help' for more information."));
    match cmd {
        "grep" | "egrep" | "fgrep" | "diff" | "cmp" | "ls" | "la" | "ll" | "sort" | "pgrep" | "pkill" | "printenv" => 2,
        "env" => 125,
        _ => 1,
    }
}

/// For commands that run another command (`xargs -n 2 grep -n x`): the options stop at the first word
/// that is not one, and the rest is that command, left alone.
pub fn leading(cmd: &str, tail: &str, valued: &[&str], known: Option<&str>) -> Result<(Opts, Vec<Arg>), i32> {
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
    getopt(args, valued, Numbers::Flags, known).map(|o| (o, rest)).map_err(|e| misused(cmd, &e))
}

/// A count as head, tail and the like take it: 512, 2b (blocks of 512), 4K or 4KiB (1024), 4kB (1000), and
/// on through M, G, T, P and E. More than fits is as much as there is.
pub fn count(s: &str) -> Option<u64> {
    let t = s.trim();
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let (number, unit) = t.split_at(digits);
    if digits == 0 {
        return None;
    }
    let number = number.bytes().fold(0u64, |n, b| n.saturating_mul(10).saturating_add(u64::from(b - b'0')));
    let mult = if unit.is_empty() {
        1
    } else if unit == "b" {
        512
    } else {
        let power = "KMGTPE".find(unit.chars().next()?.to_ascii_uppercase())? as u32 + 1;
        match &unit[1..] {
            "" | "iB" => 1024u64.pow(power),
            "B" => 1000u64.pow(power),
            _ => return None,
        }
    };
    Some(number.saturating_mul(mult))
}

/// The same for what is in memory: no more than an index can be.
pub fn count_usize(s: &str) -> Option<usize> {
    count(s).map(|n| usize::try_from(n).unwrap_or(usize::MAX))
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

/// Wildcard characters that were in quotes, while a word is worked on: they stand for themselves. These code
/// points are set aside by Unicode for use inside a program and are not in any name.
const PLAIN: [(char, char); 4] = [('*', '\u{FDD0}'), ('?', '\u{FDD1}'), ('[', '\u{FDD2}'), (']', '\u{FDD3}')];

fn unmark(s: &str) -> String {
    s.chars().map(|c| PLAIN.iter().find(|p| p.1 == c).map_or(c, |p| p.0)).collect()
}

/// Whether part of a path has something in it that can stand for several names: `*`, `?` or `[a-z]`.
fn is_pattern(part: &str) -> bool {
    part.contains(['*', '?']) || part.find('[').is_some_and(|i| part[i + 1..].chars().skip(1).any(|c| c == ']'))
}

/// The files a wildcard stands for, in name order. `*`, `?` and `[a-z]` may be in any part of the path; a
/// leading dot has to be asked for, as on Unix. Nothing found: the word stays as it was typed. Brackets are
/// ordinary characters in many names here, so a file that is called exactly what was typed is the one meant.
pub fn glob(pattern: &str) -> Vec<String> {
    let p = pattern.replace('/', "\\");
    let as_typed = || vec![unmark(&p)];
    if !is_pattern(&p) || (!p.contains(['*', '?']) && exists(&unmark(&p))) {
        return as_typed();
    }
    // C:*.txt is in the folder that drive is at, not in its root
    let (drive, rest) = match p.as_bytes() {
        [l, b':', next, ..] if l.is_ascii_alphabetic() && *next != b'\\' => p.split_at(2),
        _ => ("", p.as_str()),
    };
    let parts: Vec<&str> = rest.split('\\').collect();
    let mut found: Vec<String> = vec![drive.to_string()];
    let mut searched = false;
    for (k, part) in parts.iter().enumerate() {
        let last = k + 1 == parts.len();
        let mut next = Vec::new();
        if !is_pattern(part) {
            for f in &found {
                let path = format!("{f}{}{}", unmark(part), if last { "" } else { "\\" });
                // sub*\x.txt is only those of the folders that have an x.txt
                if !searched || exists(&path) {
                    next.push(path);
                }
            }
        } else {
            searched = true;
            // a quoted * or ? matches nothing, as no name has one; a quoted bracket is a class of its own
            let pat: Vec<char> = part.chars().flat_map(|c| if c == PLAIN[2].1 { vec!['[', '[', ']'] } else { vec![c] }).collect();
            let pat: Vec<char> = pat.into_iter().map(|c| if c == PLAIN[3].1 { ']' } else { c }).collect();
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
        as_typed()
    } else {
        found
    }
}

/// `a{b,c}d` is the two words abd and acd; braces inside braces count too. Only braces outside quotes with a
/// comma between them are meant: `{1234-5678}` and `{}` are left alone.
fn braces(word: &[(char, bool)]) -> Vec<Vec<(char, bool)>> {
    for open in (0..word.len()).filter(|&i| word[i] == ('{', false)) {
        let (mut depth, mut commas, mut close) = (0, Vec::new(), None);
        for (k, &(c, quoted)) in word.iter().enumerate().skip(open + 1) {
            match c {
                _ if quoted => {}
                '{' => depth += 1,
                '}' if depth == 0 => {
                    close = Some(k);
                    break;
                }
                '}' => depth -= 1,
                ',' if depth == 0 => commas.push(k),
                _ => {}
            }
        }
        let Some(close) = close.filter(|_| !commas.is_empty()) else { continue };
        let mut out = Vec::new();
        let mut from = open + 1;
        let ends = braces(&word[close + 1..]);
        for to in commas.into_iter().chain([close]) {
            for middle in braces(&word[from..to]) {
                out.extend(ends.iter().map(|end| [&word[..open], &middle, end].concat()));
            }
            from = to + 1;
        }
        return out;
    }
    vec![word.to_vec()]
}

/// A word that names a file, or several when it has wildcards or braces outside its quotes.
fn expand(a: &Arg) -> Vec<String> {
    if a.text == "-" {
        return vec![a.text.clone()];
    }
    if a.given {
        // ~ is the home folder only where somebody typed it: here it is a file of that name
        return vec![to_the_letter(if a.text.starts_with('~') { a.text.replace('/', "\\") } else { to_windows(&a.text) })];
    }
    if (a.quoted && a.mask.is_empty()) || !a.text.contains(['*', '?', '[', '{']) {
        return vec![to_the_letter(to_windows(&a.text))];
    }
    let marked = a.marked();
    let words = if a.text.contains('{') && !exists(&to_windows(&a.text)) { braces(&marked) } else { vec![marked] };
    words
        .iter()
        .flat_map(|word| {
            let hide = |&(c, quoted): &(char, bool)| PLAIN.iter().find(|p| quoted && p.0 == c).map_or(c, |p| p.1);
            glob(&to_windows(&word.iter().map(hide).collect::<String>()))
        })
        .map(to_the_letter)
        .collect()
}

/// The path to use for a name, so that it is that file which is meant and no other: `exact` when there is a
/// file that an ordinary path would miss.
fn to_the_letter(path: String) -> String {
    match exact(&path) {
        Cow::Owned(p) if exists(&p) => p,
        _ => path,
    }
}

/// Operands as file names: Linux-style paths become Windows ones, and wildcards and braces outside quotes
/// are expanded.
pub fn operands(args: &[Arg]) -> Vec<String> {
    args.iter().flat_map(expand).collect()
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
        39 | 112 => "No space left on device".to_string(),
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
    // A name surrogate (junction, symbolic link, WSL link...) stands for something elsewhere. One whose kind
    // cannot be read is taken for a link too: walking into it could delete what it points at. Cloud
    // placeholders, such as the folders of OneDrive, are not surrogates and are walked like any folder.
    attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && crate::win::reparse_tag(path).is_none_or(|tag| tag & 0x2000_0000 != 0)
}

/// Lines with their endings kept apart: `(text, "\r\n" | "\n" | "")`.
pub struct Lines<'a> {
    data: &'a [u8],
    ends: u8,
}

impl<'a> Lines<'a> {
    pub fn new(data: &'a [u8]) -> Lines<'a> {
        Lines { data, ends: b'\n' }
    }

    /// With `-z` it is a NUL that ends a line.
    pub fn zero(data: &'a [u8], zero: bool) -> Lines<'a> {
        Lines { data, ends: if zero { 0 } else { b'\n' } }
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
        let (line, rest) = match self.data.iter().position(|&b| b == self.ends) {
            Some(i) => self.data.split_at(i + 1),
            None => (self.data, &self.data[self.data.len()..]),
        };
        self.data = rest;
        Some(if self.ends == b'\n' { cut_eol(line) } else { line.split_at(line.len() - usize::from(line.ends_with(&[self.ends]))) })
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

/// Text for a pipe or a file in a code page that may not hold all of it. What it does not hold is a `?`:
/// the near miss Windows would choose (A for an A with a bar over it) is the name of another file.
fn strict(s: &str, cp: u32) -> Vec<u8> {
    const WC_NO_BEST_FIT_CHARS: u32 = 0x400;
    let wide: Vec<u16> = s.encode_utf16().collect();
    let call = |out: &mut [u8]| unsafe {
        let n = out.len() as i32;
        let to = if out.is_empty() { null_mut() } else { out.as_mut_ptr() };
        WideCharToMultiByte(cp, WC_NO_BEST_FIT_CHARS, wide.as_ptr(), wide.len() as i32, to, n, null(), null_mut())
    };
    let mut out = vec![0u8; call(&mut []).max(0) as usize];
    // some code pages take no such request
    if out.is_empty() || call(&mut out) == 0 {
        return io::encode(s, cp);
    }
    out
}

/// UTF-16 with a byte-order mark (as Windows PowerShell writes files) as UTF-8; a UTF-8 mark is dropped.
pub fn as_text(raw: Vec<u8>) -> Vec<u8> {
    if raw.starts_with(&[0xFF, 0xFE]) && raw.len().is_multiple_of(2) {
        let wide: Vec<u16> = raw[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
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
    /// what ends a line: a line feed, or a NUL for `-z`
    ends: u8,
    name: String,
    /// why reading stopped, when it was not the end of the file
    error: u32,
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
        let mut s = Source {
            h,
            owned,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            live,
            binary: false,
            eol: b"\r\n",
            ends: b'\n',
            name: name.to_string(),
            error: 0,
        };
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
        if ok == 0 {
            // a writer that has finished closes its pipe: that is the end, not a failure
            let code = last_error();
            if !matches!(code, ERROR_HANDLE_EOF | ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED) {
                self.error = code;
            }
        }
        self.buf.truncate(old + n as usize);
        if ok == 0 || n == 0 {
            self.eof = true;
        }
        !self.eof
    }

    /// `-z`: lines end with a NUL, and a line feed is a character like any other.
    pub fn zero(mut self, zero: bool) -> Source {
        if zero {
            (self.ends, self.eol) = (0, b"\0");
        }
        self
    }

    /// What went wrong while reading, if the input stopped before its end (a locked region, a bad disk, a
    /// lost share). Look at this once there are no more lines: what was read is then only a part.
    pub fn error(&self) -> Option<String> {
        (self.error != 0).then(|| format!("{}: {}", self.name, os_error(self.error)))
    }

    /// The file being read is the one standard output goes to: `cat a >>a` would never end.
    pub fn is_output(&self) -> bool {
        if self.live {
            return false;
        }
        match (file_id(self.h), file_id(io::stdout())) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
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
            if let Some(i) = self.buf[scanned..].iter().position(|&b| b == self.ends) {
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
        let eol: &'static [u8] = if self.ends == 0 {
            if line.ends_with(b"\0") {
                b"\0"
            } else {
                b""
            }
        } else if line.ends_with(b"\r\n") {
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

    /// Everything that is left, or why not all of it could be read.
    pub fn rest(mut self) -> Result<Vec<u8>, String> {
        while self.fill() {}
        if let Some(e) = self.error() {
            return Err(e);
        }
        self.buf.drain(..self.pos);
        Ok(std::mem::take(&mut self.buf))
    }

    /// Nothing more is waiting from a pipe or the keyboard: the moment to show what there is.
    pub fn idle(&self) -> bool {
        self.live && !self.buf[self.pos..].contains(&self.ends)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CloseHandle(self.h) };
        }
    }
}

/// Say so when an input could not be read to its end, once there are no more lines.
pub fn ended(out: &mut Out, cmd: &str, src: &Source, r: &mut i32) {
    if let Some(e) = src.error() {
        *r = out.fail(cmd, &e);
    }
}

/// The names in a file that puts a NUL after each (`--files0-from`, and `-` for standard input).
pub fn names_from(list: &str) -> Result<Vec<String>, String> {
    let data = slurp(&to_windows(list))?;
    Ok(Lines::zero(&data, true).map(|(n, _)| decode(n).into_owned()).filter(|n| !n.is_empty()).collect())
}

/// Everything in a file, or everything on standard input for `-`.
pub fn slurp(name: &str) -> Result<Vec<u8>, String> {
    Source::open(name, false).and_then(Source::rest)
}

/// The same as text: UTF-16 becomes UTF-8 and a byte-order mark goes.
pub fn text_of(name: &str) -> Result<Vec<u8>, String> {
    Source::open(name, true).and_then(Source::rest)
}

/// What tells one file on disk from another: its volume and its number there.
pub fn file_id(h: HANDLE) -> Option<(u32, u64)> {
    let mut b = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileType(h) } != FILE_TYPE_DISK || unsafe { GetFileInformationByHandle(h, &mut b) } == 0 {
        return None;
    }
    Some((b.dwVolumeSerialNumber, (b.nFileIndexHigh as u64) << 32 | b.nFileIndexLow as u64))
}

/// Give a file new contents in one step (`sed -i`, `sort -o`): they are written beside it and then take its
/// place, so that a full disk or a crash leaves the old file whole. A symbolic link stays one; the file it
/// points to changes. Permissions, attributes and streams are kept. Where the folder takes no new file, or
/// a program holds the old one open, it is written in place.
pub fn replace_file(name: &str, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let oops = |e: &std::io::Error| format!("{name}: {}", os_error(e.raw_os_error().unwrap_or(0) as u32));
    let Ok(target) = std::fs::canonicalize(name) else { return write_file(name, data) };
    if std::fs::metadata(&target).is_ok_and(|m| m.permissions().readonly()) {
        return Err(format!("{name}: {}", os_error(ERROR_ACCESS_DENIED)));
    }
    let Some(folder) = target.parent() else { return write_file(name, data) };
    let temp = folder.join(format!(".cmdrs-{}-{}.tmp", unsafe { GetCurrentProcessId() }, unsafe { GetTickCount64() }));
    let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp) else { return write_file(name, data) };
    if let Err(e) = f.write_all(data).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&temp);
        return Err(oops(&e));
    }
    drop(f);
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &std::path::Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    // 2: carry on when an access list or a stream cannot be merged
    if unsafe { ReplaceFileW(wide(&target).as_ptr(), wide(&temp).as_ptr(), null(), 2, null_mut(), null_mut()) } != 0 {
        return Ok(());
    }
    let written = write_file(name, data);
    let _ = std::fs::remove_file(&temp);
    written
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

/// Why output could not be written, when it was not that the reader had gone: a full disk, say. The
/// command then fails, whatever it makes of its own work (see `dispatch`).
static WRITE_ERROR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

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
            let e = strict(s, self.cp);
            self.bytes(&e);
        }
    }
    pub fn line(&mut self, s: &str) {
        self.text(s);
        self.bytes(b"\r\n");
    }
    /// The same character as many times as asked, which may be more than memory holds.
    pub fn fill(&mut self, b: u8, mut n: usize) {
        let block = [b; 4096];
        while n > 0 && !self.stop() {
            let k = n.min(block.len());
            self.bytes(&block[..k]);
            n -= k;
        }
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
            if self.broken {
                let code = last_error();
                if !matches!(code, ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED) {
                    WRITE_ERROR.store(code, std::sync::atomic::Ordering::Relaxed);
                }
            }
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

/// Ask something that is answered with y or n, on standard error so that it is not taken for output. No
/// answer (the end of the input) is a no.
pub fn confirm(question: &str) -> bool {
    io::err(question);
    let answer = io::read_line();
    if answer.is_none() {
        io::errln("");
    }
    answer.is_some_and(|a| a.trim_start().starts_with(['y', 'Y']))
}

/// The same, asked at the keyboard whatever standard input is: for xargs, whose input is its work. Where
/// there is no keyboard the answer is no.
pub fn confirm_at_keyboard(question: &str) -> bool {
    let keys = unsafe {
        CreateFileW(w("CONIN$").as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, 0)
    };
    io::err(question);
    let mut buf = [0u16; 512];
    let mut n = 0u32;
    let read =
        keys != INVALID_HANDLE_VALUE && unsafe { ReadConsoleW(keys, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) } != 0 && n > 0;
    if keys != INVALID_HANDLE_VALUE {
        unsafe { CloseHandle(keys) };
    }
    if !read {
        io::errln("");
        return false;
    }
    String::from_utf16_lossy(&buf[..n as usize]).trim_start().starts_with(['y', 'Y'])
}

/// A name that Windows does not take as it stands in an ordinary path: it drops dots and blanks at the end
/// (`foo.` would be `foo`, another file), and `nul` is a device, not a file somebody made of that name.
fn is_odd(name: &str) -> bool {
    if name == "." || name == ".." {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let device = match stem.len() {
        3 => ["con", "prn", "aux", "nul"].iter().any(|d| stem.eq_ignore_ascii_case(d)),
        4 if stem.is_char_boundary(3) => {
            stem.ends_with(|c: char| c.is_ascii_digit()) && ["com", "lpt"].iter().any(|d| stem[..3].eq_ignore_ascii_case(d))
        }
        _ => false,
    };
    device || name.ends_with(['.', ' '])
}

/// The path of something that a listing of the folder `dir` has in it, so that it is that file and no other.
pub fn child(dir: &str, name: &str) -> String {
    if !is_odd(name) || dir.starts_with("\\\\?\\") {
        return join(dir, name);
    }
    let dir = full_path(if dir.is_empty() { "." } else { dir });
    match dir.strip_prefix("\\\\") {
        Some(share) => join(&format!("\\\\?\\UNC\\{share}"), name),
        None => join(&format!("\\\\?\\{dir}"), name),
    }
}

/// A path that Windows takes to the letter, when a name in it needs that (see `is_odd`). Most paths need
/// nothing and come back as they are.
pub fn exact(path: &str) -> Cow<'_, str> {
    if path.starts_with("\\\\?\\") || !path.split(['\\', '/']).any(is_odd) {
        return Cow::Borrowed(path);
    }
    let p = path.replace('/', "\\");
    // the folder it starts in, written out, and then each part as it stands
    let (start, rest) = match p.as_bytes() {
        [b'\\', b'\\', ..] => {
            let end = p[2..].match_indices('\\').nth(1).map_or(p.len(), |(i, _)| i + 2);
            (p[..end].to_string(), &p[end..])
        }
        [_, b':', b'\\', ..] => (p[..2].to_string(), &p[2..]),
        [_, b':', ..] => (full_path(&p[..2]), &p[2..]),
        [b'\\', ..] => (full_path("\\"), &p[1..]),
        _ => (cwd(), p.as_str()),
    };
    // the current folder can be such a path itself
    let start = match start.strip_prefix("\\\\?\\") {
        Some(s) => s.strip_prefix("UNC").map_or(s.to_string(), |share| format!("\\{share}")),
        None => start,
    };
    let mut parts: Vec<&str> = start.trim_start_matches('\\').split('\\').filter(|s| !s.is_empty()).collect();
    let fixed = if start.starts_with("\\\\") { 2 } else { 1 };
    for part in rest.split('\\').filter(|s| !s.is_empty() && *s != ".") {
        if part != ".." {
            parts.push(part);
        } else if parts.len() > fixed {
            parts.pop();
        }
    }
    Cow::Owned(format!("\\\\?\\{}{}", if fixed == 2 { "UNC\\" } else { "" }, parts.join("\\")))
}

/// A word as cmd needs it written to stay one word. (No more than that: `title n=1` shows any quotes.)
pub fn quote(a: &str) -> String {
    if a.is_empty() || a.contains([' ', '\t', '&', '|', '<', '>', '^']) {
        format!("\"{a}\"")
    } else {
        a.to_string()
    }
}

/// Made only of characters that mean nothing to any program's or shell's reading of a command line.
fn is_plain(s: &str) -> bool {
    s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '\\' | '/' | '+'))
}

/// A word for a program, quoted the way the C runtime takes quotes off again.
fn for_program(a: &Arg) -> String {
    let t = a.text.as_str();
    if !t.is_empty() && (is_plain(t) || !a.quoted && !t.contains([' ', '\t', '"'])) {
        return t.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in t.chars() {
        match c {
            '\\' => slashes += 1,
            // backslashes count only in front of a quotation mark, and then each needs another
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out.push('"');
    out
}

const NO_QUOTES: &str = "a quotation mark or a line end cannot be passed to it safely";
const READ_AGAIN: &str = "it would read part of the name as a command";

/// A word for a batch file, which has no way to write a quotation mark inside quotes.
fn for_batch(a: &Arg) -> Result<String, &'static str> {
    let t = a.text.as_str();
    if a.name_part().contains(['"', '\r', '\n']) {
        return Err(NO_QUOTES);
    }
    Ok(if (a.given && !is_plain(t)) || (!a.given && a.quoted) || t.is_empty() { format!("\"{t}\"") } else { t.to_string() })
}

/// Programs that read what they are given as a command line of their own, where a name can turn into a
/// command: whether this word, among these, may be passed to one.
fn may_read(file: &str, words: &[Arg], k: usize) -> Result<(), &'static str> {
    let name = words[k].name_part();
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let ok = match stem {
        // PowerShell joins its words and reads the result, unless a script is named
        "powershell" | "pwsh" => {
            is_plain(&name)
                || words[..k].iter().any(|w| {
                    let w = w.text.to_ascii_lowercase();
                    w.len() > 1 && (w.starts_with('-') || w.starts_with('/')) && "file".starts_with(&w[1..])
                })
        }
        // sh -c "... {}" is the one word that is read; wsl reads them all
        "sh" | "bash" | "dash" | "zsh" | "ksh" if words[k].mask.is_empty() => true,
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "wsl" => !name.contains(['$', '`', '"', '\'', ';', '&', '|', '<', '>', '\r', '\n']),
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(READ_AGAIN)
    }
}

/// A word for cmd.exe or for this shell started anew: what follows /c is read as a command line, % and all.
fn for_shell(words: &[Arg], k: usize) -> Result<String, &'static str> {
    let name = words[k].name_part();
    // the command itself: where that is in quotes, /c takes quotes off, and not always the same ones
    let command = words.iter().position(|w| w.given || !w.text.starts_with('/')).unwrap_or(0);
    let bare = |w: &Arg| !w.given && !w.quoted && !w.text.contains(' ');
    if name.contains(['"', '%', '!', '^', '&', '|', '<', '>', '\r', '\n']) || (!bare(&words[command]) && !is_plain(&name)) {
        return Err(READ_AGAIN);
    }
    for_batch(&words[k])
}

/// A word for one of cmd's own commands. They take a command line, not words, and each reads it its own
/// way: what would be read as something else than the name it is, is refused.
fn for_builtin(name: &str, a: &Arg, first: bool) -> Result<String, &'static str> {
    let t = a.text.as_str();
    let files = matches!(
        name,
        "del"
            | "erase"
            | "copy"
            | "move"
            | "ren"
            | "rename"
            | "dir"
            | "type"
            | "rd"
            | "rmdir"
            | "md"
            | "mkdir"
            | "cd"
            | "chdir"
            | "pushd"
            | "mklink"
    );
    if !a.given {
        let split_there = files && a.quoted && t.contains([',', ';', '=']);
        return Ok(if split_there { format!("\"{t}\"") } else { quote(t) });
    }
    let part = a.name_part();
    if part.contains(['"', '\r', '\n']) {
        return Err(NO_QUOTES);
    }
    if files {
        if part.starts_with("\\\\?\\") {
            return Err("it would take it for the file without the dot or blank at the end");
        }
        if part.contains(['*', '?']) {
            return Err("a wildcard would stand for other files");
        }
        return Ok(format!("\"{}{t}\"", if t.starts_with('~') { ".\\" } else { "" }));
    }
    if matches!(name, "call" | "start") {
        if part.contains(['%', '!', '^', '&', '|', '<', '>', '(', ')']) {
            return Err(READ_AGAIN);
        }
        // the first thing in quotes is the title START gives the window
        let title = if name == "start" && first { "\"\" " } else { "" };
        return Ok(format!("{title}\"{t}\""));
    }
    Ok(quote(t))
}

/// What a command name stands for, when it is run with words and not with a line.
enum Kind {
    /// one of the commands here
    Ours(&'static Cmd),
    /// one of cmd's, by the name it has in the table
    Builtin(&'static str),
    /// a program, a batch file or a document: its full path
    File(String),
    Missing,
}

/// In the order in which the shell itself looks a name up.
fn kind_of_command(sh: &mut Shell, name: &str, list: &str) -> Kind {
    if sh.bridge {
        if let Some(c) = wanted(name, list) {
            return Kind::Ours(c);
        }
    }
    if let Some((c, _)) = crate::builtin::find(name).filter(|(c, _)| sh.ext || !matches!(c.name, "color" | "assoc" | "ftype")) {
        return Kind::Builtin(c.name);
    }
    let path = match crate::bridge::command_path(sh, name).filter(|_| sh.bridge) {
        Some((p, _)) => Some(p),
        None => sh.find_program(name),
    };
    if let Some(p) = path {
        return Kind::File(p);
    }
    match COMMANDS.iter().find(|c| c.name.eq_ignore_ascii_case(name)) {
        Some(c) if sh.bridge_mode >= 1 && c.name != "session" => Kind::Ours(c),
        _ => Kind::Missing,
    }
}

/// How many characters of arguments a command takes at once: a batch file reads a command line of cmd's,
/// which holds 8191; ours are handed words, as many as there are, and stop where GNU's xargs does.
pub fn room_for(sh: &mut Shell, words: &[Arg]) -> usize {
    match words.first().map(|n| kind_of_command(sh, &n.text, &join_words(&words[1..]))) {
        Some(Kind::Ours(_)) | None => 128 * 1024,
        Some(_) => 7800,
    }
}

/// Run words as a command, for `watch` and `env`. One quoted word with blanks in it is a whole command
/// line, pipes and all: `watch "dir | find /c ""x"""`.
pub fn run_words(sh: &mut Shell, cmd: &str, words: &[Arg]) -> i32 {
    match words {
        [one] if one.quoted && !one.given && one.text.contains([' ', '|', '&']) => sh.run_line(&one.text, &mut || None),
        _ => run_exactly(sh, cmd, words).unwrap_or_else(|code| {
            sh.errorlevel = code;
            code
        }),
    }
}

/// Run a command with exactly these words, one argument each, whatever is in them: `find -exec`, `xargs`.
/// Nothing goes back to being a line of text that is read again, except where the command takes nothing
/// else; a name that would not survive that is refused. The command was not run at all when this is an
/// error: 127, there is no such command; 126, it cannot be run with this.
pub fn run_exactly(sh: &mut Shell, cmd: &str, words: &[Arg]) -> Result<i32, i32> {
    let Some((name, rest)) = words.split_first() else { return Ok(0) };
    let typed = name.text.as_str();
    let list = join_words(rest);
    let kind = kind_of_command(sh, typed, &list);
    if let Kind::Ours(c) = kind {
        return Ok(dispatch(sh, c, &list));
    }
    if let Kind::Builtin("echo") = kind {
        // the words and nothing else: no quotes around them, and "off" is a word like any other
        Out::new().line(&rest.iter().map(|a| a.text.as_str()).collect::<Vec<_>>().join(" "));
        return Ok(0);
    }
    // Cygwin's programs (Git's are such) take every name to the letter, and not the form that Windows needs
    let takes_all = matches!(&kind, Kind::File(p) if ["msys-2.0.dll", "cygwin1.dll"].iter().any(|d| {
        exists(&join(p.rsplit_once('\\').map_or("", |x| x.0), d))
    }));
    let rest: Vec<Arg> = rest
        .iter()
        .map(|a| match exact(&a.text) {
            Cow::Owned(p) if a.given && a.mask.is_empty() && !takes_all && exists(&p) => Arg::given(p),
            _ => a.clone(),
        })
        .collect();
    let refused = |a: &Arg, why: &str| {
        fail(cmd, &format!("'{}' is not given to {typed}: {why}", a.text));
        126
    };
    let mut tail = String::new();
    let path = match kind {
        Kind::File(path) => path,
        Kind::Builtin(builtin) => {
            for (i, a) in rest.iter().enumerate() {
                let first = rest[..i].iter().all(|b| b.text.starts_with('/'));
                tail.extend([" ", &for_builtin(builtin, a, first).map_err(|why| refused(a, why))?]);
            }
            return Ok(sh.run_command(typed, &tail));
        }
        _ => {
            // ipconfig/all: a switch written against the name
            if let Some((head, _)) = typed.split_once('/').filter(|(h, _)| !name.given && !h.is_empty() && sh.find_program(h).is_some()) {
                let mut apart = vec![Arg::typed(head), Arg::typed(&typed[head.len()..])];
                apart.extend(rest);
                return run_exactly(sh, cmd, &apart);
            }
            let (why, code) = if is_dir(&to_windows(typed)) { ("Is a directory", 126) } else { ("No such file or directory", 127) };
            fail(cmd, &format!("'{typed}': {why}"));
            return Err(code);
        }
    };
    let file = base_name(&path).to_ascii_lowercase();
    let batch = file.ends_with(".bat") || file.ends_with(".cmd");
    let shell = file == "cmd.exe" || path.eq_ignore_ascii_case(&sh.self_exe);
    for (k, a) in rest.iter().enumerate() {
        let word = if shell {
            for_shell(&rest, k)
        } else if batch {
            for_batch(a)
        } else {
            may_read(&file, &rest, k).map(|()| for_program(a))
        };
        tail.extend([" ", &word.map_err(|why| refused(a, why))?]);
    }
    // control comes back from a batch file, as it does with CALL
    let before = std::mem::replace(&mut sh.calling, batch);
    let r = sh.run_command(&if typed.contains(['/', '~']) { format!("\"{path}\"") } else { quote(typed) }, &tail);
    sh.calling = before;
    Ok(r)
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
    "[" => more::test_cmd, "[ expression ]\r\nThe same as test, with a ] as its last word.";
    "alias" => sys::alias, "alias [name=command]\r\nShows the aliases, or defines one (a DOSKEY macro, which lasts as long as this window).";
    "apt" => sys::apt, "apt install|remove|search|show|list|update|upgrade [package]\r\nPasses the request to winget and shows the command it ran.";
    "apt-get" => sys::apt, "apt-get install|remove|update|upgrade [package]\r\nPasses the request to winget and shows the command it ran.";
    "awk" => awkrun::awk, "awk [-F separator] [-v name=value] [-f file | 'program'] [file...]\r\nRuns an awk program over the records of the files: pattern { action } rules, fields $1..$NF, arrays, functions, printf, getline, sub and gsub, asort and asorti, and the usual gawk additions. There is no -i inplace: write to another file and move it over the first.";
    "base64" => text::base64, "base64 [-d] [-i] [-w columns] [file]\r\nEncodes to base64, or decodes with -d. What is no base64 is an error, unless -i says to skip it. -w 0 writes one line.";
    "basename" => files::basename, "basename path [suffix]\r\nbasename -a [-s suffix] [-z] path...\r\nThe last part of a path, without the suffix if it ends in it.";
    "battery" => maintenance::run, "battery\r\nShows power source and battery charge.";
    "cat" => text::cat, "cat [-n] [-b] [-s] [-A] [-E] [-T] [-v] [-e] [-t] [file...]\r\nWrites files (or standard input) to standard output. -n numbers the lines, -b those that are not empty, -s makes one empty line of several. -v shows what cannot be printed, -T the tabs, -E the line ends (^M$ for a Windows one); -A is all three. A file that is also the output is refused.";
    "chmod" => files::chmod, "chmod [-R] [-v] [-c] [-f] mode file...\r\nChanges what Windows has of the permission bits. The owner's w is the read-only attribute. A mode with nothing for group and others (600, 700, go-rwx) makes the file private: it is taken out of what its folder hands down and left to you alone, as an SSH key must be. A mode that gives them something (644, go+r) puts back what the folder hands down, if the file had been made private. x and the rest mean nothing here. -v says what was done to each file, -c only what changed, -f says nothing of what failed.";
    "clear" => sys::clear, "clear\r\nClears the screen.";
    "cmp" => extra::cmp, "cmp [-s] [-l] [-b] [-n bytes] [-i skip[:skip]] file1 [file2 [skip1 [skip2]]]\r\nCompares two files byte by byte and says where they first differ. Exit 1 when they differ, 2 when one cannot be read.";
    "column" => more::column, "column [-t] [-s separators] [-o text] [-x] [-c width] [file...]\r\nLays lines out in columns. With -t each line is a row of a table: its cells are what blanks separate (or each of the characters of -s), and the columns are lined up, two blanks between them (or the text of -o). Without it the lines fill columns down the screen, or along it with -x; -c says how wide that is. Empty lines are left out.";
    "comm" => extra::comm, "comm [-1] [-2] [-3] [-z] [--total] [--check-order | --nocheck-order] [--output-delimiter=text] file1 file2\r\nCompares two sorted files line by line: lines only in the first, only in the second, and in both.";
    "cp" => files::cp, "cp [-r] [-a] [-f] [-i] [-n] [-u] [-b] [-v] [-p] [-P] [-T] [-S suffix] [-t folder] source... destination\r\nCopies files, and folders with -r. -i asks before a file is replaced (no answer is no), -n never replaces one, -u only an older one, -b keeps the old one as name~. -T takes the destination for the file or folder itself, never for a folder to put it in. Two sources of the same name are not copied over one another.";
    "cut" => text::cut, "cut -f list [-d delimiter] [-s] | -c list | -b list [--complement] [--output-delimiter=text] [-z] [file...]\r\nSelects fields or characters from each line. A list is like 1,3-5,7-.";
    "df" => files::df, "df [-h] [-T] [-k | -m | -B size] [-l] [-t type] [-x type] [--total] [path...]\r\nShows how full each drive is, or the drives the paths are on.";
    "diff" => diff::diff, "diff [-u | -c] [-U lines] [-C lines] [-q] [-s] [-i] [-w] [-b] [-Z] [-B] [-a] [-p] [-r] [-N] [-x glob] [--label name] [--strip-trailing-cr] [--color[=when]] file1 file2\r\nShows the lines that differ between two files, or between the files of two folders with -r (-N: a file that only one side has is compared with an empty one). Files are compared byte for byte, so a byte order mark or another encoding is a difference.";
    "dirname" => files::dirname, "dirname [-z] path...\r\nA path without its last part.";
    "du" => files::du, "du [-s] [-h] [-a] [-c] [-S] [-b] [-k] [-m] [-B size] [-0] [--apparent-size] [-d depth] [-t size] [--exclude=pattern] [--files0-from=file] [path...]\r\nShows how much room the files in folders take on the disk (whole clusters; what is really there for compressed, sparse and cloud files). -b and --apparent-size give the sizes of the files instead. -S leaves the folders inside a folder out of its sum, -t leaves out what is smaller.";
    "egrep" => grep::grep, "egrep pattern [file...]\r\nThe same as grep -E.";
    "env" => sys::env, "env [-u name] [-0] [name=value...] [command]\r\nShows the environment, or runs a command with it changed. The exit code is 125 when env itself could not do what was asked, 126 when the command cannot be run and 127 when there is no such command. -i is refused: Windows programs do not start without the system's own variables.";
    "export" => sys::export, "export [-p] [name=value...]\r\nSets an environment variable, or lists them all.";
    "expr" => more::expr, "expr expression\r\nWorks out an expression and prints the answer, a word for each part: + - * / %, the comparisons < <= = != >= >, | and &, ( ), text : pattern (how much of the start of the text a basic regular expression takes, or what its \\( \\) took), match, substr text from length, index text characters, length text. What cmd would take for its own (< > | & ( )) goes in quotes. The exit code is 0 for an answer that is neither empty nor 0, 1 for one that is, 2 for an expression that cannot be read or worked out (a word where a number belongs, a division by zero) and 3 for a number that is too large.";
    "false" => sys::falsy, "false\r\nDoes nothing, unsuccessfully.";
    "fgrep" => grep::grep, "fgrep text [file...]\r\nThe same as grep -F.";
    "file" => files::file, "file [-b] file...\r\nSays what kind of data a file holds. - is standard input.";
    "fold" => more::fold, "fold [-w width | -width] [-b] [-s] [file...]\r\nBreaks lines that are wider than 80 columns, or than the width. -s breaks after the last blank that fits, -b counts bytes and not columns. A character is never cut apart.";
    "free" => sys::free, "free [-h] [-b] [-k] [-m] [-g] [-t]\r\nShows how much memory there is, how much is in use and how much is available; Swap is the page files.";
    "gedit" => sys::editor, "gedit [file]\r\nOpens the file in Notepad.";
    "grep" => grep::grep, "grep [-EFGPivnbclLwxoqsrRHhazZ] [-A n] [-B n] [-C n] [-m n] [-e pattern] [-f file] [--include=glob] [--exclude=glob] [--exclude-dir=glob] [--color=when] pattern [file...]\r\nPrints the lines that match a regular expression: basic ones, extended with -E, Perl's with -P, plain text with -F.";
    "halt" => sys::power, "halt [--yes]\r\nShuts the computer down, after asking.";
    "head" => text::head, "head [-n lines] [-c bytes] [-q] [-v] [-z] [file...]\r\nThe first lines of each file (10 unless told otherwise). -n -5 is all but the last 5.";
    "hexdump" => text::hexdump, "hexdump [-C] [-v] [-n length] [-s skip] [file]\r\nShows a file as hexadecimal bytes.";
    "history" => sys::history, "history\r\nShows the commands typed in this window.";
    "id" => sys::id, "id [-u | -g | -G] [-n] [-r]\r\nShows who you are and the groups you are in.";
    "ifconfig" => sys::ifconfig, "ifconfig\r\nPasses the request to ipconfig.";
    "kill" => sys::kill, "kill [-s signal | -signal] pid...\r\nEnds processes by number. Plain kill (TERM, and HUP, INT, QUIT) asks a program with a window to close, as its X would; a program with no window is ended. kill -9 (KILL) ends it at once. kill -0 only checks that the process exists. kill -l lists the signals; others (STOP, CONT, USR1) do not exist here and are refused.";
    "killall" => sys::killall, "killall [-signal | -s signal] [-i] [-v] [-q] [-r] name...\r\nCloses every process with that name: asked first if it has a window, ended at once with -9. -0 only checks that there are any, -i asks about each, -r takes a pattern for a name.";
    "la" => files::ls, "la [file...]\r\nThe same as ls -A.";
    "largest" => largest::run, "largest [--all | path ...] [-n COUNT] [-j THREADS] [--watch | --reuse] [--plain] [--min SIZE] [--allocated] [-b] [--progress | --quiet] [--mft | --raw]\r\nLists the 10 largest files under the current directory, by logical size.\r\nhelp, -h, -help, --help or /? shows this guide. all, -all or --all scans fixed local drives.\r\nLong options accept one or two dashes. Use largest -- all or largest -- help for literal paths.\r\n-n, --top COUNT sets the result count. -j, --threads COUNT sets workers. -q, --quiet hides progress.\r\nTry largest all -top 5 -min 1G or largest -all -reuse.\r\n--plain prints full paths without the table. Redirected output and -b always use tab-separated rows.\r\n--watch follows changes until Ctrl+C. Use directory roots.\r\n--reuse tracks changes between directory scans in this shell. largest --clear releases it.\r\nFor a fresh scan omit --reuse. Do not combine --reuse with --raw, --mft or --watch.\r\n--allocated ranks by storage allocated to the file instead of its logical length.\r\nUse -b or --bytes for bytes, --min 1G for at least 1 GiB (K/M/G), -n 1-10000, -j 1-32. Skips reparse points.\r\n--raw reads NTFS records directly on fixed drive roots with volume access. Falls back to a directory scan.\r\nWith -b --progress, --stream sends provisional rankings to stderr. CMDRS_LARGEST_NAME filters those scans by literal filename substring.\r\nProgress and timing go to stderr. --mft tries NTFS volume metadata for drive roots and falls back to walking.";
    "less" => pager::less, "less [-N] [-S] [-R] [-X] [file]\r\nShows text a screen at a time. Space and b page, arrows and j k scroll, g and G jump, / searches, n and N repeat, q quits.";
    "ll" => files::ls, "ll [file...]\r\nThe same as ls -alF.";
    "ln" => files::ln, "ln [-s] [-f] [-i] [-n] [-T] [-v] target... link\r\nln [-s] [-f] -t folder target...\r\nMakes a hard link, or a symbolic link with -s. With -f a link that is there is replaced, and only once the new one could be made.";
    "ls" => files::ls, "ls [-l] [-a] [-A] [-h] [-t] [-S] [-X] [-v] [-U] [-r] [-R] [-1] [-C] [-x] [-m] [-d] [-F] [-p] [-i] [-s] [-Q] [-L] [-n] [-g] [-o] [-G] [-c] [-u] [-B] [-I pattern] [--hide=pattern] [-w columns] [--sort=word] [--time=word] [--time-style=style] [--full-time] [--group-directories-first] [--color=when] [file...]\r\nLists files. -v sorts numbers in names by their value, -I leaves out what matches, -m separates with commas, -x fills rows before columns, -Q puts the names in quotes.";
    "man" => sys::man, "man command\r\nShows the help for a command.";
    "md5sum" => text::hashsum, "md5sum [-c [--quiet] [--status] [-w] [--strict] [--ignore-missing]] [--tag] [-z] [file...]\r\nPrints the MD5 checksum of each file, or checks a list of them with -c: a list with no line of that kind in it is an error.";
    "mktemp" => more::mktemp, "mktemp [-d] [-u] [-q] [-p folder | --tmpdir[=folder]] [-t] [--suffix=text] [template]\r\nMakes a file (a folder with -d) under a name nobody else has and prints the name: the X's that end the template, three at least, become letters that chance picks. Without a template, or with -p, -t or --tmpdir, it is made in the folder for temporary files (TMPDIR, or TEMP). It is never one that was there before. Who may read it is what its folder hands down, as for any new file. -u only prints a name that is free, which the next program may take first.";
    "motd" => sys::motd, "motd\r\nShows the welcome again: who and when, and how the machine is. Your own words go in the file .cmdrs_motd of your folder; a file .hushlogin there, or CMDRS_WELCOME=0, keeps the welcome away when a window opens.";
    "mv" => files::mv, "mv [-f] [-i] [-n] [-u] [-b] [-v] [-T] [-S suffix] [-t folder] source... destination\r\nMoves or renames files and folders. -i asks before a file is replaced (no answer is no), -n never replaces one, -u only an older one, -b keeps the old one as name~. A folder in use is left where it is, whole; a link is moved as a link.";
    "nano" => sys::editor, "nano [file]\r\nOpens the file in Notepad.";
    "nl" => text::nl, "nl [-b style] [-h style] [-f style] [-n ln|rn|rz] [-w width] [-s separator] [-v first] [-i step] [-l count] [-d cc] [-p] [file...]\r\nNumbers the lines (those that are not empty, unless -b a). A style is a (all), t (not the empty ones), n (none) or pRE (those that match).";
    "nproc" => sys::nproc, "nproc [--all] [--ignore=count]\r\nThe number of processors.";
    "od" => more::od, "od [-A d|o|x|n] [-t type...] [-j skip] [-N count] [-w[width]] [-v] [--endian=big|little] [-a] [-b] [-c] [-d] [-f] [-i] [-l] [-o] [-s] [-x] [file...]\r\nShows the bytes of files as numbers. A type is a (names of characters), c (characters), or d, u, o, x for numbers of 1, 2, 4 or 8 bytes (C, S, I, L) and f for those with a fraction of 4 or 8 (F, D); a z after it adds the text. Lines that are like the one before them are one * unless -v is given. -j and -N take 0x and the units of head.";
    "open" => sys::open, "open [file|folder|url]\r\nOpens something with the program registered for it.";
    "paste" => extra::paste, "paste [-d list] [-s] [-z] [file...]\r\nJoins the lines of files side by side, a tab between them.";
    "pgrep" => sys::pgrep, "pgrep [-l] [-a] [-c] [-x] [-f] [-n] [-o] [-d delimiter] [-P parent[,parent...]] pattern\r\nLists the processes whose name matches: -f looks at the whole command line, -x wants all of the name, -n and -o take only the newest or the oldest, -P only the children of a process.";
    "pkill" => sys::killall, "pkill [-signal | -s signal] [-e] [-c] [-x] [-f] [-n] [-o] [-P parent[,parent...]] pattern\r\nCloses the processes whose name matches: asked first if they have a window, ended at once with -9. -0 only checks that there are any. The other options are those of pgrep; -e says what was closed.";
    "poweroff" => sys::power, "poweroff [--yes]\r\nShuts the computer down, after asking.";
    "printenv" => sys::env, "printenv [-0] [name...]\r\nShows the environment, or the value of the names given.";
    "printf" => text::printf, "printf format [argument...]\r\nFormats text: %s %d %i %u %x %X %o %c %f %e %E %g %G %b %q %%, with flags, a width and a precision (a * takes it from the arguments), and the escapes \\n \\t \\r \\\\ \\NNN \\xHH \\uHHHH.";
    "ps" => sys::ps, "ps [-e | -A | aux | -ef] [-f] [-p pid]\r\nLists the processes of this console, or all of them.";
    "pwd" => files::pwd, "pwd\r\nThe current folder.";
    "readlink" => files::readlink, "readlink [-f | -e | -m] [-n] [-z] [-v] link...\r\nWhere a symbolic link or junction points. With -f, the full path of any name, of which all but the last part must be there; with -e all of it, with -m none.";
    "realpath" => files::realpath, "realpath [-e | -m] [-s] [-q] [-z] [--relative-to=folder] [--relative-base=folder] path...\r\nThe full path of each name, links followed (not with -s). All but the last part must be there; with -e all of it, with -m none.";
    "reboot" => sys::power, "reboot [--yes]\r\nRestarts the computer, after asking.";
    "restartneeded" => maintenance::run, "restartneeded\r\nChecks whether Windows Update requires a restart.";
    "rev" => text::rev, "rev [file...]\r\nReverses the characters of each line.";
    "rm" => files::rm, "rm [-r] [-f] [-i | -I | --interactive[=when]] [-v] [-d] file...\r\nDeletes files, and folders with -r. -i asks about each one, and before going into a folder; -I asks once for more than three or for a folder. Of -i and -f the last one counts, and no answer is no. A drive's root folder is refused.";
    "sed" => grep::sed, "sed [-n] [-E] [-s] [-z] [-i[suffix]] [-e script] [-f file] script [file...]\r\nEdits text line by line: s/re/new/flags d D p P q Q a i c y = l n N h H g G x r R w W F z b t T, with line numbers, $, /re/, first~step and ranges as addresses, ! to negate and { } to group. -i changes the files themselves, keeping their encoding and line endings, and only after the whole script was understood.";
    "seq" => text::seq, "seq [-s separator] [-w] [-f format] [first [step]] last\r\nPrints a run of numbers.";
    "session" => crate::recovery::command, "session [list] | save NAME | restore [NAME] | undo | delete NAME | off\r\nAt the enhanced prompt, restore the last closed window or a named save. List shows closed windows and saved names.\r\nRecovers local folders, cd -, pushd and recent history suggestions. Never reruns commands or restores programs.\r\nClaude and Codex launches can offer a resume command. Right fills it and Enter runs it.\r\nNames use 1-32 letters, digits, - or _. The auto- prefix is reserved. Off discards this window's automatic checkpoint.\r\nSet CMDRS_RECOVERY=0 before launch to disable recovery. This is separate from /session.";
    "sha1sum" => text::hashsum, "sha1sum [-c [--quiet] [--status] [-w] [--strict] [--ignore-missing]] [--tag] [-z] [file...]\r\nPrints the SHA-1 checksum of each file, or checks a list of them with -c.";
    "sha256sum" => text::hashsum, "sha256sum [-c [--quiet] [--status] [-w] [--strict] [--ignore-missing]] [--tag] [-z] [file...]\r\nPrints the SHA-256 checksum of each file, or checks a list of them with -c.";
    "sha512sum" => text::hashsum, "sha512sum [-c [--quiet] [--status] [-w] [--strict] [--ignore-missing]] [--tag] [-z] [file...]\r\nPrints the SHA-512 checksum of each file, or checks a list of them with -c.";
    "shuf" => more::shuf, "shuf [-n count] [-r] [-z] [-o file] [file]\r\nshuf -e [word...]\r\nshuf -i low-high\r\nPrints the lines of a file, the words, or the numbers of a range in an order that chance decides. -n prints only so many, -r may print one more than once (and goes on until stopped, without -n).";
    "sleep" => sys::sleep, "sleep number[s|m|h|d]...\r\nWaits. Fractions are fine.";
    "split" => more::split_file, "split [-l lines | -b bytes | -C bytes | -n pieces] [-a length] [-d | -x] [--numeric-suffixes=from] [--additional-suffix=text] [-e] [--verbose] [file [prefix]]\r\nWrites a file as pieces named xaa, xab and so on (the prefix in place of x): of 1000 lines each, or -l lines, -b bytes, or as many whole lines as fit in -C bytes. -n N makes N pieces of the same size (100000 at the most), -n l/N without cutting a line, -n r/N by dealing the lines out in turn. -e leaves out the pieces that would be empty. -d numbers the pieces, -x in hexadecimal. A piece that is there already is written over; the file itself never is.";
    "stat" => files::stat_cmd, "stat [-L] [-c format | --printf=format] file...\r\nShows a file's size, kind, owner and times. --printf carries out the escapes in its format and ends no line by itself.";
    "strings" => more::strings, "strings [-n length | -length] [-t o|d|x] [-o] [-f] [-e s|S|l|b] [-w] [-s separator] [file...]\r\nPrints the runs of printable characters in files, four at least. -t says where each one starts, -f in which file. -e l looks for text of two bytes to a character, as Windows programs hold it (b: the high byte first; S: bytes above 127 count too).";
    "sudo" => sys::sudo, "sudo command\r\nRuns a command as administrator, in a window of its own.";
    "sysinfo" => maintenance::run, "sysinfo\r\nShows Windows version, CPU, memory, graphics and system disk space.";
    "tac" => text::tac, "tac [-s separator] [-b] [file...]\r\nPrints the lines last to first.";
    "tail" => text::tail, "tail [-n lines] [-c bytes] [-f | -F] [--pid=pid] [-s seconds] [--retry] [-q] [-v] [-z] [file...]\r\nThe last lines of each file. -n +5 starts at line 5; -f keeps following, -F also when the file is replaced by a new one, --pid until that process ends.";
    "tee" => text::tee, "tee [-a] [-i] [-p] file...\r\nCopies standard input to standard output and to files. A file that cannot be written is reported, and the others go on.";
    "test" => more::test_cmd, "test expression\r\nAnswers with its exit code: 0 for yes, 1 for no, 2 for an expression that cannot be read. Of a file: -e (it is there), -f (a file), -d (a folder), -s (not empty), -L (a link), -r, -w, -x; file1 -nt file2 (newer), -ot (older), -ef (the same file). Of text: -n text (not empty), -z text (empty), a = b, a != b. Of numbers: -eq -ne -lt -le -gt -ge. -t 1: the output is a console. ! turns an answer around, -a is and, -o is or, ( ) in quotes group. A program or batch file called test is run in place of this.";
    "top" => sys::top, "top [-d seconds] [-n times] [-b] [-o %MEM]\r\nShows the busiest processes, looked at again every few seconds. q leaves, M sorts by memory, P by processor.";
    "touch" => files::touch, "touch [-c] [-a] [-m] [-r file] [-d date] [-t stamp] file...\r\nSets a file's time, creating the file if need be: to now, to another file's time (-r), to a date as date -d takes it (-d \"2 days ago\"), or to [[CC]YY]MMDDhhmm[.ss] (-t).";
    "tr" => text::tr, "tr [-d] [-s] [-c] [-t] set1 [set2]\r\nTranslates, squeezes or deletes characters: a-z, [:upper:], [=e=], [x*5], \\n, \\101.";
    "traceroute" => sys::traceroute, "traceroute host\r\nPasses the request to tracert.";
    "true" => sys::truthy, "true\r\nDoes nothing, successfully.";
    "truncate" => more::truncate, "truncate -s [+|-|<|>|/|%]size [-c] [-r file] file...\r\nMakes files as long as the size says: shorter ones are filled up with zeros, longer ones lose their end. + and - change the size by so much, < and > are at most and at least, / and % round down and up to a multiple. -r takes the size of another file. A file that is not there is made, unless -c is given.";
    "unalias" => sys::alias, "unalias name\r\nRemoves an alias.";
    "uname" => sys::uname, "uname [-a] [-s] [-n] [-r] [-v] [-m] [-p] [-i] [-o]\r\nNames the system.";
    "uniq" => text::uniq, "uniq [-c] [-d | -D | -u] [-i] [-z] [-f fields] [-s chars] [-w chars] [--group[=how]] [input [output]]\r\nDrops repeated neighbouring lines. -d shows one of each that is repeated, -D all of them, -u those that are not.";
    "unset" => sys::unset, "unset [-v] name...\r\nRemoves environment variables.";
    "unzip" => archive::unzip, "unzip [-o | -n] [-j] archive [file...] [-x file...] [-d folder]\r\nunzip -l | -t | -p archive [file...]\r\nExtracts a zip file (through tar). It asks before it replaces a file: -o replaces them all, -n none. -j puts everything in one folder. -l lists the archive, -t tests it, -p writes the files to standard output. Encrypted archives are not supported.";
    "update" => maintenance::run, "update [all|windows|apps|store|games] | update self [--check]\r\nChecks Windows, WinGet applications, Store matches and Steam flags without installing them.\r\nUpdate self checks GitHub or the PhoenixxLabs CDN. Type Y to install, or press Enter to decline.\r\nUse --check for a preview only. The new version starts in the next shell.\r\nExit 1 indicates a failed or incomplete operation, 2 invalid arguments.";
    "uptime" => sys::uptime, "uptime [-p] [-s]\r\nHow long the system has been running.";
    "vi" => sys::editor, "vi [file]\r\nOpens the file in Notepad.";
    "vim" => sys::editor, "vim [file]\r\nOpens the file in Notepad.";
    "watch" => sys::watch, "watch [-n seconds] [-t] command\r\nRuns a command again and again until Ctrl+C.";
    "wc" => text::wc, "wc [-l] [-w] [-c] [-m] [-L] [--total=when] [--files0-from=file] [file...]\r\nCounts lines, words and bytes.";
    "wget" => sys::wget, "wget [-q] [-O file] [-P folder] [-c] [-nc] [-t tries] [-T seconds] [-U agent] [--header line] [--no-check-certificate] url...\r\nDownloads files (through curl). A file that is there already is not written over: the new one becomes name.1, with -nc nothing is done, with -c the rest of it is fetched. -O names the file itself, - being standard output.";
    "which" => sys::which, "which [-a] command...\r\nSays what a command name would run.";
    "xargs" => text::xargs, "xargs [-0 | -d delimiter] [-n count] [-L lines] [-I text] [-a file] [-E end] [-s chars] [-P count] [-t] [-p] [-r] [-x] [command...]\r\nRuns a command with arguments read from standard input. Each one reaches the command as one argument, to the letter: nothing in it is taken for a wildcard, a separator or a command. -p asks before each run. The exit code is 123 when a command failed, 124 when one answered 255, 126 when it cannot be run, 127 when there is no such command. The commands run one after another, whatever -P says.";
    "xdg-open" => sys::open, "xdg-open file|url\r\nOpens something with the program registered for it.";
    "xxd" => text::xxd, "xxd [-a] [-b | -e | -p | -i | -r] [-c columns] [-g bytes] [-l length] [-s [+|-]skip] [-o offset] [-n name] [-u] [-C] [-d] [infile [outfile]]\r\nShows a file as hexadecimal bytes: -p plain, -i as a C array, -b in bits. -r makes the bytes again from such a dump.";
    "yes" => text::yes, "yes [text]\r\nRepeats a line until stopped.";
    "zip" => archive::zip, "zip [-r] [-j] [-D] [-0 ... -9] [-v] archive file... [-x pattern...] [-i pattern...]\r\nzip -d archive name...\r\nMakes a zip file (through tar), or adds to the one there is: files of the same name are replaced, the others stay. Folders are taken with all that is in them. -x leaves out what matches, -i takes only what does, -j leaves out the folder names, -D the folders themselves, -@ reads the names from standard input. -d deletes from the archive. Encryption is not supported.";
}

// Names that mean something to cmd.exe already. Their Unix meaning is tried only at the prompt, and only
// when the arguments are plainly Unix ones.
cmds! { OVERRIDES:
    "find" => files::find, "find [-P] [path...] [-name glob] [-iname glob] [-path glob] [-regex re] [-type f|d|l[,...]] [-maxdepth n] [-mindepth n] [-depth] [-size [+-]n[ckMG]] [-mtime [+-]days] [-mmin [+-]minutes] [-newer file] [-newermt date] [-perm mode] [-empty] [! | -not] [-a] [-o] [( )] [-prune] [-print] [-print0] [-printf format] [-ls] [-delete] [-quit] [-exec command {} ; | +] [-execdir command {} ;] [-ok command {} ;]\r\nWalks folders and lists what matches. A name reaches the command of -exec as one argument, to the letter; -ok asks first. -delete works from the inside out and does not go with -prune. Links are not followed. (FIND \"text\" is still the Windows command.)";
    "sort" => text::sort, "sort [-r] [-n] [-g] [-h] [-V] [-M] [-R] [-d] [-i] [-u] [-f] [-b] [-s] [-c | -C] [-m] [-z] [-k field[,field]] [-t separator] [-o file] [--files0-from=file] [file...]\r\nSorts lines, in the order of your language unless LC_ALL=C is set. -c says whether they are sorted already (exit 1 if not). (SORT with / switches is still the Windows command.)";
    "date" => sys::date, "date [-u] [-I[kind]] [-R] [--rfc-3339=kind] [-d date | -r file] [+format]\r\nPrints the date: %Y %m %d %H %M %S %a %A %b %B %j %s %F %T %z and more. -d takes 2026-07-04, \"2026-07-04 12:00\", yesterday, \"2 days ago\", \"next month\", @seconds; a day that no calendar has is refused. The clock is not set here. (DATE alone is still the Windows command.)";
    "time" => sys::time, "time command\r\nRuns a command and says how long it took: on the clock (real), and in processor time (user, sys) for the command and the programs it started. (TIME alone is still the Windows command.)";
    "mkdir" => files::mkdir, "mkdir [-p] [-v] [-m mode] folder...\r\nMakes folders, with any missing parents. A mode with nothing for group and others (-m 700) makes the folder private.";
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
    let help = match cmd.name {
        "largest" => largest::wants_help(&args),
        // any of their words may be --help and mean itself: only alone is it a call for help
        "test" | "[" | "expr" => matches!(args.as_slice(), [one] if !one.quoted && one.text == "--help"),
        _ => args.iter().any(|a| !a.quoted && a.text == "--help"),
    };
    let r = if help {
        crate::terminal::help(cmd.usage);
        0
    } else {
        (cmd.run)(sh, cmd.name, tail)
    };
    // a command that does not look for itself must not take a search that was given up for "no match"
    let r = regex::gave_up().map_or(r, |why| fail(cmd.name, why).max(2));
    let r = match WRITE_ERROR.swap(0, std::sync::atomic::Ordering::Relaxed) {
        0 => r,
        code => fail(cmd.name, &format!("write error: {}", os_error(code))).max(r),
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
            (!a.quoted || a.given) && !["/v", "/c", "/n", "/i", "/off", "/offline", "/?"].contains(&a.text.to_ascii_lowercase().as_str())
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
    fn replacing_a_file_keeps_links_and_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("cmdrs-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "old").unwrap();
        let name = file.to_str().unwrap();
        replace_file(name, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        // a program that holds the file open without sharing deletion: written in place
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = std::fs::OpenOptions::new().read(true).share_mode(3).open(&file).unwrap();
            replace_file(name, b"held").unwrap();
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"held");
        let mut p = std::fs::metadata(&file).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&file, p.clone()).unwrap();
        assert!(replace_file(name, b"no").is_err());
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&file, p).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"held");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn splitting() {
        assert_eq!(words(" -n 5  \"a b\" 'c d' e"), ["-n", "5", "a b", "c d", "e"]);
        assert_eq!(words("s/a/b/ don't"), ["s/a/b/", "don't"]);
        assert_eq!(words("\"say \\\"hi\\\"\" --x='y z'"), ["say \"hi\"", "--x=y z"]);
        assert_eq!(words("\"my dir\\\""), ["my dir\\"]);
        assert_eq!(words("\"C:\\a b\\\\\" \"c\" \"\\\\\\\"d\""), ["C:\\a b\\\\", "c", "\\\\\"d"]);
        assert_eq!(words("''"), [""]);
        assert_eq!(words("-d',' -f2 -t' ' it's 'a b'"), ["-d,", "-f2", "-t ", "it's", "a b"]);
        assert_eq!(words("s/it's/its/ O'Brien's"), ["s/it's/its/", "O'Brien's"]);
        assert_eq!(words("-e's/a/b/' x'y z'"), ["-es/a/b/", "x'y", "z'"]);
        assert!(split("\"-x\"")[0].quoted);
    }

    #[test]
    fn word_lists() {
        // whatever is in a word, it is the same word on the other side
        let mut all = split("-n 5 \"a b\" \"my dir\"/*.txt ''");
        for name in ["'x'.txt", "a,b;c=d", "a&echo x", "%OS%^!", " lead and trail ", "~", "--help", "*", "say \"hi\"", ""] {
            all.push(Arg::given(name.to_string()));
        }
        assert_eq!(split(&join_words(&all)), all);
        assert!(split(&join_words(&[])).is_empty());
        assert_eq!(split(&join_words(&[Arg::given(String::new())])).len(), 1);
        // a name is never a pattern, a home folder or two words
        assert_eq!(operands(&[Arg::given("*".into()), Arg::given("~".into()), Arg::given("a b".into())]), ["*", "~", "a b"]);
        let mixed = Arg::typed("x{}y{}").filled("{}", "*?");
        assert_eq!((mixed.text.as_str(), mixed.name_part().as_str(), mixed.given), ("x*?y*?", "*?*?", true));
        assert_eq!(split(&join_words(std::slice::from_ref(&mixed))), [mixed]);
        assert_eq!(Arg::typed("{}").filled("{}", "a"), Arg::given("a".into()));
        assert_eq!(Arg::typed("*.txt").filled("{}", "n"), Arg::typed("*.txt"));
    }

    #[test]
    fn words_for_others() {
        let given = |s: &str| Arg::given(s.to_string());
        assert_eq!(for_program(&given("a b\\")), "\"a b\\\\\"");
        assert_eq!(for_program(&given("say \"x\"")), "\"say \\\"x\\\"\"");
        assert_eq!(for_program(&given("a\\\"b")), "\"a\\\\\\\"b\"");
        assert_eq!(for_program(&given("a[1].txt")), "\"a[1].txt\"");
        assert_eq!(for_program(&given("C:\\x\\y.txt")), "C:\\x\\y.txt");
        assert_eq!(for_program(&Arg::typed("/c")), "/c");
        assert_eq!(for_program(&given("")), "\"\"");
        assert_eq!(for_batch(&given("a&b%OS%")).unwrap(), "\"a&b%OS%\"");
        assert!(for_batch(&given("a\"b")).is_err());
        // cmd /c reads a command line once more, and takes the quotes off when the command is in them
        let shell = |typed: &str, name: &str| {
            let words: Vec<Arg> = split(typed).iter().map(|a| a.filled("{}", name)).collect();
            (0..words.len()).map(|k| for_shell(&words, k)).collect::<Result<Vec<_>, _>>().map(|w| w.join(" "))
        };
        assert_eq!(shell("/c type {}", "a (1).txt").unwrap(), "/c type \"a (1).txt\"");
        assert_eq!(shell("/c \"echo {}\"", ".\\a.txt").unwrap(), "/c \"echo .\\a.txt\"");
        for (typed, name) in
            [("/c type {}", "%OS%"), ("/c type {}", "a&calc"), ("/c \"del {}\"", "a b"), ("/c {}", "a b.bat"), ("/c \"my prog\" {}", "a b")]
        {
            assert!(shell(typed, name).is_err(), "{typed} {name}");
        }
        let reads = |file: &str, typed: &str, name: &str| {
            let words: Vec<Arg> = split(typed).iter().map(|a| a.filled("{}", name)).collect();
            (0..words.len()).all(|k| may_read(file, &words, k).is_ok())
        };
        assert!(reads("pwsh.exe", "-File x.ps1 {}", "a;b $(c)"));
        assert!(!reads("powershell.exe", "-c Get-Item {}", "a;b"));
        assert!(reads("sh.exe", "-c 'cat \"$1\"' x {}", "a;b"));
        assert!(reads("sh.exe", "-c 'cat \"{}\"'", "a b"));
        assert!(!reads("sh.exe", "-c 'cat {}'", "a;b"));
        assert_eq!(for_builtin("del", &given("a,b"), true).unwrap(), "\"a,b\"");
        assert_eq!(for_builtin("del", &given("~"), true).unwrap(), "\".\\~\"");
        assert!(for_builtin("del", &given("*"), true).is_err());
        assert!(for_builtin("call", &given("a%b%"), false).is_err());
        assert_eq!(for_builtin("start", &given("a b"), true).unwrap(), "\"\" \"a b\"");
        assert_eq!(for_builtin("dir", &Arg::typed("/s"), true).unwrap(), "/s");
    }

    #[test]
    fn odd_names() {
        assert_eq!(exact("a\\b.txt"), "a\\b.txt");
        assert_eq!(exact("..\\x"), "..\\x");
        assert_eq!(exact("C:\\d\\foo."), "\\\\?\\C:\\d\\foo.");
        assert_eq!(exact("C:\\d\\.\\e\\..\\foo "), "\\\\?\\C:\\d\\foo ");
        assert_eq!(exact("\\\\srv\\share\\d.\\x"), "\\\\?\\UNC\\srv\\share\\d.\\x");
        assert_eq!(exact("C:\\x\\NUL"), "\\\\?\\C:\\x\\NUL");
        assert_eq!(exact("C:\\x\\com1.txt"), "\\\\?\\C:\\x\\com1.txt");
        assert_eq!(exact("C:\\x\\null"), "C:\\x\\null");
        assert_eq!(exact("foo."), format!("\\\\?\\{}\\foo.", cwd()));
    }

    #[test]
    fn counts() {
        assert_eq!(count("12"), Some(12));
        assert_eq!(count("1b"), Some(512));
        assert_eq!(count("2K"), Some(2048));
        assert_eq!(count("1kB"), Some(1000));
        assert_eq!(count("1MiB"), Some(1 << 20));
        assert_eq!(count("99999999999999999999999"), Some(u64::MAX));
        assert_eq!(count("99999999999G"), Some(u64::MAX));
        assert_eq!((count("x"), count("1x"), count(""), count("1KB2")), (None, None, None, None));
    }

    #[test]
    fn globs_and_braces() {
        let dir = std::env::temp_dir().join(format!("cmdrs-glob-{}", std::process::id()));
        let sub = dir.join("my dir");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(dir.join("other")).unwrap();
        for f in ["a.txt", "b.txt", "x[1].txt", "x1.txt"] {
            std::fs::write(sub.join(f), "").unwrap();
        }
        let root = dir.to_str().unwrap().to_string();
        let found = |tail: &str| -> Vec<String> {
            let words = split(&tail.replace('@', &root));
            operands(&words).into_iter().map(|p| p.replace(&format!("{root}\\"), "")).collect()
        };
        // only what is outside the quotes is a pattern
        assert_eq!(found("\"@\\my dir\"\\[ab].txt"), ["my dir\\a.txt", "my dir\\b.txt"]);
        assert_eq!(found("\"@/my dir\"/*.txt").len(), 4);
        assert_eq!(found("\"@\\my dir\\*.txt\""), ["my dir\\*.txt"]);
        assert_eq!(found("\"@/my dir/\"x\"[1]\"*"), ["my dir\\x[1].txt"]);
        // a file called what was typed is the one meant; otherwise brackets are a class
        assert_eq!(found("@\\my*\\x[1]*"), ["my dir\\x1.txt"]);
        assert_eq!(found("\"@\\my dir\"\\x[1].txt"), ["my dir\\x[1].txt"]);
        // folders without such a file are left out, and what matches nothing stays as it is
        assert_eq!(found("@\\*\\a.txt"), ["my dir\\a.txt"]);
        assert_eq!(found("@\\[qz].txt"), ["[qz].txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
        let b = |s: &str| operands(&split(s));
        assert_eq!(b("{a,b}.txt"), ["a.txt", "b.txt"]);
        assert_eq!(b("x{a,{b,c}}{1,2}"), ["xa1", "xa2", "xb1", "xb2", "xc1", "xc2"]);
        assert_eq!(b("a/{b,c}"), ["a\\b", "a\\c"]);
        assert_eq!(b("\"{a,b}\" {1234-5} {} {a,b {\"a,b\"}"), ["{a,b}", "{1234-5}", "{}", "{a,b", "{a,b}"]);
    }

    #[test]
    fn options() {
        let o = getopt(split("-n5 -c 3 --lines=7 -vq file -- -x"), &["n", "c", "lines"], Numbers::Flags, None).unwrap();
        assert_eq!(o.val(&["n"]), Some("5"));
        assert_eq!(o.val(&["c"]), Some("3"));
        assert_eq!(o.val(&["lines"]), Some("7"));
        assert!(o.has("v") && o.has("q"));
        assert_eq!(o.texts(), ["file", "-x"]);
        let o = getopt(split("-20 x"), &["n"], Numbers::Count, None).unwrap();
        assert_eq!(o.val(&["n"]), Some("20"));
        let o = getopt(split("-3 5"), &[], Numbers::Operands, None).unwrap();
        assert_eq!(o.texts(), ["-3", "5"]);
        assert!(getopt(split("-n"), &["n"], Numbers::Flags, None).is_err());
        let o = getopt(split("-i.bak -n x"), &["i?"], Numbers::Flags, None).unwrap();
        assert_eq!(o.val(&["i"]), Some(".bak"));
        assert!(o.has("n"));
        let strict = |s: &str| getopt(split(s), &["n", "lines", "i?", "suffix?"], Numbers::Flags, Some("v verbose version r # help"));
        assert!(strict("--dry-run x").is_err());
        assert!(strict("-vz x").is_err());
        assert!(strict("-v=3").is_err());
        assert!(strict("--verbose=yes").is_err());
        assert!(strict("--ver").is_err());
        assert!(strict("--v").is_err());
        assert!(strict("--r x").is_err());
        assert!(strict("--verb -r3 -i.bak --suffix --lin=4")
            .is_ok_and(|o| o.has("verbose") && o.digits() == Some(3) && o.val(&["lines"]) == Some("4")));
        assert_eq!(strict("-v x").unwrap().digits(), None);
        assert_eq!(strict("-99999999999999999999999 x").unwrap().digits(), Some(usize::MAX));
        assert!(strict("-- --dry-run").is_ok_and(|o| o.args.len() == 1));
        let o = getopt(split("-ni x"), &["i?"], Numbers::Flags, None).unwrap();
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
