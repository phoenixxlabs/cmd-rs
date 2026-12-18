//! Perl's syntax (`grep -P`), read into the tree `parse.rs` describes. What the engine cannot do (recursion,
//! conditions, Unicode properties) is refused by name: a pattern must never quietly mean something else.

use super::parse::*;
use std::rc::Rc;

const MOST: u32 = 65535;

#[derive(Clone, Copy)]
struct Flags {
    fold: bool,
    dot_all: bool,
    multi: bool,
    /// blanks and `# comments` in the pattern are only there to make it readable
    spaced: bool,
}

pub struct Parser {
    c: Vec<char>,
    i: usize,
    f: Flags,
    pub groups: usize,
    names: Vec<(String, usize)>,
    /// how many groups the whole pattern has, for telling `\12` the group from `\12` the character
    total: usize,
    /// the highest group referred to: a pattern may speak of a group further on
    highest: usize,
    nest: usize,
    /// the stack when reading began, and where it ends: see `cramped`
    top: usize,
    low: usize,
}

type Res<T> = Result<T, String>;

fn no<T>(msg: &str) -> Res<T> {
    Err(msg.to_string())
}

fn refused<T>(what: &str) -> Res<T> {
    Err(format!("{what} is not supported in -P patterns here"))
}

const HORIZONTAL: [(char, char); 9] = [
    ('\t', '\t'),
    (' ', ' '),
    ('\u{a0}', '\u{a0}'),
    ('\u{1680}', '\u{1680}'),
    ('\u{180e}', '\u{180e}'),
    ('\u{2000}', '\u{200a}'),
    ('\u{202f}', '\u{202f}'),
    ('\u{205f}', '\u{205f}'),
    ('\u{3000}', '\u{3000}'),
];
const VERTICAL: [(char, char); 3] = [('\n', '\r'), ('\u{85}', '\u{85}'), ('\u{2028}', '\u{2029}')];

/// `\h` and `\v`, which are lists of characters rather than kinds.
fn blanks(e: char) -> Option<Set> {
    let ranges = match e.to_ascii_lowercase() {
        'h' => HORIZONTAL.to_vec(),
        'v' => VERTICAL.to_vec(),
        _ => return None,
    };
    Some(Set { ranges, negated: e.is_ascii_uppercase(), ascii: true, ..Set::default() })
}

/// How many characters a pattern takes, when that is always the same number.
fn length(n: &Node) -> Option<usize> {
    match n {
        Node::Char(..) | Node::Any(_) | Node::Set(_) => Some(1),
        Node::At(_) | Node::Keep | Node::Around { .. } => Some(0),
        Node::Group(n, _) | Node::Atomic(n) => length(n),
        Node::Cat(v) => v.iter().map(length).sum(),
        Node::Alt(v) => {
            let first = length(v.first()?)?;
            v.iter().all(|b| length(b) == Some(first)).then_some(first)
        }
        Node::Repeat(n, min, max, _) => (min == max).then(|| length(n))?.map(|l| l.saturating_mul(*min as usize)),
        Node::Backref(..) => None,
    }
}

impl Parser {
    pub fn new(pattern: &str, fold: bool) -> Parser {
        let mut p = Parser {
            c: pattern.chars().collect(),
            i: 0,
            f: Flags { fold, dot_all: false, multi: false, spaced: false },
            groups: 0,
            names: Vec::new(),
            total: 0,
            highest: 0,
            nest: 0,
            top: super::stack_here(),
            low: 0,
        };
        p.total = p.count_groups();
        p
    }

    fn count_groups(&self) -> usize {
        let (mut n, mut i, mut bracket) = (0, 0, false);
        while i < self.c.len() {
            match self.c[i] {
                '\\' => i += 1,
                '[' if !bracket => {
                    bracket = true;
                    // a ] straight after [ or [^ is a member
                    if self.c.get(i + 1) == Some(&'^') {
                        i += 1;
                    }
                    if self.c.get(i + 1) == Some(&']') {
                        i += 1;
                    }
                }
                ']' => bracket = false,
                '(' if !bracket => {
                    let named = match (self.c.get(i + 2), self.c.get(i + 3)) {
                        (Some('P'), Some('<')) | (Some('\''), _) => true,
                        (Some('<'), Some(c)) => !matches!(c, '=' | '!'),
                        _ => false,
                    };
                    n += usize::from(self.c.get(i + 1) != Some(&'?') || named);
                }
                _ => {}
            }
            i += 1;
        }
        n
    }

    pub fn parse(&mut self) -> Res<Node> {
        if self.c.starts_with(&['(', '*']) {
            return refused("(*...)");
        }
        let (node, _) = self.alt()?;
        if self.i < self.c.len() {
            return no("unmatched parentheses");
        }
        if self.highest > self.groups {
            return no("reference to non-existent subpattern");
        }
        Ok(node)
    }

    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn eat(&mut self, text: &str) -> bool {
        let n = text.chars().count();
        let hit = self.c[self.i.min(self.c.len())..].iter().take(n).copied().eq(text.chars());
        if hit {
            self.i += n;
        }
        hit
    }

    /// Blanks and comments, where they do not count.
    fn skip(&mut self) {
        while self.f.spaced {
            match self.peek() {
                Some(c) if c.is_ascii_whitespace() || c == '\x0b' => self.i += 1,
                Some('#') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                _ => return,
            }
        }
    }

    fn alt(&mut self) -> Res<(Node, usize)> {
        let (first, mut depth) = self.cat()?;
        if self.peek() != Some('|') {
            return Ok((first, depth));
        }
        let mut branches = vec![first];
        while self.eat("|") {
            let (b, d) = self.cat()?;
            branches.push(b);
            depth = depth.max(d);
        }
        Ok((Node::Alt(branches), depth + 1))
    }

    fn cat(&mut self) -> Res<(Node, usize)> {
        let mut items = Vec::new();
        let mut depth = 0;
        loop {
            self.skip();
            let Some(c) = self.peek() else { break };
            if c == '|' || c == ')' {
                break;
            }
            let (atom, d, repeats) = self.atom()?;
            let (node, d) = self.quantified(atom, d, repeats)?;
            depth = depth.max(d);
            if depth > DEPTH {
                return no(TOO_BIG);
            }
            items.push(node);
        }
        Ok((Node::Cat(items), depth + 1))
    }

    /// `{m}`, `{m,}` or `{m,n}`; anything else leaves the brace an ordinary character.
    fn braces(&mut self) -> Res<Option<(u32, u32)>> {
        let Some(close) = self.c[self.i..].iter().position(|&c| c == '}') else { return Ok(None) };
        let inside: String = self.c[self.i + 1..self.i + close].iter().collect();
        let (a, b) = match inside.split_once(',') {
            Some((a, b)) => (a, Some(b)),
            None => (&inside[..], None),
        };
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if a.is_empty() || !digits(a) || !digits(b.unwrap_or("")) {
            return Ok(None);
        }
        let number = |s: &str| s.parse::<u32>().ok().filter(|n| *n <= MOST).ok_or("number too big in {} quantifier".to_string());
        let min = number(a)?;
        let max = match b {
            None => min,
            Some("") => u32::MAX,
            Some(b) => number(b)?,
        };
        if max < min {
            return no("numbers out of order in {} quantifier");
        }
        self.i += close + 1;
        Ok(Some((min, max)))
    }

    /// How often the atom comes. `repeats`: it is something that can be repeated at all.
    fn quantified(&mut self, atom: Node, depth: usize, repeats: bool) -> Res<(Node, usize)> {
        let (mut node, mut depth, mut repeats) = (atom, depth, repeats);
        loop {
            self.skip();
            let (min, max) = match self.peek() {
                Some('*') => (0, u32::MAX),
                Some('+') => (1, u32::MAX),
                Some('?') => (0, 1),
                Some('{') => match self.braces()? {
                    Some(r) => {
                        self.i -= 1; // the shared step below
                        r
                    }
                    None => return Ok((node, depth)),
                },
                _ => return Ok((node, depth)),
            };
            if !repeats {
                return no("nothing to repeat");
            }
            self.i += 1;
            let lazy = self.eat("?");
            let possessive = !lazy && self.eat("+");
            node = Node::Repeat(Box::new(node), min, max, !lazy);
            depth += 1;
            if possessive {
                node = Node::Atomic(Box::new(node));
                depth += 1;
            }
            repeats = false;
        }
    }

    fn set(&self, set: Set) -> Node {
        Node::Set(Rc::new(set.finish(false)))
    }

    /// One atom, how deep it is, and whether it can be repeated.
    fn atom(&mut self) -> Res<(Node, usize, bool)> {
        let c = self.c[self.i];
        self.i += 1;
        let f = self.f;
        let node = match c {
            '(' => return self.bracketed(),
            '[' => {
                let set = self.class()?;
                self.set(set)
            }
            '.' => Node::Any(f.dot_all),
            '^' => return Ok((Node::At(if f.multi { At::LineStart } else { At::Start }), 1, false)),
            '$' => return Ok((Node::At(if f.multi { At::LineEnd } else { At::End }), 1, false)),
            '*' | '+' | '?' => return no("nothing to repeat"),
            '\\' => return self.escape(),
            c => Node::Char(c, f.fold),
        };
        Ok((node, 1, true))
    }

    fn escape(&mut self) -> Res<(Node, usize, bool)> {
        let Some(e) = self.peek() else { return no("\\ at end of pattern") };
        let at = |a: At| Ok((Node::At(a), 1, false));
        self.i += 1;
        match e {
            'b' => return at(At::Word),
            'B' => return at(At::NotWord),
            'A' => return at(At::Start),
            'z' | 'Z' => return at(At::End),
            'K' => return Ok((Node::Keep, 1, false)),
            'E' => return Ok((Node::empty(), 1, false)),
            'Q' => {
                let end = (self.i..self.c.len()).find(|&k| self.c[k] == '\\' && self.c.get(k + 1) == Some(&'E')).unwrap_or(self.c.len());
                let mut items: Vec<Node> = self.c[self.i..end].iter().map(|&c| Node::Char(c, self.f.fold)).collect();
                self.i = (end + 2).min(self.c.len());
                // a quantifier after the \E is for the last character only
                let Some(last) = items.pop() else { return Ok((Node::empty(), 1, false)) };
                let (last, depth) = self.quantified(last, 1, true)?;
                items.push(last);
                return Ok((Node::Cat(items), depth + 1, false));
            }
            'R' => {
                let pair = Node::Cat(vec![Node::Char('\r', false), Node::Char('\n', false)]);
                let one = self.set(blanks('v').unwrap_or_default());
                return Ok((Node::Atomic(Box::new(Node::Alt(vec![pair, one]))), 4, true));
            }
            'N' => {
                if self.peek() == Some('{') {
                    return refused("\\N{...}");
                }
                return Ok((Node::Any(false), 1, true));
            }
            'g' | 'k' => return Ok((self.reference(e)?, 1, true)),
            '1'..='9' => {
                let n = self.c[self.i - 1..].iter().take_while(|c| c.is_ascii_digit()).count();
                let v = self.c[self.i - 1..self.i - 1 + n].iter().fold(0usize, |v, c| (v * 10 + *c as usize - '0' as usize).min(99_999));
                if v < 10 || v <= self.total {
                    self.i += n - 1;
                    return Ok((self.back(v), 1, true));
                }
                if e > '7' {
                    return no("reference to non-existent subpattern");
                }
            }
            _ => {}
        }
        if let Some(set) = shorthand(e, true).or_else(|| blanks(e)) {
            return Ok((self.set(set), 1, true));
        }
        let c = self.code(e)?;
        Ok((Node::Char(c, self.f.fold), 1, true))
    }

    fn back(&mut self, n: usize) -> Node {
        self.highest = self.highest.max(n);
        Node::Backref(n, self.f.fold)
    }

    /// `\g1 \g{1} \g{-1} \g{name}` and `\k<name> \k'name' \k{name}`.
    fn reference(&mut self, e: char) -> Res<Node> {
        let close = match self.peek() {
            Some('{') => '}',
            Some('<') if e == 'k' => '>',
            Some('\'') if e == 'k' => '\'',
            Some('<' | '\'') => return refused("\\g<...> (a call of a group)"),
            _ => '\0',
        };
        let from = self.i + usize::from(close != '\0');
        let n = if close == '\0' {
            self.c[from..].iter().enumerate().take_while(|(k, c)| c.is_ascii_digit() || (*k == 0 && **c == '-')).count()
        } else {
            let Some(n) = self.c[from..].iter().position(|&c| c == close) else { return no("syntax error in subpattern name") };
            n
        };
        let name: String = self.c[from..from + n].iter().collect();
        self.i = from + n + usize::from(close != '\0');
        if e == 'g' {
            if let Ok(v) = name.parse::<i64>() {
                let v = if v < 0 { self.groups as i64 + 1 + v } else { v };
                return match usize::try_from(v) {
                    Ok(v) if v > 0 => Ok(self.back(v)),
                    _ => no("reference to non-existent subpattern"),
                };
            }
        }
        self.by_name(&name)
    }

    fn by_name(&mut self, name: &str) -> Res<Node> {
        match self.names.iter().find(|n| n.0 == name) {
            Some(&(_, n)) => Ok(self.back(n)),
            None => no("reference to non-existent subpattern"),
        }
    }

    /// A character given by its code, or by a letter that has a meaning. `i` is past the letter.
    fn code(&mut self, e: char) -> Res<char> {
        let digits = |p: &mut Parser, most: usize, radix: u32| -> u32 {
            let n = p.c[p.i..].iter().take(most).take_while(|c| c.is_digit(radix)).count();
            let v = p.c[p.i..p.i + n].iter().fold(0u32, |v, c| v.saturating_mul(radix).saturating_add(c.to_digit(radix).unwrap_or(0)));
            p.i += n;
            v
        };
        let braced = |p: &mut Parser, radix: u32| -> Res<u32> {
            p.i += 1;
            let before = p.i;
            let v = digits(p, 12, radix);
            if p.i == before || !p.eat("}") {
                return no("malformed number in \\x{} or \\o{}");
            }
            Ok(v)
        };
        let v = match e {
            'a' => 7,
            'e' => 27,
            'f' => 12,
            'n' => 10,
            'r' => 13,
            't' => 9,
            'x' if self.peek() == Some('{') => braced(self, 16)?,
            'x' => digits(self, 2, 16),
            'o' if self.peek() == Some('{') => braced(self, 8)?,
            '0'..='7' => {
                self.i -= 1;
                digits(self, 3, 8)
            }
            'c' => {
                let Some(c) = self.peek().filter(char::is_ascii) else { return no("\\c at end of pattern") };
                self.i += 1;
                c.to_ascii_uppercase() as u32 ^ 64
            }
            c if c.is_ascii_alphanumeric() => return refused(&format!("\\{c}")),
            c => c as u32,
        };
        char::from_u32(v).ok_or("character value in \\x{} or \\o{} is too large".to_string())
    }

    fn class(&mut self) -> Res<Set> {
        let missing = || no("missing terminating ] for character class");
        let mut set = Set { fold: self.f.fold, ascii: true, ..Set::default() };
        set.negated = self.eat("^");
        let mut first = true;
        loop {
            let Some(c) = self.peek() else { return missing() };
            if c == ']' && !first {
                self.i += 1;
                return Ok(set);
            }
            first = false;
            let lo = self.member(&mut set)?;
            let range = self.peek() == Some('-') && self.c.get(self.i + 1).is_some_and(|c| *c != ']');
            let Some(lo) = lo else { continue };
            if !range {
                set.ranges.push((lo, lo));
                continue;
            }
            self.i += 1;
            let Some(hi) = self.member(&mut set)? else { return no("invalid range in character class") };
            if hi < lo {
                return no("range out of order in character class");
            }
            set.ranges.push((lo, hi));
        }
    }

    /// One member of a class, None when it stands for several characters.
    fn member(&mut self, set: &mut Set) -> Res<Option<char>> {
        let Some(c) = self.peek() else { return no("missing terminating ] for character class") };
        self.i += 1;
        if c == '[' && matches!(self.peek(), Some(':' | '.' | '=')) {
            let sign = self.c[self.i];
            let end = (self.i + 1..self.c.len().saturating_sub(1)).find(|&k| self.c[k] == sign && self.c[k + 1] == ']');
            let name: String = end.map_or(String::new(), |end| self.c[self.i + 1..end].iter().collect());
            let (word, not) = name.strip_prefix('^').map_or((&name[..], false), |n| (n, true));
            // without its end, or with something else in between, it is no class but a bracket
            if let Some(end) = end.filter(|_| !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphabetic())) {
                if sign != ':' {
                    return no("POSIX collating elements are not supported");
                }
                self.i = end + 2;
                if word == "ascii" {
                    set.ranges.push(if not { ('\u{80}', char::MAX) } else { ('\0', '\x7f') });
                    return Ok(None);
                }
                let Some(k) = kind(word) else { return no("unknown POSIX class name") };
                *(if not { &mut set.nots } else { &mut set.kinds }) |= k;
                return Ok(None);
            }
        }
        if c != '\\' {
            return Ok(Some(c));
        }
        let Some(e) = self.peek() else { return no("\\ at end of pattern") };
        self.i += 1;
        if let Some(s) = shorthand(e, true) {
            *(if s.negated { &mut set.nots } else { &mut set.kinds }) |= s.kinds;
            return Ok(None);
        }
        if let Some(s) = blanks(e) {
            if !s.negated {
                set.ranges.extend(s.ranges);
                return Ok(None);
            }
            let mut from = 0u32;
            for (lo, hi) in s.ranges {
                if lo as u32 > from {
                    set.ranges.extend(char::from_u32(from).zip(char::from_u32(lo as u32 - 1)));
                }
                from = hi as u32 + 1;
            }
            set.ranges.extend(char::from_u32(from).map(|c| (c, char::MAX)));
            return Ok(None);
        }
        match e {
            'b' => Ok(Some('\x08')),
            'E' | 'Q' | 'R' | 'X' | 'B' | 'N' => refused(&format!("\\{e} inside brackets")),
            e => self.code(e).map(Some),
        }
    }

    /// What begins with a bracket: a group, a look around, or a setting. `i` is past the `(`.
    fn bracketed(&mut self) -> Res<(Node, usize, bool)> {
        if self.nest * 3 > DEPTH || super::cramped(self.top, &mut self.low) {
            return no(TOO_BIG);
        }
        if self.peek() == Some('*') {
            return refused("(*...)");
        }
        if !self.eat("?") {
            self.groups += 1;
            let n = self.groups;
            let (inner, depth) = self.inside()?;
            return Ok((Node::Group(Box::new(inner), n), depth + 1, true));
        }
        if self.eat("#") {
            let Some(n) = self.c[self.i..].iter().position(|&c| c == ')') else { return no("missing ) after comment") };
            self.i += n + 1;
            return Ok((Node::empty(), 1, false));
        }
        for (sign, behind, negated) in [("=", false, false), ("!", false, true), ("<=", true, false), ("<!", true, true)] {
            if self.eat(sign) {
                let (inner, depth) = self.inside()?;
                return Ok((around(inner, behind, negated)?, depth + 3, true));
            }
        }
        if self.eat(">") {
            let (inner, depth) = self.inside()?;
            return Ok((Node::Atomic(Box::new(inner)), depth + 1, true));
        }
        if self.eat("P=") {
            let Some(n) = self.c[self.i..].iter().position(|&c| c == ')') else { return no("syntax error in subpattern name") };
            let name: String = self.c[self.i..self.i + n].iter().collect();
            self.i += n + 1;
            return Ok((self.by_name(&name)?, 1, true));
        }
        for (open, close) in [("P<", '>'), ("<", '>'), ("'", '\'')] {
            if self.eat(open) {
                let n = self.c[self.i..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').count();
                let name: String = self.c[self.i..self.i + n].iter().collect();
                self.i += n;
                if n == 0 || name.starts_with(|c: char| c.is_ascii_digit()) || self.peek() != Some(close) {
                    return no("syntax error in subpattern name");
                }
                if self.names.iter().any(|k| k.0 == name) {
                    return no("two named subpatterns have the same name");
                }
                self.i += 1;
                self.groups += 1;
                let g = self.groups;
                self.names.push((name, g));
                let (inner, depth) = self.inside()?;
                return Ok((Node::Group(Box::new(inner), g), depth + 1, true));
            }
        }
        match self.peek() {
            Some('R' | '0'..='9' | '+' | '&') | Some('P') => return refused("recursion"),
            Some('-') if self.c.get(self.i + 1).is_some_and(char::is_ascii_digit) => return refused("recursion"),
            Some('(') => return refused("a condition, (?(...)...),"),
            Some('|') => return refused("(?|...)"),
            Some('C') => return refused("(?C)"),
            _ => {}
        }
        // (?i) for the rest of this group, (?i:...) for a group of its own
        let outer = self.f;
        let mut on = true;
        loop {
            let Some(c) = self.peek() else { return no("unrecognized character after (? or (?-") };
            self.i += 1;
            match c {
                'i' => self.f.fold = on,
                's' => self.f.dot_all = on,
                'm' => self.f.multi = on,
                'x' => self.f.spaced = on,
                '-' if on => on = false,
                ')' => return Ok((Node::empty(), 1, false)),
                ':' => {
                    let inner = self.inside();
                    self.f = outer;
                    let (inner, depth) = inner?;
                    return Ok((inner, depth, true));
                }
                'J' | 'U' | 'X' => return refused(&format!("(?{c})")),
                _ => return no("unrecognized character after (? or (?-"),
            }
        }
    }

    /// The inside of a bracket and its end. Settings made inside stay inside.
    fn inside(&mut self) -> Res<(Node, usize)> {
        let outer = self.f;
        self.nest += 1;
        let got = self.alt()?;
        self.nest -= 1;
        self.f = outer;
        if !self.eat(")") {
            return no("missing )");
        }
        Ok(got)
    }
}

/// A look ahead or behind. Behind, each branch must say how far back it starts.
fn around(inner: Node, behind: bool, negated: bool) -> Res<Node> {
    if !behind {
        return Ok(Node::Around { inner: Box::new(inner), behind: None, negated });
    }
    let branches = match inner {
        Node::Alt(v) => v,
        n => vec![n],
    };
    let mut looks = Vec::new();
    for b in branches {
        let Some(n) = length(&b) else { return no("lookbehind assertion is not fixed length") };
        looks.push(Node::Around { inner: Box::new(b), behind: Some(n), negated });
    }
    // none of the branches may be there, or any one of them must be
    Ok(if negated { Node::Cat(looks) } else { Node::Alt(looks) })
}
