//! Patterns as a tree: the POSIX syntaxes, read the way the GNU regular-expression library reads them.
//! `perl.rs` reads the other kind into the same tree.

use std::rc::Rc;

/// Which rules a pattern is written by. They are the same language with the corners cut differently.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Syntax {
    /// grep: `\(` `\|` `\{` `\+` are the operators, and an operator with nothing before it is a character
    Basic,
    /// grep -E, find, pgrep: an operator with nothing before it is passed over, `a{x` is text
    Extended,
    /// sed, which makes an error of both
    SedBasic,
    SedExtended,
    /// awk: backslashes work inside brackets, `\1` is a character and not a back-reference
    Awk,
    /// grep -P
    Perl,
}

impl Syntax {
    fn basic(self) -> bool {
        matches!(self, Syntax::Basic | Syntax::SedBasic)
    }
    fn sed(self) -> bool {
        matches!(self, Syntax::SedBasic | Syntax::SedExtended)
    }
}

/// What the newlines in a text are to a pattern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lines {
    /// characters like any other
    One,
    /// the ends of lines: `^` and `$` match at each, and `.` and `[^x]` do not take one (`M` in sed)
    Many,
    /// the same for `.` and `[^x]`, but `^` and `$` are the ends of the whole text (`M` with `sed -z`)
    Apart,
}

/// A place in the text rather than a character of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Start,
    End,
    /// the same at every line of a text with several (`M` in sed, `(?m)`)
    LineStart,
    LineEnd,
    Word,
    NotWord,
    WordStart,
    WordEnd,
    /// no word character just before, or just after: what `grep -w` asks of a match
    Clear,
    ClearAfter,
}

pub const TOO_BIG: &str = "Regular expression too big";
/// the most a pattern may ask for in `{m,n}`, as GNU has it
const MOST: u32 = 32767;
/// How deep a tree may be: it is walked by functions that call themselves.
pub const DEPTH: usize = 400;

pub const ALPHA: u16 = 1;
pub const DIGIT: u16 = 2;
pub const ALNUM: u16 = 4;
pub const UPPER: u16 = 8;
pub const LOWER: u16 = 16;
pub const SPACE: u16 = 32;
pub const BLANK: u16 = 64;
pub const PUNCT: u16 = 128;
pub const XDIGIT: u16 = 256;
pub const PRINT: u16 = 512;
pub const GRAPH: u16 = 1024;
pub const CNTRL: u16 = 2048;
pub const WORD: u16 = 4096;

const KINDS: [(&str, u16); 13] = [
    ("alpha", ALPHA),
    ("digit", DIGIT),
    ("alnum", ALNUM),
    ("upper", UPPER),
    ("lower", LOWER),
    ("space", SPACE),
    ("blank", BLANK),
    ("punct", PUNCT),
    ("xdigit", XDIGIT),
    ("print", PRINT),
    ("graph", GRAPH),
    ("cntrl", CNTRL),
    ("word", WORD),
];

pub fn kind(name: &str) -> Option<u16> {
    KINDS.iter().find(|k| k.0 == name).map(|k| k.1)
}

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Is `c` of one of these kinds? `ascii`: letters beyond ASCII are of no kind, as Perl's syntax has it.
fn of_kind(kinds: u16, c: char, ascii: bool) -> bool {
    if kinds == 0 || (ascii && !c.is_ascii()) {
        return false;
    }
    KINDS.iter().filter(|k| kinds & k.1 != 0).any(|k| match k.1 {
        ALPHA => c.is_alphabetic(),
        DIGIT => c.is_ascii_digit(),
        ALNUM => c.is_alphanumeric(),
        UPPER => c.is_uppercase(),
        LOWER => c.is_lowercase(),
        // the no-break spaces are there to hold words together
        SPACE => c == '\x0b' || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')),
        BLANK => {
            c == '\t' || c == ' ' || (!c.is_ascii() && c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2028}' | '\u{2029}'))
        }
        PUNCT => {
            if c.is_ascii() {
                c.is_ascii_punctuation()
            } else {
                !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control()
            }
        }
        XDIGIT => c.is_ascii_hexdigit(),
        PRINT => !c.is_control(),
        GRAPH => !c.is_control() && !c.is_whitespace(),
        CNTRL => c.is_control(),
        _ => is_word(c),
    })
}

pub fn lower(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    single(c, c.to_lowercase())
}

pub fn upper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    single(c, c.to_uppercase())
}

/// The other case of a letter when that is one letter (the capital of ß is two: it stays as it is).
fn single(c: char, mut other: impl Iterator<Item = char>) -> char {
    match (other.next(), other.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// A set of characters: a table for ASCII, the description for the rest.
#[derive(Clone, Debug, Default)]
pub struct Set {
    pub low: [u64; 2],
    pub ranges: Vec<(char, char)>,
    /// characters of these kinds, and characters that are not of those
    pub kinds: u16,
    pub nots: u16,
    pub negated: bool,
    pub fold: bool,
    pub ascii: bool,
}

impl Set {
    fn listed(&self, c: char) -> bool {
        let one = |c: char| {
            self.ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi)
                || of_kind(self.kinds, c, self.ascii)
                || (self.nots != 0 && KINDS.iter().any(|k| self.nots & k.1 != 0 && !of_kind(k.1, c, self.ascii)))
        };
        one(c) || (self.fold && (one(lower(c)) || one(upper(c))))
    }

    /// Work out the table. `no_newline`: a negated set leaves the newline out, as `.` does.
    pub fn finish(mut self, no_newline: bool) -> Set {
        for c in 0..128u32 {
            let ch = char::from_u32(c).unwrap_or('\0');
            if self.listed(ch) != self.negated && !(no_newline && self.negated && ch == '\n') {
                self.low[c as usize / 64] |= 1 << (c % 64);
            }
        }
        self
    }

    #[inline]
    pub fn takes(&self, c: char) -> bool {
        let n = c as u32;
        if n < 128 {
            return self.low[n as usize / 64] >> (n % 64) & 1 != 0;
        }
        self.listed(c) != self.negated
    }
}

#[derive(Clone, Debug)]
pub enum Node {
    /// a character, and whether its other case will do
    Char(char, bool),
    /// any character: the newline too, or not
    Any(bool),
    Set(Rc<Set>),
    At(At),
    Group(Box<Node>, usize),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    /// the least and the most times, and whether the most is tried first
    Repeat(Box<Node>, u32, u32, bool),
    Backref(usize, bool),
    /// text that must (or must not) come next, or have come before: then how many characters it has
    Around {
        inner: Box<Node>,
        behind: Option<usize>,
        negated: bool,
    },
    /// once matched, not tried another way
    Atomic(Box<Node>),
    /// `\K`: the match is to begin here
    Keep,
}

impl Node {
    pub fn empty() -> Node {
        Node::Cat(Vec::new())
    }
    pub fn is_empty(&self) -> bool {
        matches!(self, Node::Cat(items) if items.is_empty())
    }
    /// Can it match nothing at all?
    pub fn nullable(&self) -> bool {
        match self {
            Node::Char(..) | Node::Any(_) | Node::Set(_) => false,
            Node::At(_) | Node::Keep | Node::Around { .. } | Node::Backref(..) => true,
            Node::Group(n, _) | Node::Atomic(n) => n.nullable(),
            Node::Cat(v) => v.iter().all(Node::nullable),
            Node::Alt(v) => v.iter().any(Node::nullable),
            Node::Repeat(n, min, ..) => *min == 0 || n.nullable(),
        }
    }
}

/// `\w` and its like.
pub fn shorthand(e: char, ascii: bool) -> Option<Set> {
    let kinds = match e.to_ascii_lowercase() {
        'd' => DIGIT,
        'w' => WORD,
        's' => SPACE,
        _ => return None,
    };
    Some(Set { kinds, negated: e.is_ascii_uppercase(), ascii, ..Set::default() })
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tok {
    End,
    Char(char),
    Any,
    Open,
    Close,
    Alt,
    Star,
    Plus,
    Quest,
    Brace,
    BraceEnd,
    Bracket,
    At(At),
    Back(usize),
    Short(char),
    Slash,
}

pub struct Parser {
    c: Vec<char>,
    i: usize,
    syntax: Syntax,
    fold: bool,
    lines: Lines,
    pub groups: usize,
    /// which groups are complete: `\1` can only mean one of those
    closed: Vec<bool>,
    tok: Tok,
    /// where the token in hand began
    at: usize,
    /// the stack when reading began, and where it ends (found out at the first bracket): see `cramped`
    top: usize,
    low: usize,
}

type Res<T> = Result<T, String>;

fn no<T>(msg: &str) -> Res<T> {
    Err(msg.to_string())
}

const BAD_REPEAT: &str = "Invalid preceding regular expression";
const BAD_BRACES: &str = "Invalid content of \\{\\}";
const BAD_RANGE: &str = "Invalid range end";
const OPEN_BRACKET: &str = "Unmatched [, [^, [:, [., or [=";

impl Parser {
    pub fn new(pattern: &str, syntax: Syntax, fold: bool, lines: Lines) -> Parser {
        Parser {
            c: pattern.chars().collect(),
            i: 0,
            syntax,
            fold,
            lines,
            groups: 0,
            closed: vec![false],
            tok: Tok::End,
            at: 0,
            top: super::stack_here(),
            low: 0,
        }
    }

    pub fn parse(&mut self) -> Res<Node> {
        self.next(true);
        Ok(self.alt(0)?.0)
    }

    /// The token at `i` and how long it is. `caret`: a `^` here is the start of the line even in basic
    /// syntax, where it is an ordinary character in most places.
    fn look(&self, i: usize, caret: bool) -> (Tok, usize) {
        let Some(&c) = self.c.get(i) else { return (Tok::End, 0) };
        let basic = self.syntax.basic();
        if c == '\\' {
            let Some(&e) = self.c.get(i + 1) else { return (Tok::Slash, 1) };
            let mut used = 2;
            let tok = match e {
                '(' if basic => Tok::Open,
                ')' if basic => Tok::Close,
                '|' if basic => Tok::Alt,
                '+' if basic => Tok::Plus,
                '?' if basic => Tok::Quest,
                '{' if basic => Tok::Brace,
                '}' if basic => Tok::BraceEnd,
                '<' => Tok::At(At::WordStart),
                '>' => Tok::At(At::WordEnd),
                'b' => Tok::At(At::Word),
                'y' if self.syntax == Syntax::Awk => Tok::At(At::Word),
                'B' => Tok::At(At::NotWord),
                '`' => Tok::At(At::Start),
                '\'' => Tok::At(At::End),
                'w' | 'W' | 's' | 'S' | 'd' | 'D' => Tok::Short(e),
                'n' => Tok::Char('\n'),
                't' => Tok::Char('\t'),
                'r' => Tok::Char('\r'),
                _ if self.syntax == Syntax::Awk => {
                    let (ch, n) = self.awk_escape(i + 1);
                    used = 1 + n;
                    Tok::Char(ch)
                }
                '1'..='9' => Tok::Back(e as usize - '0' as usize),
                e => Tok::Char(e),
            };
            return (tok, used);
        }
        let tok = match c {
            '(' if !basic => Tok::Open,
            ')' if !basic => Tok::Close,
            '|' if !basic => Tok::Alt,
            '+' if !basic => Tok::Plus,
            '?' if !basic => Tok::Quest,
            '{' if !basic => Tok::Brace,
            '}' if !basic => Tok::BraceEnd,
            '*' => Tok::Star,
            '.' => Tok::Any,
            '[' => Tok::Bracket,
            '^' if !basic || caret || i == 0 => Tok::At(if self.lines == Lines::Many { At::LineStart } else { At::Start }),
            '$' if !basic || self.ends(i + 1) => Tok::At(if self.lines == Lines::Many { At::LineEnd } else { At::End }),
            c => Tok::Char(c),
        };
        (tok, 1)
    }

    /// Does the pattern, or a part of it in basic syntax, end at `i`? There a `$` is the end of the line.
    fn ends(&self, i: usize) -> bool {
        match self.c.get(i) {
            None => true,
            Some('\\') => matches!(self.c.get(i + 1), Some('|' | ')')),
            _ => false,
        }
    }

    /// An escape of awk's own at `i` (past the backslash): octal and hexadecimal codes and the letters.
    fn awk_escape(&self, i: usize) -> (char, usize) {
        let digits = |from: usize, most: usize, radix: u32| -> (u32, usize) {
            let n = self.c[from..].iter().take(most).take_while(|c| c.is_digit(radix)).count();
            (self.c[from..from + n].iter().fold(0, |v, c| v * radix + c.to_digit(radix).unwrap_or(0)), n)
        };
        match self.c[i] {
            'a' => ('\x07', 1),
            // a backspace, which is what it is between brackets: outside them it stays the edge of a word
            'b' => ('\x08', 1),
            'f' => ('\x0c', 1),
            'v' => ('\x0b', 1),
            'n' => ('\n', 1),
            't' => ('\t', 1),
            'r' => ('\r', 1),
            '0'..='7' => {
                let (v, n) = digits(i, 3, 8);
                (char::from_u32(v).unwrap_or('\0'), n)
            }
            'x' => match digits(i + 1, 2, 16) {
                (_, 0) => ('x', 1),
                (v, n) => (char::from_u32(v).unwrap_or('\0'), 1 + n),
            },
            c => (c, 1),
        }
    }

    fn next(&mut self, caret: bool) {
        let (tok, n) = self.look(self.i, caret);
        self.at = self.i;
        self.tok = tok;
        self.i += n;
    }

    /// Branches with `|` between them. Every function here gives its tree and how deep that is.
    fn alt(&mut self, nest: usize) -> Res<(Node, usize)> {
        let before = self.closed.clone();
        let (first, mut depth) = self.branch(nest)?;
        if self.tok != Tok::Alt {
            return Ok((first, depth));
        }
        let mut branches = vec![first];
        while self.tok == Tok::Alt {
            self.next(true);
            // what one branch matches, the other cannot refer to
            let after = std::mem::replace(&mut self.closed, before.clone());
            self.closed.resize(after.len(), false);
            let (b, d) = self.branch(nest)?;
            for (now, then) in self.closed.iter_mut().zip(after) {
                *now |= then;
            }
            branches.push(b);
            depth = depth.max(d);
        }
        Ok((Node::Alt(branches), depth + 1))
    }

    fn branch(&mut self, nest: usize) -> Res<(Node, usize)> {
        let mut items = Vec::new();
        let mut depth = 0;
        while !matches!(self.tok, Tok::Alt | Tok::End) && !(nest > 0 && self.tok == Tok::Close) {
            let (n, d) = self.piece(nest)?;
            if !n.is_empty() {
                items.push(n);
                depth = depth.max(d);
            }
        }
        if depth > DEPTH {
            return no(TOO_BIG);
        }
        Ok(match items.len() {
            1 => (items.remove(0), depth),
            _ => (Node::Cat(items), depth + 1),
        })
    }

    /// One thing and what says how often it comes.
    fn piece(&mut self, nest: usize) -> Res<(Node, usize)> {
        let mut depth = 1;
        let mut node = match self.tok {
            Tok::End | Tok::Alt => return Ok((Node::empty(), 0)),
            Tok::Slash => return no("Trailing backslash"),
            Tok::Char(c) => self.char(c),
            Tok::Any => Node::Any(self.lines == Lines::One),
            Tok::Short(e) => {
                let set = shorthand(e, false).unwrap_or_default();
                Node::Set(Rc::new(set.finish(false)))
            }
            Tok::Bracket => Node::Set(Rc::new(self.bracket()?)),
            Tok::Back(n) => {
                if !self.closed.get(n).is_some_and(|c| *c) {
                    return no("Invalid back reference");
                }
                Node::Backref(n, self.fold)
            }
            // grep -E takes `^*` for a start of line that may be there or not, as GNU's does when it picks lines
            Tok::At(a) if self.syntax == Syntax::Extended => Node::At(a),
            // elsewhere a place cannot be repeated: what follows it begins anew (in `^*` the star is a
            // character, and so is a second `^` in basic syntax)
            Tok::At(a) => {
                self.next(false);
                return Ok((Node::At(a), 1));
            }
            Tok::Open => {
                let (inner, d) = self.group(nest)?;
                depth = d;
                inner
            }
            Tok::Close => {
                if self.syntax.sed() || self.syntax.basic() {
                    return no("Unmatched ) or \\)");
                }
                self.char(')')
            }
            Tok::Star | Tok::Plus | Tok::Quest | Tok::Brace if self.syntax.sed() => {
                if !self.syntax.basic() || self.tok == Tok::Brace {
                    return no(BAD_REPEAT);
                }
                self.char(self.c[self.i - 1])
            }
            // nothing to repeat: passed over
            Tok::Star | Tok::Plus | Tok::Quest | Tok::Brace if self.syntax == Syntax::Extended => {
                // one level of calls for the whole run of them
                loop {
                    // a count, or a brace that is a character after all
                    let more = match self.tok {
                        Tok::Star | Tok::Plus | Tok::Quest => true,
                        Tok::Brace => self.braces()?.is_some(),
                        _ => false,
                    };
                    if !more {
                        break;
                    }
                    self.next(false);
                }
                return self.piece(nest);
            }
            Tok::Star | Tok::Plus | Tok::Quest | Tok::Brace | Tok::BraceEnd => self.char(self.c[self.i - 1]),
        };
        self.next(false);
        loop {
            let (min, max) = match self.tok {
                Tok::Star => (0, u32::MAX),
                Tok::Plus => (1, u32::MAX),
                Tok::Quest => (0, 1),
                Tok::Brace => match self.braces()? {
                    Some(r) => r,
                    // not a count after all: the brace is the next character
                    None => return Ok((node, depth)),
                },
                _ => return Ok((node, depth)),
            };
            self.next(false);
            if max == 0 {
                node = Node::empty();
            } else if !node.is_empty() {
                // a star after a star says nothing new
                let again = max == u32::MAX && min < 2 && matches!(node, Node::Repeat(_, 0, u32::MAX, _));
                if !again {
                    node = Node::Repeat(Box::new(node), min, max, true);
                    depth += 1;
                }
            }
            if depth > DEPTH {
                return no(TOO_BIG);
            }
            if self.syntax == Syntax::SedBasic && matches!(self.tok, Tok::Star | Tok::Brace) {
                return no(BAD_REPEAT);
            }
        }
    }

    fn char(&self, c: char) -> Node {
        Node::Char(c, self.fold)
    }

    fn group(&mut self, nest: usize) -> Res<(Node, usize)> {
        if nest * 3 > DEPTH || super::cramped(self.top, &mut self.low) {
            return no(TOO_BIG);
        }
        self.groups += 1;
        let n = self.groups;
        self.closed.push(false);
        self.next(true);
        let (inner, depth) = if self.tok == Tok::Close { (Node::empty(), 0) } else { self.alt(nest + 1)? };
        if self.tok != Tok::Close {
            return no("Unmatched ( or \\(");
        }
        self.closed[n] = true;
        Ok((Node::Group(Box::new(inner), n), depth + 1))
    }

    /// One of the two numbers of `{m,n}`: the number, nothing there, or something that is no number.
    fn count(&mut self) -> Option<Option<u32>> {
        let mut v: Option<u32> = None;
        let mut good = true;
        loop {
            self.next(false);
            match self.tok {
                Tok::End => return None,
                Tok::BraceEnd | Tok::Char(',') => return good.then_some(v),
                Tok::Char(d) if d.is_ascii_digit() => {
                    v = Some((v.unwrap_or(0) * 10 + d.to_digit(10).unwrap_or(0)).min(MOST + 1));
                }
                _ => good = false,
            }
        }
    }

    /// `{m}`, `{m,}`, `{,n}`, `{m,n}`. None: it is an ordinary brace, and is now the token in hand.
    fn braces(&mut self) -> Res<Option<(u32, u32)>> {
        let start = self.at;
        let comma = Tok::Char(',');
        let min = self.count();
        if min == Some(None) && self.tok != comma {
            return no(BAD_BRACES);
        }
        let max = match (min, self.tok) {
            (None, _) => None,
            (Some(m), Tok::BraceEnd) => Some(m),
            _ => self.count().map(|n| Some(n.unwrap_or(u32::MAX))),
        };
        let (Some(min), Some(max)) = (min, max) else {
            if self.syntax.basic() || self.syntax.sed() {
                return no(if self.tok == Tok::End { "Unmatched \\{" } else { BAD_BRACES });
            }
            self.i = start + 1;
            self.at = start;
            self.tok = Tok::Char('{');
            return Ok(None);
        };
        let (min, max) = (min.unwrap_or(0), max.unwrap_or(0));
        if min > max || self.tok != Tok::BraceEnd {
            return no(BAD_BRACES);
        }
        if min > MOST || (max > MOST && max != u32::MAX) {
            return no(TOO_BIG);
        }
        Ok(Some((min, max)))
    }

    /// `[:alpha:]`, `[.x.]` and `[=x=]`: the name between, when `[` and the sign stand at `i`.
    fn named(&mut self, sign: char) -> Res<String> {
        let from = self.i + 2;
        let Some(end) = (from..self.c.len().saturating_sub(1)).find(|&k| self.c[k] == sign && self.c[k + 1] == ']') else {
            return no(OPEN_BRACKET);
        };
        self.i = end + 2;
        Ok(self.c[from..end].iter().collect())
    }

    /// One end of a range, or a member by itself; None when it was a whole class of characters.
    fn member(&mut self, set: &mut Set) -> Res<Option<char>> {
        let Some(&c) = self.c.get(self.i) else { return no(OPEN_BRACKET) };
        let sign = self.c.get(self.i + 1).copied();
        match (c, sign) {
            ('[', Some(':')) => {
                let name = self.named(':')?;
                let Some(k) = kind(&name).filter(|_| name != "word") else { return no("Invalid character class name") };
                set.kinds |= k;
                return Ok(None);
            }
            ('[', Some(sign @ ('.' | '='))) => {
                let name = self.named(sign)?;
                let mut it = name.chars();
                let (Some(one), None) = (it.next(), it.next()) else { return no("Invalid collation character") };
                if sign == '=' {
                    set.ranges.push((one, one));
                    return Ok(None);
                }
                return Ok(Some(one));
            }
            ('\\', Some(_)) if self.syntax == Syntax::Awk => {
                let (ch, n) = self.awk_escape(self.i + 1);
                self.i += 1 + n;
                return Ok(Some(ch));
            }
            _ => {}
        }
        self.i += 1;
        Ok(Some(c))
    }

    /// A bracket expression; `i` is just past the `[`, and is left just past the `]`.
    fn bracket(&mut self) -> Res<Set> {
        let mut set = Set { fold: self.fold, ..Set::default() };
        let begin = self.i;
        if self.c.get(self.i) == Some(&'^') {
            set.negated = true;
            self.i += 1;
        }
        let mut first = true;
        loop {
            match self.c.get(self.i) {
                None => return no(OPEN_BRACKET),
                Some(']') if !first => break,
                // a hyphen that begins no range and ends no list
                Some('-') if !first && self.c.get(self.i + 1).is_some_and(|c| *c != ']') => return no(BAD_RANGE),
                _ => {}
            }
            first = false;
            let lo = self.member(&mut set)?;
            let range = self.c.get(self.i) == Some(&'-') && self.c.get(self.i + 1).is_some_and(|c| *c != ']');
            if !range {
                set.ranges.extend(lo.map(|c| (c, c)));
                continue;
            }
            self.i += 1;
            let hi = self.member(&mut set)?;
            match (lo, hi) {
                (Some(lo), Some(hi)) if lo <= hi => set.ranges.push((lo, hi)),
                _ => return no(BAD_RANGE),
            }
        }
        let inside = &self.c[begin..self.i];
        // [:alpha:] on its own is the commonest slip there is, and would match the letters of the word
        if self.syntax != Syntax::Awk && inside.len() > 2 && inside[0] == ':' && inside.ends_with(&[':']) && !inside.contains(&'[') {
            return no("character class syntax is [[:space:]], not [:space:]");
        }
        self.i += 1;
        Ok(set.finish(self.lines != Lines::One))
    }
}
