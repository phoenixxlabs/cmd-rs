//! sed: a script is read and checked as a whole first, and only then is any file opened. Editing in place
//! builds the new text in memory and puts it where the file was in one step, or not at all.

use super::super::regex::{self, lower, upper, Caps, Lines, Piece, Regex, Syntax};
use super::super::*;
use super::{count, record};
use std::collections::HashMap;
use std::rc::Rc;

type Res<T> = Result<T, String>;

fn no<T>(what: &str) -> Res<T> {
    Err(what.to_string())
}

/// A regular expression of the script. The empty one stands for the last one used, whichever that is when
/// the script runs.
type Pattern = Option<Rc<Regex>>;

enum Addr {
    /// line 0 is only there to begin `0,/re/`
    Line(usize),
    Last,
    Re(Pattern),
    /// first~step
    Step(usize, usize),
}

enum Addr2 {
    At(Addr),
    /// +N
    Plus(usize),
    /// ~N: the next line whose number is a multiple of N
    Multiple(usize),
}

/// A piece of the right side of an `s` command.
#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Group(usize),
    /// \U \L \E, and \u \l for one letter
    Case(char),
}

struct Subst {
    re: Pattern,
    with: Vec<Part>,
    /// the highest group used
    groups: usize,
    global: bool,
    nth: usize,
    print: bool,
    write: Option<usize>,
}

enum Op {
    Subst(Box<Subst>),
    Translate(HashMap<char, char>),
    Append(Option<String>),
    Insert(Option<String>),
    Change(Option<String>),
    Delete,
    DeleteFirst,
    Print,
    PrintFirst,
    /// how long its lines may be, when the command says so
    List(Option<usize>),
    Quit(bool, i32),
    LineNumber,
    FileName,
    Next,
    NextAppend,
    Hold,
    HoldAppend,
    Get,
    GetAppend,
    Exchange,
    Zap,
    /// r: the file comes after the line; with the address 0, before the first line, there and then
    Read(String, bool),
    ReadLine(String),
    /// to which of the script's files, and whether only the first line
    Write(usize, bool),
    /// `{`: where the block ends, to go there when the address does not match
    Block(usize),
    /// b, t, T: where to go; past the end is the end of the script
    Branch(usize),
    BranchIf(usize),
    BranchIfNot(usize),
}

struct Cmd {
    a1: Option<Addr>,
    a2: Option<Addr2>,
    negate: bool,
    in_range: bool,
    /// a range that began at a line number is over, and does not begin again
    closed: bool,
    range_end: usize,
    op: Op,
}

impl Cmd {
    /// As it is before the first line.
    fn reset(&mut self) {
        self.in_range = matches!(self.a1, Some(Addr::Line(0)));
        self.closed = false;
    }
}

// ---- reading the script ------------------------------------------------------------------------------

#[derive(Default)]
struct Script {
    c: Vec<char>,
    i: usize,
    /// where each `-e` and each `-f` begins, and the name of the file
    parts: Vec<(usize, Option<String>)>,
    extended: bool,
    /// the input is cut at NULs, and its newlines are no ends of lines
    nul: bool,
    sandbox: bool,
    /// the script begins with #n
    quiet: bool,
    /// the files that w writes
    outs: Vec<String>,
    /// the exit code for what is wrong with the script
    code: i32,
}

/// An escape that stands for a character, at `i` past its backslash: which, and how long it is. `digits`:
/// how many of them `\d` needs (in a pattern `\d` alone is any digit).
fn escape(c: &[char], i: usize, digits: usize) -> Option<(char, usize)> {
    let code = |i: usize, most: usize, radix: u32| -> Option<(u8, usize)> {
        let n = c[i..].iter().take(most).take_while(|c| c.is_digit(radix)).count();
        let v = c[i..i + n].iter().fold(0, |v, c| v * radix + c.to_digit(radix).unwrap_or(0));
        (n > 0).then_some((v as u8, n + 1))
    };
    let byte = |i: usize| match c.get(i)? {
        'd' => code(i + 1, 3, 10).filter(|v| v.1 > digits),
        'o' => code(i + 1, 3, 8),
        'x' => code(i + 1, 2, 16),
        _ => None,
    };
    let simple = match c.get(i)? {
        'a' => '\x07',
        'f' => '\x0c',
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'v' => '\x0b',
        'c' => {
            let x = *c.get(i + 1).filter(|x| x.is_ascii() && **x != '\n')?;
            return Some(((x.to_ascii_uppercase() as u8 ^ 0x40) as char, 2));
        }
        _ => {
            let (first, mut used) = byte(i)?;
            // the bytes of one character written one by one: \xc3\xa9
            let mut bytes = vec![first];
            while first >= 0xC2 && bytes.len() < 4 && c.get(i + used) == Some(&'\\') {
                let Some((b, n)) = byte(i + used + 1).filter(|b| b.0 & 0xC0 == 0x80) else { break };
                bytes.push(b);
                used += n + 1;
                if let Some(whole) = std::str::from_utf8(&bytes).ok().and_then(|s| s.chars().next()) {
                    return Some((whole, used));
                }
            }
            return byte(i).map(|(b, n)| (b as char, n));
        }
    };
    Some((simple, 1))
}

impl Script {
    fn add(&mut self, text: &str, file: Option<String>) {
        if !self.parts.is_empty() {
            self.c.push('\n');
        }
        self.parts.push((self.c.len(), file));
        self.c.extend(text.chars());
    }

    /// What is wrong, and where in the script the reading stopped, the way GNU says it.
    fn place(&self, what: &str) -> String {
        let at = self.i.min(self.c.len());
        let k = self.parts.iter().rposition(|p| p.0 <= at).unwrap_or(0);
        let Some((start, file)) = self.parts.get(k) else { return what.to_string() };
        match file {
            Some(name) => format!("file {name} line {}: {what}", 1 + self.c[*start..at].iter().filter(|c| **c == '\n').count()),
            None => {
                let n = self.parts[..=k].iter().filter(|p| p.1.is_none()).count();
                format!("-e expression #{n}, char {}: {what}", at - start)
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c);
        self.i += usize::from(hit);
        hit
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.i += 1;
        }
    }

    fn number(&mut self) -> Option<usize> {
        let n = self.c[self.i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let text: String = self.c[self.i..self.i + n].iter().collect();
        self.i += n;
        count(&text)
    }

    /// Text up to the delimiter. An escaped delimiter is the delimiter; every other escape stays as it is
    /// for whoever reads the text next. In a pattern, a delimiter inside [brackets] is ordinary.
    fn until(&mut self, delim: char, pattern: bool) -> Option<Vec<char>> {
        let mut out = Vec::new();
        let mut bracket = false;
        loop {
            let c = self.peek()?;
            self.i += 1;
            match c {
                '\n' => return None,
                '\\' if !bracket => {
                    let next = self.peek()?;
                    self.i += 1;
                    // \& with & as the delimiter is still the character and not the match
                    let bare = (next == '\n' && pattern) || (next == delim && (next != '&' || pattern));
                    if !bare {
                        out.push(c);
                    }
                    out.push(next);
                }
                _ if c == delim && !bracket => return Some(out),
                '[' if pattern && !bracket => {
                    out.push(c);
                    // a ] straight after [ or [^ is a member; a bracket that is never closed is none
                    let mut from = self.i + usize::from(self.peek() == Some('^'));
                    from += usize::from(self.c.get(from) == Some(&']'));
                    bracket = self.c[from.min(self.c.len())..].iter().take_while(|c| **c != '\n').any(|c| *c == ']');
                    if bracket {
                        out.extend(&self.c[self.i..from]);
                        self.i = from;
                    }
                }
                '[' if bracket && matches!(self.peek(), Some(':' | '.' | '=')) => {
                    // [:alpha:] and its like, whose ] closes nothing
                    out.push(c);
                    let sign = self.c[self.i];
                    if let Some(end) = (self.i + 1..self.c.len() - 1).find(|&k| self.c[k] == sign && self.c[k + 1] == ']') {
                        out.extend(&self.c[self.i..end + 2]);
                        self.i = end + 2;
                    }
                }
                c => {
                    bracket &= c != ']';
                    out.push(c);
                }
            }
        }
    }

    /// A pattern as the regular-expression reader takes it: the escapes that name a character by its code
    /// made into that character.
    fn pattern(&self, c: &[char], icase: bool, lines: bool) -> Res<Pattern> {
        if c.is_empty() {
            return if icase || lines { no("cannot specify modifiers on empty regexp") } else { Ok(None) };
        }
        let mut text = String::new();
        let mut i = 0;
        while i < c.len() {
            if c[i] != '\\' || i + 1 == c.len() {
                text.push(c[i]);
                i += 1;
            } else if let Some((ch, n)) = escape(c, i + 1, 3) {
                // as GNU: the character is then read as if it had been written, special or not
                text.push(ch);
                i += 1 + n;
            } else {
                text.extend([c[i], c[i + 1]]);
                i += 2;
            }
        }
        let syntax = if self.extended { Syntax::SedExtended } else { Syntax::SedBasic };
        let lines = match (lines, self.nul) {
            (false, _) => Lines::One,
            (true, false) => Lines::Many,
            (true, true) => Lines::Apart,
        };
        Regex::with(&text, syntax, icase, lines).map(|re| Some(Rc::new(re)))
    }

    fn addr(&mut self) -> Res<Option<Addr>> {
        Ok(Some(match self.peek() {
            Some(d) if d.is_ascii_digit() => {
                let n = self.number().unwrap_or(0);
                self.blanks();
                if !self.eat('~') {
                    return Ok(Some(Addr::Line(n)));
                }
                self.blanks();
                match self.number().unwrap_or(0) {
                    0 => Addr::Line(n),
                    step => Addr::Step(n, step),
                }
            }
            Some('$') => {
                self.i += 1;
                Addr::Last
            }
            Some(c @ ('/' | '\\')) => {
                self.i += 1;
                let delim = if c == '/' { Some(c) } else { self.peek().filter(|c| !matches!(c, '\n' | '\\')) };
                self.i += usize::from(c == '\\');
                let Some(text) = delim.and_then(|d| self.until(d, true)) else { return no("unterminated address regex") };
                let (mut icase, mut lines) = (false, false);
                loop {
                    self.blanks();
                    if self.eat('I') {
                        icase = true;
                    } else if self.eat('M') {
                        lines = true;
                    } else {
                        break;
                    }
                }
                Addr::Re(self.pattern(&text, icase, lines)?)
            }
            _ => return Ok(None),
        }))
    }

    fn addr2(&mut self) -> Res<Addr2> {
        self.blanks();
        if self.eat('+') {
            return Ok(Addr2::Plus(self.number().ok_or("expected a number after `+'")?));
        }
        if self.eat('~') {
            return Ok(Addr2::Multiple(self.number().ok_or("expected a number after `~'")?));
        }
        self.addr()?.map(Addr2::At).ok_or("unexpected `,'".to_string())
    }

    /// Nothing may follow a command but the end of it: what did would be run as a command of its own.
    fn end(&mut self) -> Res<()> {
        self.blanks();
        match self.peek() {
            None | Some('}' | '#') => Ok(()),
            Some(c) => {
                self.i += 1;
                if matches!(c, ';' | '\n') {
                    Ok(())
                } else {
                    no("extra characters after command")
                }
            }
        }
    }

    /// The text of a, i and c: the rest of the line, and more lines for as long as one ends in a backslash.
    fn text(&mut self) -> Res<Option<String>> {
        self.blanks();
        match self.peek() {
            None | Some('\n') => return no("expected \\ after `a', `c' or `i'"),
            Some('\\') => {
                self.i += 1;
                if self.peek().is_none() {
                    return Ok(None);
                }
                self.eat('\n');
            }
            _ => {}
        }
        let mut t = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '\n' => break,
                '\\' => {
                    if let Some((ch, n)) = escape(&self.c, self.i, 1) {
                        t.push(ch);
                        self.i += n;
                    } else if let Some(ch) = self.peek() {
                        t.push(ch);
                        self.i += 1;
                    }
                }
                c => t.push(c),
            }
        }
        Ok(Some(t))
    }

    fn label(&mut self) -> String {
        self.blanks();
        let n = self.c[self.i..].iter().take_while(|c| !c.is_whitespace() && !matches!(c, ';' | '}')).count();
        self.i += n;
        self.c[self.i - n..self.i].iter().collect()
    }

    /// The name after r, R, w and W: all the rest of the line.
    fn file(&mut self) -> Res<String> {
        self.blanks();
        let n = self.c[self.i..].iter().take_while(|c| **c != '\n').count();
        let name: String = self.c[self.i..self.i + n].iter().collect();
        self.i += n;
        if name.is_empty() {
            return no("missing filename in r/R/w/W commands");
        }
        if self.sandbox {
            return no("e/r/w commands disabled in sandbox mode");
        }
        Ok(if name.starts_with("/dev/std") { name } else { to_windows(&name) })
    }

    fn out(&mut self) -> Res<usize> {
        let name = self.file()?;
        if let Some(k) = self.outs.iter().position(|o| *o == name) {
            return Ok(k);
        }
        self.outs.push(name);
        Ok(self.outs.len() - 1)
    }

    fn substitution(&mut self) -> Res<Subst> {
        const OPEN: &str = "unterminated `s' command";
        let delim = self.peek().filter(|c| !matches!(c, '\n' | '\\')).ok_or(OPEN)?;
        self.i += 1;
        let pattern = self.until(delim, true).ok_or(OPEN)?;
        let with = replacement(&self.until(delim, false).ok_or(OPEN)?);
        let groups = with.iter().map(|p| if let Part::Group(n) = p { *n } else { 0 }).max().unwrap_or(0);
        let mut s = Subst { re: None, with, groups, global: false, nth: 0, print: false, write: None };
        let (mut icase, mut lines) = (false, false);
        loop {
            let c = self.peek();
            if c.is_some_and(|c| c.is_ascii_digit()) {
                if s.nth != 0 {
                    return no("multiple number options to `s' command");
                }
                s.nth = self.number().unwrap_or(0);
                if s.nth == 0 {
                    return no("number option to `s' command may not be zero");
                }
                continue;
            }
            if matches!(c, None | Some('}' | '#')) {
                break;
            }
            self.i += 1;
            match c {
                Some(' ' | '\t') => {}
                Some(';' | '\n') => break,
                Some('i' | 'I') => icase = true,
                Some('m' | 'M') => lines = true,
                Some('g') if s.global => return no("multiple `g' options to `s' command"),
                Some('g') => s.global = true,
                Some('p') if s.print => return no("multiple `p' options to `s' command"),
                Some('p') => s.print = true,
                Some('w') => {
                    s.write = Some(self.out()?);
                    break;
                }
                Some('e') => return no("the `e' option of `s', which runs commands, is not supported"),
                _ => return no("unknown option to `s'"),
            }
        }
        s.re = self.pattern(&pattern, icase, lines)?;
        if let Some(re) = &s.re {
            check_groups(&s, re)?;
        }
        Ok(s)
    }

    fn translation(&mut self) -> Res<HashMap<char, char>> {
        const OPEN: &str = "unterminated `y' command";
        let delim = self.peek().filter(|c| !matches!(c, '\n' | '\\')).ok_or(OPEN)?;
        self.i += 1;
        let mut side = || -> Res<Vec<char>> {
            let c = self.until(delim, false).ok_or(OPEN)?;
            let (mut out, mut i) = (Vec::new(), 0);
            while i < c.len() {
                let (ch, n) = match (c[i], c.get(i + 1)) {
                    ('\\', Some(&next)) => escape(&c, i + 1, 1).map_or((next, 2), |(ch, n)| (ch, n + 1)),
                    (ch, _) => (ch, 1),
                };
                out.push(ch);
                i += n;
            }
            Ok(out)
        };
        let (from, to) = (side()?, side()?);
        if from.len() != to.len() {
            return no("strings for `y' command are different lengths");
        }
        // of two that are the same the first counts
        Ok(from.into_iter().zip(to).rev().collect())
    }

    fn parse(&mut self) -> Res<Vec<Cmd>> {
        let mut prog: Vec<Cmd> = Vec::new();
        let mut blocks: Vec<usize> = Vec::new();
        let mut labels: HashMap<String, usize> = HashMap::new();
        let mut jumps: Vec<(usize, String)> = Vec::new();
        self.quiet = self.c.starts_with(&['#', 'n']) && matches!(self.c.get(2), None | Some('\n'));
        loop {
            while self.peek().is_some_and(|c| c == ';' || c.is_whitespace()) {
                self.i += 1;
            }
            match self.peek() {
                None => break,
                Some('+' | '~') => return no("invalid usage of +N or ~N as first address"),
                _ => {}
            }
            let mut a1 = self.addr()?;
            let mut a2 = None;
            self.blanks();
            if a1.is_some() && self.eat(',') {
                a2 = Some(self.addr2()?);
            }
            // 0r: the file comes before the first line
            let before = a2.is_none() && self.peek() == Some('r');
            if matches!(a1, Some(Addr::Line(0))) && !before && !matches!(a2, Some(Addr2::At(Addr::Re(_)))) {
                self.i += 1;
                return no("invalid usage of line address 0");
            }
            self.blanks();
            let negate = self.eat('!');
            self.blanks();
            if negate && self.eat('!') {
                return no("multiple `!'s");
            }
            let Some(letter) = self.peek() else { return no("missing command") };
            self.i += 1;
            let op = match letter {
                '#' if a1.is_some() => return no("comments don't accept any addresses"),
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                    continue;
                }
                '}' => {
                    let start = blocks.pop().ok_or("unexpected `}'")?;
                    if a1.is_some() {
                        return no("} doesn't want any addresses");
                    }
                    self.end()?;
                    prog[start].op = Op::Block(prog.len());
                    continue;
                }
                ':' if a1.is_some() => return no(": doesn't want any addresses"),
                ':' => {
                    let name = self.label();
                    if name.is_empty() {
                        return no("\":\" lacks a label");
                    }
                    labels.entry(name).or_insert(prog.len());
                    continue;
                }
                // the version of sed the script needs
                'v' => {
                    self.label();
                    self.end()?;
                    continue;
                }
                'q' | 'Q' if a2.is_some() => return no("command only uses one address"),
                '{' => {
                    blocks.push(prog.len());
                    Op::Block(0)
                }
                's' => Op::Subst(Box::new(self.substitution()?)),
                'a' => Op::Append(self.text()?),
                'i' => Op::Insert(self.text()?),
                'c' => Op::Change(self.text()?),
                'r' => {
                    let before = matches!(a1, Some(Addr::Line(0))) && a2.is_none();
                    if before {
                        a1 = Some(Addr::Line(1));
                    }
                    Op::Read(self.file()?, before)
                }
                'R' => Op::ReadLine(self.file()?),
                'w' => Op::Write(self.out()?, false),
                'W' => Op::Write(self.out()?, true),
                'e' => return no("`e', which runs commands, is not supported"),
                '\n' => return no("missing command"),
                _ => {
                    let op = self.simple(letter)?;
                    if matches!(op, Op::Branch(_) | Op::BranchIf(_) | Op::BranchIfNot(_)) {
                        jumps.push((prog.len(), self.label()));
                    }
                    self.end()?;
                    op
                }
            };
            prog.push(Cmd { a1, a2, negate, in_range: false, closed: false, range_end: 0, op });
        }
        if !blocks.is_empty() {
            self.i = self.parts.last().map_or(0, |p| p.0);
            return no("unmatched `{'");
        }
        for (at, name) in jumps {
            if name.is_empty() {
                continue;
            }
            let Some(&to) = labels.get(&name) else {
                // not wrong in one place, but as a whole
                self.parts.clear();
                self.code = 4;
                return Err(format!("can't find label for jump to `{name}'"));
            };
            if let Op::Branch(t) | Op::BranchIf(t) | Op::BranchIfNot(t) = &mut prog[at].op {
                *t = to;
            }
        }
        Ok(prog)
    }

    /// The commands that take no more than a number.
    fn simple(&mut self, letter: char) -> Res<Op> {
        Ok(match letter {
            'y' => Op::Translate(self.translation()?),
            'd' => Op::Delete,
            'D' => Op::DeleteFirst,
            'p' => Op::Print,
            'P' => Op::PrintFirst,
            'l' => {
                self.blanks();
                Op::List(self.number())
            }
            'q' | 'Q' => {
                self.blanks();
                // what a process on Unix can give back
                Op::Quit(letter == 'q', (self.number().unwrap_or(0) & 0xFF) as i32)
            }
            '=' => Op::LineNumber,
            'F' => Op::FileName,
            'n' => Op::Next,
            'N' => Op::NextAppend,
            'h' => Op::Hold,
            'H' => Op::HoldAppend,
            'g' => Op::Get,
            'G' => Op::GetAppend,
            'x' => Op::Exchange,
            'z' => Op::Zap,
            'b' => Op::Branch(usize::MAX),
            't' => Op::BranchIf(usize::MAX),
            'T' => Op::BranchIfNot(usize::MAX),
            other => return Err(format!("unknown command: `{other}'")),
        })
    }
}

fn check_groups(s: &Subst, re: &Regex) -> Res<()> {
    if s.groups > re.groups() {
        return Err(format!("invalid reference \\{} on `s' command's RHS", s.groups));
    }
    Ok(())
}

fn replacement(c: &[char]) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while i < c.len() {
        let mut part = None;
        match (c[i], c.get(i + 1)) {
            ('&', _) => part = Some(Part::Group(0)),
            ('\\', Some(&e)) => {
                i += 1;
                match e {
                    '0'..='9' => part = Some(Part::Group(e as usize - '0' as usize)),
                    'U' | 'L' | 'E' | 'u' | 'l' => part = Some(Part::Case(e)),
                    _ => {
                        let (ch, n) = escape(c, i, 1).unwrap_or((e, 1));
                        text.push(ch);
                        i += n - 1;
                    }
                }
            }
            (ch, _) => text.push(ch),
        }
        i += 1;
        if let Some(part) = part {
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            parts.push(part);
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    parts
}

// ---- the input ---------------------------------------------------------------------------------------

/// How lines are told apart.
#[derive(Clone, Copy, Default)]
struct Cut {
    /// at a NUL
    nul: bool,
    /// a CR before the newline is part of the line
    cr: bool,
}

impl Cut {
    fn line(self, src: &mut Source) -> Option<Line<'_>> {
        match (self.nul, self.cr) {
            (true, _) => record(src, 0),
            (_, true) => record(src, b'\n'),
            _ => src.line(),
        }
    }

    fn delimiter(self) -> char {
        if self.nul {
            '\0'
        } else {
            '\n'
        }
    }
}

/// One line of sed's input.
struct Rec {
    piece: Piece,
    ends: Ends,
    /// the first line of a file, when each file is a text of its own
    first: bool,
    file: Rc<str>,
}

/// The input files as one run of lines, with a look ahead for `$`.
struct Feed<'a> {
    cmd: &'a str,
    files: Vec<String>,
    at: usize,
    cut: Cut,
    separate: bool,
    src: Option<Source>,
    /// the file that is being read, and whether none of its lines has been handed on
    file: Rc<str>,
    fresh: bool,
    ahead: Option<Rec>,
    /// the exit code for the files that could not be read
    code: i32,
}

impl<'a> Feed<'a> {
    fn new(cmd: &'a str, files: Vec<String>, cut: Cut, separate: bool) -> Feed<'a> {
        Feed { cmd, files, at: 0, cut, separate, src: None, file: "-".into(), fresh: false, ahead: None, code: 0 }
    }

    /// The text of a file that has been read already.
    fn held(cmd: &'a str, name: &str, data: Vec<u8>, cut: Cut) -> Feed<'a> {
        let mut feed = Feed::new(cmd, Vec::new(), cut, false);
        feed.file = name.into();
        feed.src = Some(Source {
            h: 0,
            owned: false,
            buf: data,
            pos: 0,
            eof: true,
            live: false,
            binary: false,
            eol: b"\r\n",
            ends: b'\n',
            name: name.to_string(),
            error: 0,
        });
        feed
    }

    fn trouble(&mut self, what: &str, code: i32) {
        fail(self.cmd, what);
        self.code = code;
    }

    fn pull(&mut self) -> Option<Rec> {
        loop {
            let Some(src) = self.src.as_mut() else {
                let name = self.files.get(self.at)?.clone();
                self.at += 1;
                match Source::open(&name, true) {
                    // it would read what it writes for ever
                    Ok(s) if s.is_output() => self.trouble(&format!("input file '{name}' is also the output"), 4),
                    Ok(s) => {
                        self.src = Some(s);
                        self.file = name.into();
                        self.fresh = true;
                    }
                    Err(e) => self.trouble(&format!("can't read {e}"), 2),
                }
                continue;
            };
            if let Some(l) = self.cut.line(src) {
                let first = std::mem::take(&mut self.fresh) && self.separate;
                return Some(Rec {
                    piece: Piece::new(l.body),
                    ends: Ends { open: l.eol.is_empty(), end: l.end },
                    first,
                    file: self.file.clone(),
                });
            }
            if let Some(e) = src.error() {
                self.trouble(&format!("read error on {e}"), 4);
            }
            self.src = None;
        }
    }

    fn next(&mut self) -> Option<Rec> {
        self.ahead.take().or_else(|| self.pull())
    }

    fn is_last(&mut self) -> bool {
        if self.ahead.is_none() {
            self.ahead = self.pull();
        }
        self.ahead.as_ref().is_none_or(|r| r.first)
    }

    fn idle(&self) -> bool {
        self.ahead.is_none() && self.src.as_ref().is_none_or(|s| s.idle())
    }
}

// ---- the output --------------------------------------------------------------------------------------

/// How a line printed for the line in hand ends, and whether that line itself had no ending.
#[derive(Clone, Copy)]
struct Ends {
    open: bool,
    end: &'static [u8],
}

impl Ends {
    /// For text of the script's own, which is in lines even where the input is not.
    fn text(self) -> Ends {
        Ends { open: false, end: if self.end == b"\0" { b"\n" } else { self.end } }
    }
}

/// Text on its way out.
#[derive(Default)]
struct Printer {
    buf: Vec<u8>,
    /// a line was printed without its ending: it gets one if anything follows
    pending: Option<&'static [u8]>,
}

impl Printer {
    fn settle(&mut self) {
        if let Some(e) = self.pending.take() {
            self.buf.extend_from_slice(e);
        }
    }

    /// `own`: the text is the line itself and ends the way the line did; otherwise it always gets an ending.
    fn put(&mut self, text: &[u8], ends: Ends, own: bool) {
        self.settle();
        if ends.end == b"\r\n" && text.contains(&b'\n') {
            // lines joined by N, and lines made by a \n, are lines of this file like the others
            for (k, &b) in text.iter().enumerate() {
                if b == b'\n' && (k == 0 || text[k - 1] != b'\r') {
                    self.buf.push(b'\r');
                }
                self.buf.push(b);
            }
        } else {
            self.buf.extend_from_slice(text);
        }
        if own && ends.open {
            self.pending = Some(ends.end);
        } else {
            self.buf.extend_from_slice(ends.end);
        }
    }
}

enum Target {
    /// where everything else is printed
    Main,
    Stdout,
    Stderr,
    File(String, HANDLE),
}

/// A file the script writes.
struct Sink {
    to: Target,
    p: Printer,
}

impl Sink {
    fn flush(&mut self) -> Res<()> {
        let h = match &self.to {
            Target::Main => return Ok(()),
            Target::Stdout => io::stdout(),
            Target::Stderr => io::stderr(),
            Target::File(_, h) => *h,
        };
        let good = io::write_bytes(h, &self.p.buf);
        let code = last_error();
        self.p.buf.clear();
        match &self.to {
            Target::File(name, _) if !good => Err(format!("couldn't write {name}: {}", os_error(code))),
            _ => Ok(()),
        }
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        if let Target::File(_, h) = self.to {
            unsafe { CloseHandle(h) };
        }
    }
}

// ---- running it --------------------------------------------------------------------------------------

/// How a run ended.
#[derive(Debug, PartialEq)]
enum End {
    /// out of lines, or by q with its code
    Done(Option<i32>),
    /// Ctrl+C, or nobody is there to read any more: what there is so far is only a part
    Stopped,
    Failed(String, i32),
}

struct Sed {
    prog: Vec<Cmd>,
    quiet: bool,
    cut: Cut,
    width: usize,
    hold: Piece,
    /// what is held is a line that had no ending
    hold_open: bool,
    /// the regular expression last used: what an empty one means
    last: Last,
    outs: Vec<Sink>,
    /// the files R reads from, as far as it has come
    reads: HashMap<String, Option<Source>>,
}

/// What a, r and R had in mind comes out once the line is done with.
enum Later {
    Text(String),
    File(String),
    Line(Vec<u8>),
}

/// The regular expression last used, and whether that was as an address.
#[derive(Default)]
struct Last {
    re: Pattern,
    address: bool,
}

fn pick(last: &mut Last, re: &Pattern, address: bool) -> Res<Rc<Regex>> {
    if let Some(re) = re {
        if !last.re.as_ref().is_some_and(|l| Rc::ptr_eq(l, re)) {
            last.re = Some(re.clone());
        }
        last.address = address;
    }
    last.re.clone().ok_or("no previous regular expression".to_string())
}

/// `s///`: the text with the replacement made, or `None` when nothing matched.
fn substitute(text: &str, re: &Regex, s: &Subst, caps: &mut Caps) -> Option<String> {
    let mut out = String::new();
    let (mut at, mut seen, mut done) = (0, 0, false);
    let mut last_end = usize::MAX;
    while at <= text.len() {
        let found = if s.groups == 0 {
            re.span(text, at)
        } else if re.captures(text, at, caps) {
            caps[0]
        } else {
            None
        };
        let Some((a, b)) = found else { break };
        out.push_str(&text[at..a]);
        // an empty match straight after a match is no match
        if a != b || a != last_end {
            seen += 1;
            if seen >= s.nth.max(1) {
                let group = |n: usize| match n {
                    0 => &text[a..b],
                    n => caps.get(n).copied().flatten().map_or("", |(a, b)| &text[a..b]),
                };
                fill(&s.with, group, &mut out);
                done = true;
            } else {
                out.push_str(&text[a..b]);
            }
            last_end = b;
        }
        at = b;
        if a == b {
            let Some(c) = text[a..].chars().next() else {
                at = text.len() + 1;
                break;
            };
            out.push(c);
            at += c.len_utf8();
        }
        if done && !s.global {
            break;
        }
    }
    if !done {
        return None;
    }
    out.push_str(text.get(at..).unwrap_or(""));
    Some(out)
}

fn fill<'t>(with: &'t [Part], group: impl Fn(usize) -> &'t str, out: &mut String) {
    // the case of what is to come, and of its first letter only
    let (mut all, mut one) = (None, None);
    for part in with {
        let text = match part {
            Part::Text(t) => t,
            Part::Group(n) => group(*n),
            Part::Case(c) => {
                match c {
                    'u' | 'l' => one = Some(*c == 'u'),
                    'E' => (all, one) = (None, None),
                    _ => (all, one) = (Some(*c == 'U'), None),
                }
                continue;
            }
        };
        if all.is_none() && one.is_none() {
            out.push_str(text);
            continue;
        }
        for c in text.chars() {
            out.push(match one.take().or(all) {
                Some(true) => upper(c),
                Some(false) => lower(c),
                None => c,
            });
        }
    }
}

/// What is really there: escapes for what cannot be seen, a $ at the end, and long lines folded with a
/// backslash.
fn list(piece: &Piece, width: usize) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    for &b in piece.bytes().iter() {
        let shown = match b {
            b'\\' => "\\\\".to_string(),
            b'\n' => "\\n".to_string(),
            b'\t' => "\\t".to_string(),
            b'\r' => "\\r".to_string(),
            0x07 => "\\a".to_string(),
            0x08 => "\\b".to_string(),
            0x0b => "\\v".to_string(),
            0x0c => "\\f".to_string(),
            b' '..=b'~' => (b as char).to_string(),
            b => format!("\\{b:03o}"),
        };
        if width > 0 && line.len() + shown.len() > width - 1 {
            line.push(b'\\');
            lines.push(std::mem::take(&mut line));
        }
        line.extend_from_slice(shown.as_bytes());
    }
    line.push(b'$');
    lines.push(line);
    lines
}

impl Cmd {
    /// Is this command for the line in hand?
    fn applies(&mut self, line: usize, text: &str, feed: &mut Feed, last: &mut Last) -> Res<bool> {
        let mut matches = |a: &Addr| -> Res<bool> {
            Ok(match a {
                Addr::Line(n) => *n == line,
                Addr::Last => feed.is_last(),
                Addr::Re(re) => pick(last, re, true)?.is_match(text),
                Addr::Step(first, step) => line >= *first && (line - first).is_multiple_of(*step),
            })
        };
        let Some(a1) = &self.a1 else { return Ok(!self.negate) };
        let Some(a2) = &self.a2 else { return Ok(matches(a1)? != self.negate) };
        let hit = if self.in_range {
            match a2 {
                // n and N may have gone past the end: that line is not one of the range
                Addr2::At(Addr::Line(n)) => {
                    self.in_range = line < *n;
                    line <= *n
                }
                Addr2::Plus(_) | Addr2::Multiple(_) => {
                    self.in_range = line < self.range_end;
                    true
                }
                Addr2::At(a) => {
                    self.in_range = !matches(a)?;
                    true
                }
            }
        } else {
            // a range that begins at a line number begins with the first line looked at from there on
            let (begins, exact) = match a1 {
                Addr::Line(n) => (!self.closed && line >= *n, line == *n),
                a => (matches(a)?, true),
            };
            if !begins {
                return Ok(self.negate);
            }
            let mut hit = true;
            self.in_range = match a2 {
                Addr2::At(Addr::Line(n)) => {
                    hit = exact || line <= *n;
                    line < *n
                }
                Addr2::Plus(n) => {
                    self.range_end = line.saturating_add(*n);
                    *n > 0
                }
                Addr2::Multiple(n) => {
                    self.range_end = (line / (*n).max(1) + 1).saturating_mul(*n);
                    *n > 0
                }
                // one that is met at once ends the range at once
                Addr2::At(a @ (Addr::Step(..) | Addr::Last)) => !matches(a)?,
                Addr2::At(_) => true,
            };
            hit
        };
        self.closed = !self.in_range;
        Ok(hit != self.negate)
    }
}

impl Sed {
    /// As it is before the first line of a text.
    fn reset(&mut self) {
        self.prog.iter_mut().for_each(Cmd::reset);
        // GNU forgets what it held, but not that it had no ending
        self.hold = Piece::default();
        self.reads.clear();
    }

    fn flush(&mut self) -> Res<()> {
        self.outs.iter_mut().try_for_each(Sink::flush)
    }

    /// To one of the script's files.
    fn write(&mut self, out: usize, main: &mut Printer, text: &[u8], ends: Ends, own: bool) -> Res<()> {
        // each has its own idea of whether a line is still open, even the one that is the main output
        let sink = &mut self.outs[out];
        sink.p.put(text, ends, own);
        match sink.to {
            Target::Main => main.buf.append(&mut sink.p.buf),
            Target::File(..) if sink.p.buf.len() < 1 << 16 => {}
            _ => sink.flush()?,
        }
        Ok(())
    }

    fn dump(&mut self, later: &mut Vec<Later>, p: &mut Printer, ends: Ends) -> Res<()> {
        if !later.is_empty() {
            p.settle();
        }
        for item in later.drain(..) {
            match item {
                Later::Text(t) => p.put(t.as_bytes(), ends.text(), false),
                // as it is in its file, ending and all
                Later::Line(b) => p.buf.extend_from_slice(&b),
                Later::File(name) => {
                    // the script may be writing that very file
                    self.flush()?;
                    // one that is not there has nothing to add
                    if let Ok(data) = text_of(if name == "/dev/stdin" { "-" } else { &name }) {
                        p.buf.extend_from_slice(&data);
                    }
                }
            }
        }
        Ok(())
    }

    /// Run the script over the input. What is printed gathers in `p`; `sink` is called after each line (with
    /// `true` when it is a good moment to show it) and says whether to go on.
    fn run(&mut self, feed: &mut Feed, p: &mut Printer, sink: &mut dyn FnMut(&mut Printer, bool) -> bool) -> End {
        self.lines(feed, p, sink).unwrap_or_else(|e| End::Failed(e, 1))
    }

    fn lines(&mut self, feed: &mut Feed, p: &mut Printer, sink: &mut dyn FnMut(&mut Printer, bool) -> bool) -> Res<End> {
        let by = self.cut.delimiter();
        let mut space = Piece::default();
        let mut ends = Ends { open: false, end: b"\r\n" };
        let mut file: Rc<str> = "-".into();
        let mut line = 0usize;
        // D begins again with what it left; t asks whether anything was replaced since a line was read
        let (mut again, mut replaced) = (false, false);
        let mut caps = Caps::new();
        let mut later: Vec<Later> = Vec::new();
        loop {
            if !again {
                let Some(rec) = feed.next() else { break };
                if rec.first {
                    line = 0;
                    self.reset();
                }
                line += 1;
                (space, ends, file) = (rec.piece, rec.ends, rec.file);
                replaced = false;
            }
            again = false;
            let mut autoprint = !self.quiet;
            let mut quit: Option<i32> = None;
            let mut ended = false;
            let mut pc = 0;
            while pc < self.prog.len() {
                if !self.prog[pc].applies(line, &space.text, feed, &mut self.last)? {
                    pc = match self.prog[pc].op {
                        Op::Block(end) => end,
                        _ => pc + 1,
                    };
                    continue;
                }
                let cmd = &self.prog[pc];
                pc += 1;
                match &cmd.op {
                    Op::Subst(s) => {
                        let re = pick(&mut self.last, &s.re, false)?;
                        // GNU looks only when the expression was an address's; from another s, a group
                        // that is not there is empty
                        if self.last.address {
                            check_groups(s, &re)?;
                        }
                        if let Some(new) = substitute(&space.text, &re, s, &mut caps) {
                            space.text = new;
                            replaced = true;
                            if s.print {
                                p.put(&space.bytes(), ends, true);
                            }
                            if let Some(k) = s.write {
                                self.write(k, p, &space.bytes(), ends, true)?;
                            }
                        }
                    }
                    Op::Translate(map) => space.text = space.text.chars().map(|c| *map.get(&c).unwrap_or(&c)).collect(),
                    Op::Append(text) => later.extend(text.clone().map(Later::Text)),
                    Op::Insert(text) => {
                        if let Some(text) = text {
                            p.put(text.as_bytes(), ends, false);
                        }
                    }
                    Op::Change(text) => {
                        // a range is replaced by one copy of the text, at its end
                        if let Some(text) = text.as_ref().filter(|_| cmd.a2.is_none() || !cmd.in_range) {
                            p.put(text.as_bytes(), ends, false);
                        }
                        autoprint = false;
                        break;
                    }
                    Op::Delete => {
                        autoprint = false;
                        break;
                    }
                    Op::DeleteFirst => {
                        autoprint = false;
                        if let Some(k) = space.text.find(by) {
                            space.text.drain(..=k);
                            again = true;
                        }
                        break;
                    }
                    Op::Print => p.put(&space.bytes(), ends, true),
                    Op::PrintFirst => match space.text.find(by) {
                        Some(k) => p.put(&regex::bytes(&space.text[..k], space.enc), ends, false),
                        None => p.put(&space.bytes(), ends, true),
                    },
                    Op::List(width) => {
                        for l in list(&space, width.unwrap_or(self.width)) {
                            p.put(&l, ends, false);
                        }
                    }
                    Op::Quit(print, code) => {
                        if !print {
                            autoprint = false;
                            later.clear();
                        }
                        // q ends the line it leaves on
                        ended = *print;
                        quit = Some(*code);
                        break;
                    }
                    Op::LineNumber => p.put(line.to_string().as_bytes(), ends, false),
                    Op::FileName => p.put(file.as_bytes(), ends, false),
                    Op::Next | Op::NextAppend => {
                        let append = matches!(cmd.op, Op::NextAppend);
                        // nothing more to read: what there is gets printed, and that was it
                        if feed.is_last() {
                            break;
                        }
                        if !append && autoprint {
                            p.put(&space.bytes(), ends, true);
                        }
                        self.dump(&mut later, p, ends)?;
                        let Some(rec) = feed.next() else { break };
                        if append {
                            space.join(by, &rec.piece);
                        } else {
                            space = rec.piece;
                        }
                        (ends, file) = (rec.ends, rec.file);
                        line += 1;
                        replaced = false;
                    }
                    Op::Hold => (self.hold, self.hold_open) = (space.clone(), ends.open),
                    Op::HoldAppend => {
                        self.hold.join(by, &space);
                        self.hold_open = ends.open;
                    }
                    Op::Get => (space, ends.open) = (self.hold.clone(), self.hold_open),
                    Op::GetAppend => {
                        space.join(by, &self.hold);
                        ends.open = self.hold_open;
                    }
                    Op::Exchange => {
                        std::mem::swap(&mut space, &mut self.hold);
                        std::mem::swap(&mut ends.open, &mut self.hold_open);
                    }
                    Op::Zap => space = Piece::default(),
                    Op::Read(name, false) => later.push(Later::File(name.clone())),
                    Op::Read(name, true) => {
                        let name = name.clone();
                        self.dump(&mut vec![Later::File(name)], p, ends)?;
                    }
                    Op::ReadLine(name) => {
                        let name = name.clone();
                        self.flush()?;
                        let open = || Source::open(if name == "/dev/stdin" { "-" } else { &name }, true).ok();
                        let src = self.reads.entry(name.clone()).or_insert_with(open);
                        later.extend(src.as_mut().and_then(|s| self.cut.line(s)).map(|l| Later::Line([l.body, l.eol].concat())));
                    }
                    Op::Write(k, first) => {
                        let (k, cut) = (*k, if *first { space.text.find(by) } else { None });
                        let text = regex::bytes(&space.text[..cut.unwrap_or(space.text.len())], space.enc);
                        self.write(k, p, &text, ends, cut.is_none())?;
                    }
                    Op::Block(_) => {}
                    Op::Branch(to) => pc = *to,
                    Op::BranchIf(to) => {
                        if std::mem::take(&mut replaced) {
                            pc = *to;
                        }
                    }
                    Op::BranchIfNot(to) => {
                        if !std::mem::take(&mut replaced) {
                            pc = *to;
                        }
                    }
                }
                if interrupted() {
                    return Ok(End::Stopped);
                }
            }
            if let Some(why) = regex::gave_up() {
                return Ok(End::Failed(format!("{file}: line {line}: {why}"), 2));
            }
            if interrupted() {
                return Ok(End::Stopped);
            }
            if autoprint {
                p.put(&space.bytes(), ends, true);
            }
            if !again {
                self.dump(&mut later, p, ends)?;
            }
            if ended {
                p.settle();
            }
            let idle = feed.idle();
            if idle {
                self.flush()?;
            }
            if !sink(p, idle) {
                return Ok(End::Stopped);
            }
            if quit.is_some() {
                return Ok(End::Done(quit));
            }
        }
        Ok(End::Done(None))
    }
}

/// What is needed to write a file again in the encoding it had.
struct Form {
    mark: &'static [u8],
    utf16: bool,
}

impl Form {
    fn read(raw: &[u8]) -> Res<(Form, Vec<u8>)> {
        if let Some(rest) = raw.strip_prefix(b"\xEF\xBB\xBF") {
            return Ok((Form { mark: b"\xEF\xBB\xBF", utf16: false }, rest.to_vec()));
        }
        let Some(rest) = raw.strip_prefix(b"\xFF\xFE") else { return Ok((Form { mark: b"", utf16: false }, raw.to_vec())) };
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        match String::from_utf16(&units) {
            Ok(s) if rest.len() % 2 == 0 => Ok((Form { mark: b"\xFF\xFE", utf16: true }, s.into_bytes())),
            _ => no("not valid UTF-16"),
        }
    }

    fn write(&self, text: &[u8]) -> Vec<u8> {
        let mut out = self.mark.to_vec();
        if self.utf16 {
            out.extend(String::from_utf8_lossy(text).encode_utf16().flat_map(u16::to_le_bytes));
        } else {
            out.extend_from_slice(text);
        }
        out
    }
}

/// Where the copy of `name` goes: the suffix added to it, or the `*`s of the suffix replaced by the name.
fn backup_name(name: &str, suffix: &str) -> String {
    if !suffix.contains('*') {
        return format!("{name}{suffix}");
    }
    let base = base_name(name);
    let new = suffix.replace('*', base);
    if new.contains(['/', '\\']) {
        to_windows(&new)
    } else {
        format!("{}{new}", &name[..name.len() - base.len()])
    }
}

pub fn sed(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // --follow-symlinks: a link stays a link in any case, and the file it points to is the one that changes
    let known = "n E r s u z b quiet silent regexp-extended separate unbuffered null-data zero-terminated binary sandbox follow-symlinks";
    let valued = ["e", "f", "expression", "file", "i?", "in-place?", "l", "line-length"];
    let o = options!(cmd, tail, &valued, Numbers::Flags, known);
    let cut = Cut { nul: o.any(&["z", "null-data", "zero-terminated"]), cr: o.any(&["b", "binary"]) };
    let mut script =
        Script { extended: o.any(&["E", "r", "regexp-extended"]), nul: cut.nul, sandbox: o.has("sandbox"), ..Script::default() };
    for (name, value) in &o.flags {
        let value = value.as_deref().unwrap_or("");
        match name.as_str() {
            "e" | "expression" => script.add(value, None),
            "f" | "file" => match text_of(&if value == "-" { value.to_string() } else { to_windows(value) }) {
                Ok(d) => {
                    // with its last newline: after `a\` that is an empty line of text
                    script.add(&decode(&d).replace("\r\n", "\n"), Some(value.to_string()));
                }
                Err(e) => {
                    fail(cmd, &format!("couldn't open file {e}"));
                    return 4;
                }
            },
            _ => {}
        }
    }
    let mut args = o.args.clone();
    if script.parts.is_empty() {
        if args.is_empty() {
            io::errln("Usage: sed [OPTION]... {script-only-if-no-other-script} [input-file]...");
            return 1;
        }
        script.add(&args.remove(0).text, None);
    }
    let width = match o.val(&["l", "line-length"]).map(count) {
        None => 70,
        Some(Some(n)) => n,
        Some(None) => return fail(cmd, "invalid line length"),
    };
    let prog = match script.parse() {
        Ok(p) => p,
        Err(e) => return fail(cmd, &script.place(&e)).max(script.code),
    };
    let suffix = o.val(&["i", "in-place"]).or(o.any(&["i", "in-place"]).then_some(""));
    let mut files = operands(&args);
    if suffix.is_some() && files.is_empty() {
        fail(cmd, "no input files");
        return 4;
    }
    let mut outs = Vec::new();
    for name in std::mem::take(&mut script.outs) {
        let to = match name.as_str() {
            "/dev/stdout" if suffix.is_none() => Target::Main,
            "/dev/stdout" => Target::Stdout,
            "/dev/stderr" => Target::Stderr,
            _ => match create(&name, false) {
                Ok(h) => Target::File(name, h),
                Err(e) => {
                    fail(cmd, &format!("couldn't open file {e}"));
                    return 4;
                }
            },
        };
        outs.push(Sink { to, p: Printer::default() });
    }
    let quiet = script.quiet || o.any(&["n", "quiet", "silent"]);
    let mut sed =
        Sed { prog, quiet, cut, width, hold: Piece::default(), hold_open: false, last: Last::default(), outs, reads: HashMap::new() };
    sed.reset();
    let mut code = 0;
    if let Some(suffix) = suffix {
        for f in files {
            match edit(&mut sed, cmd, &f, suffix) {
                Ok(None) => {}
                Ok(Some(q)) => {
                    code = if q == 0 { code } else { q };
                    break;
                }
                Err(e) => {
                    if !e.what.is_empty() {
                        fail(cmd, &e.what);
                    }
                    code = e.code;
                    if e.stop {
                        break;
                    }
                }
            }
        }
    } else {
        if files.is_empty() {
            files.push("-".to_string());
        }
        let mut out = Out::new();
        let unbuffered = o.any(&["u", "unbuffered"]);
        // -s: each file is a text of its own, with its own line numbers and its own last line
        let mut feed = Feed::new(cmd, files, cut, o.any(&["s", "separate"]));
        let mut p = Printer::default();
        let end = sed.run(&mut feed, &mut p, &mut |p, idle| {
            out.bytes(&p.buf);
            p.buf.clear();
            if idle || unbuffered {
                out.flush();
            }
            !out.stop()
        });
        code = match end {
            End::Done(Some(q)) if q != 0 => q,
            End::Stopped if interrupted() => 130,
            End::Done(_) | End::Stopped => feed.code,
            End::Failed(e, code) => {
                // what the line had printed before it went wrong
                out.bytes(&p.buf);
                out.fail(cmd, &e);
                code
            }
        };
    }
    if let Err(e) = sed.flush() {
        fail(cmd, &e);
        code = 4;
    }
    code
}

/// Why a file was not edited.
struct Trouble {
    what: String,
    code: i32,
    /// leave the files after it alone too
    stop: bool,
}

/// Edit one file where it is. It changes as a whole or not at all; the result is the code of a q.
fn edit(sed: &mut Sed, cmd: &str, name: &str, suffix: &str) -> Result<Option<i32>, Trouble> {
    let trouble = |what: String, code: i32, stop: bool| Err(Trouble { what, code, stop });
    if is_dir(name) {
        return trouble(format!("couldn't edit {name}: not a regular file"), 4, true);
    }
    let raw = match if name == "-" { Err(format!("-: {}", os_error(ERROR_FILE_NOT_FOUND))) } else { slurp(name) } {
        Ok(raw) => raw,
        Err(e) => return trouble(format!("can't read {e}"), 2, false),
    };
    let (form, text) = match Form::read(&raw) {
        Ok(read) => read,
        Err(e) => return trouble(format!("couldn't edit {name}: {e}"), 4, false),
    };
    sed.reset();
    let mut p = Printer::default();
    let quit = match sed.run(&mut Feed::held(cmd, name, text, sed.cut), &mut p, &mut |_, _| true) {
        End::Done(q) => q,
        End::Stopped => return trouble(String::new(), 130, true),
        End::Failed(e, code) => return trouble(e, code, true),
    };
    if !suffix.is_empty() {
        let backup = backup_name(name, suffix);
        // -i'*' names the file itself: no copy then
        if !backup.eq_ignore_ascii_case(name) && unsafe { CopyFileW(w(name).as_ptr(), w(&backup).as_ptr(), 0) } == 0 {
            return trouble(format!("couldn't copy {name} to {backup}: {}", os_error(last_error())), 4, true);
        }
    }
    let new = form.write(&p.buf);
    if new != raw {
        if let Err(e) = replace_file(name, &new) {
            return trouble(format!("couldn't write {e}"), 4, true);
        }
    }
    Ok(quit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(script: &str, extended: bool) -> Res<(Vec<Cmd>, Script)> {
        let mut s = Script { extended, ..Script::default() };
        s.add(script, None);
        s.parse().map_err(|e| s.place(&e)).map(|p| (p, s))
    }

    fn sed_of(script: &str, quiet: bool, extended: bool, cut: Cut) -> Sed {
        let (prog, s) = read(script, extended).unwrap_or_else(|e| panic!("{script}: {e}"));
        let mut sed = Sed {
            prog,
            quiet: quiet || s.quiet,
            cut,
            width: 70,
            hold: Piece::default(),
            hold_open: false,
            last: Last::default(),
            outs: Vec::new(),
            reads: HashMap::new(),
        };
        sed.reset();
        sed
    }

    /// Run a script over text, the way `sed script` would.
    fn run(script: &str, quiet: bool, extended: bool, input: &str) -> String {
        let mut p = Printer::default();
        let mut feed = Feed::held("sed", "name", input.as_bytes().to_vec(), Cut::default());
        sed_of(script, quiet, extended, Cut::default()).run(&mut feed, &mut p, &mut |_, _| true);
        String::from_utf8(p.buf).unwrap()
    }

    fn s(script: &str, input: &str) -> String {
        run(script, false, false, input)
    }

    fn n(script: &str, input: &str) -> String {
        run(script, true, false, input)
    }

    fn e(script: &str, input: &str) -> String {
        run(script, false, true, input)
    }

    const TEXT: &str = "one\ntwo\nthree\nfour\n";

    #[test]
    fn substitution() {
        assert_eq!(e("s/x*/-/g", "abc\n"), "-a-b-c-\n");
        assert_eq!(e("s/a*/x/g", "baaac\n"), "xbxcx\n");
        assert_eq!(s("s/a/b/2", "a a a\n"), "a b a\n");
        assert_eq!(s("s/a/b/2g", "a a a\n"), "a b b\n");
        assert_eq!(s("s/z/b/g", "abc\n"), "abc\n");
        assert_eq!(e("s/(b)(c)?/[\\2\\1&]/", "abd\n"), "a[bb]d\n");
        assert_eq!(s("s/b/\\n/", "abc\r\nb"), "a\r\nc\r\n\r\n");
        assert_eq!(s("s/b/\\x26\\t\\o101\\d066\\xc3\\xa9/", "b\n"), "&\tABé\n");
        assert_eq!(s("s&b&\\&&", "b\n"), "&\n");
        assert_eq!(s("s|a\\|b|X|", "a|b\n"), "X\n");
        assert_eq!(s("s/[/]/_/g", "a/b/\n"), "a_b_\n");
        assert_eq!(s("s/[\\]/_/", "a\\b\n"), "a_b\n");
        assert_eq!(e("s/([^,]*),(.*)/\\2,\\1/", "a,b\n"), "b,a\n");
    }

    #[test]
    fn case_of_letters() {
        assert_eq!(e("s/(.)(.)(.)/\\u\\1\\U\\2\\3\\Ex\\l\\1/", "abÀé\n"), "ABÀxaé\n");
        assert_eq!(e("s/.*/\\L\\u&/", "hELLO World\n"), "Hello world\n");
        assert_eq!(e("s/(x)?(.*)/\\u\\1\\2/", "abc\n"), "Abc\n");
        assert_eq!(e("s/\\w+/\\u&/g", "one two\n"), "One Two\n");
    }

    #[test]
    fn scripts() {
        assert_eq!(s("s/o/0/g", TEXT), "0ne\ntw0\nthree\nf0ur\n");
        assert_eq!(n("2,3p", TEXT), "two\nthree\n");
        assert_eq!(n("$p", TEXT), "four\n");
        assert_eq!(s("/two/,/four/d", TEXT), "one\n");
        assert_eq!(s("2q", TEXT), "one\ntwo\n");
        assert_eq!(s("1!d", TEXT), "one\n");
        assert_eq!(n("/t/{s/t/T/;p}", TEXT), "Two\nThree\n");
        assert_eq!(s("2a added", TEXT), "one\ntwo\nadded\nthree\nfour\n");
        assert_eq!(s("2i\\\nbefore", TEXT), "one\nbefore\ntwo\nthree\nfour\n");
        assert_eq!(s("2,3c gone", TEXT), "one\ngone\nfour\n");
        assert_eq!(s("y/aeiou/AEIOU/", "queue\n"), "qUEUE\n");
        assert_eq!(n("=", "a\nb\n"), "1\n2\n");
        assert_eq!(s("N;s/\\n/+/", TEXT), "one+two\nthree+four\n");
        assert_eq!(s(":a;N;$!ba;s/\\n/,/g", TEXT), "one,two,three,four\n");
        assert_eq!(s("1!G;h;$!d", TEXT), "four\nthree\ntwo\none\n");
        assert_eq!(s("$!N;P;D", "a\r\nb\r\nc"), "a\r\nb\r\nc");
        assert_eq!(s("N;N;s/x/y/", "a\r\nb\r\nc\r\n"), "a\r\nb\r\nc\r\n");
        assert_eq!(s("a x\\ty", "1"), "1\r\nx\ty\r\n");
        assert_eq!(n("l", "a\tb\\é\n"), "a\\tb\\\\\\303\\251$\n");
        assert_eq!(n("l 4", "abcdef\n"), "abc\\\ndef$\n");
        assert_eq!(n("F;Q", "x\n"), "name\n");
        assert_eq!(s("#n\np", "x\n"), "x\n");
        assert_eq!(s("s/a/z/;n;t;s/$/!/", "a\nb\n"), "z\nb!\n");
        assert_eq!(s("1{N;a X\nD}", "a\nb\nc\n"), "b\nX\nc\n");
    }

    #[test]
    fn addresses() {
        assert_eq!(s("0,/one/d", "one\none\n"), "one\n");
        assert_eq!(s("1,/one/d", "one\none\n"), "");
        assert_eq!(n("2,~2p", "1\n2\n3\n4\n5\n"), "2\n3\n4\n");
        assert_eq!(n("2,~0p;4,2p", "1\n2\n3\n4\n5\n"), "2\n4\n");
        // a range by numbers begins where the script first looks, and a line past its end is not in it
        assert_eq!(n("N;N;2,4p", "1\n2\n3\n4\n5\n6\n7\n"), "1\n2\n3\n");
        assert_eq!(n("n;n;2,+1p", "1\n2\n3\n4\n5\n6\n7\n8\n9\n"), "3\n6\n");
        assert_eq!(n("1,~2p", "1\n2\n3\n"), "1\n2\n");
        assert_eq!(n("2,+1p", "1\n2\n3\n4\n"), "2\n3\n");
        assert_eq!(n("0~2p", "1\n2\n3\n4\n"), "2\n4\n");
        assert_eq!(n("3,1p", "1\n2\n3\n4\n"), "3\n");
        assert_eq!(n("/ONE/I,/t/{//!p}", "one\nx\ntwo\n"), "x\n");
        // the empty pattern is the one that was used last, not the one written last
        assert_eq!(s("/one/s//1/;/two/s//2/", TEXT), "1\n2\nthree\nfour\n");
        assert_eq!(s("s/^b/X/M;N;s/^t/T/Mg", "one\ntwo\n"), "one\nTwo\n");
    }

    /// What is wrong is said before anything is done.
    #[test]
    fn errors() {
        for (script, what) in [
            ("s/a/b/d", "-e expression #1, char 7: unknown option to `s'"),
            ("s/home/dir/config/", "-e expression #1, char 12: unknown option to `s'"),
            ("pp", "-e expression #1, char 2: extra characters after command"),
            ("{p}p", "-e expression #1, char 4: extra characters after command"),
            ("{p", "-e expression #1, char 0: unmatched `{'"),
            ("p}", "-e expression #1, char 2: unexpected `}'"),
            ("k", "-e expression #1, char 1: unknown command: `k'"),
            ("1", "-e expression #1, char 1: missing command"),
            ("0p", "-e expression #1, char 2: invalid usage of line address 0"),
            ("s/a", "-e expression #1, char 3: unterminated `s' command"),
            ("s/a/\\1/", "-e expression #1, char 7: invalid reference \\1 on `s' command's RHS"),
            ("bz", "can't find label for jump to `z'"),
        ] {
            assert_eq!(read(script, false).err().as_deref(), Some(what), "{script}");
        }
        for script in [
            "1,p",
            ",p",
            "1!!p",
            "+1p",
            "1,2q",
            "1:a",
            ":",
            "1}",
            "y/ab/c/",
            "s/a/b/gg",
            "s/a/b/pp",
            "s/a/b/0",
            "s/a/b/e",
            "e ls",
            "r",
            "2i",
            "//Ip",
            "s/a/b\nc/",
            "1#x",
            "/x",
        ] {
            assert!(read(script, false).is_err(), "{script}");
        }
    }

    #[test]
    fn other_lines() {
        let nul = Cut { nul: true, cr: false };
        let mut p = Printer::default();
        sed_of("s/^./x/;$!N;l;P;D", false, false, nul)
            .run(&mut Feed::held("sed", "x", b"ab\nc\0d".to_vec(), nul), &mut p, &mut |_, _| true);
        assert_eq!(p.buf, b"xb\\nc\\000d$\0xb\nc\0x$\0x");
    }

    fn folder() -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cmdrs-sed-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Editing in place: the encoding, the byte-order mark and the lines that did not change stay.
    #[test]
    fn in_place() {
        let dir = folder();
        let file = dir.join("f");
        let name = file.to_string_lossy().into_owned();
        let wide = |s: &str| -> Vec<u8> { [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect() };
        for (script, before, after) in [
            ("s/b/B/", b"\xEF\xBB\xBFa\r\nb\r\n".to_vec(), b"\xEF\xBB\xBFa\r\nB\r\n".to_vec()),
            ("s/^a/A/", b"\xEF\xBB\xBFa\n".to_vec(), b"\xEF\xBB\xBFA\n".to_vec()),
            ("s/é/e/", wide("é\r\n中"), wide("e\r\n中")),
            ("s/b/B/", b"\xe9\xff\x81\nb\xe9\xff\x81".to_vec(), b"\xe9\xff\x81\nB\xe9\xff\x81".to_vec()),
            ("N;s/b/B/", b"\xe9\r\n\xc3\xa9b\r\n".to_vec(), b"\xe9\r\n\xc3\xa9B\r\n".to_vec()),
            ("2q", b"a\nb\nc\n".to_vec(), b"a\nb\n".to_vec()),
        ] {
            std::fs::write(&file, &before).unwrap();
            assert!(edit(&mut sed_of(script, false, false, Cut::default()), "sed", &name, "").is_ok());
            assert_eq!(std::fs::read(&file).unwrap(), after, "{script}");
        }
        // a run that fails half-way leaves the file alone
        std::fs::write(&file, "a\nb\n").unwrap();
        let got = edit(&mut sed_of("s/a/x/;/b/s//\\1/", false, false, Cut::default()), "sed", &name, "");
        assert!(got.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"a\nb\n");
        assert!(edit(&mut sed_of("s/a/x/", false, false, Cut::default()), "sed", &name, "old_*.bak").is_ok());
        assert_eq!(std::fs::read(dir.join("old_f.bak")).unwrap(), b"a\nb\n");
        assert_eq!(backup_name("d\\f", "*~"), "d\\f~");
        assert_eq!(backup_name("d\\f", "b/*"), "b\\f");
        let _ = std::fs::remove_dir_all(dir);
    }
}
