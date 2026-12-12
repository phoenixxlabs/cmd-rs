//! A small regular-expression engine for grep, sed and find: POSIX basic and extended syntax, plus the
//! usual `\d \w \s \b`. Patterns run as an automaton (linear in the text, leftmost-longest as POSIX has
//! it); the backtracker fills in groups and handles the patterns with back-references.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

#[derive(Debug, Clone)]
enum Node {
    Char(char),
    Any,
    Class(Vec<(char, char)>, bool),
    Start,
    End,
    WordB(bool),
    Group(Box<Node>, usize),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, u32, u32, bool),
    Backref(usize),
}

/// Where each group matched, as character positions; index 0 is the whole match.
pub type Caps = Vec<Option<(usize, usize)>>;

pub struct Regex {
    node: Node,
    groups: usize,
    icase: bool,
    /// a pattern that must begin with this character: lets a search skip quickly
    first: Option<char>,
    /// the pattern as an automaton, made when first needed; None when it has a back-reference
    prog: OnceCell<Option<Prog>>,
    /// the automaton's remembered states: one set for "is there a match anywhere", one for "how far does
    /// a match that starts here go"
    scan: RefCell<Option<Dfa>>,
    fix: RefCell<Option<Dfa>>,
}

// ---- the automaton -----------------------------------------------------------------------------------
//
// The pattern is compiled to a small program (Thompson's construction) and run as a DFA whose states are
// built as the text asks for them and then remembered, so a line costs one table lookup per character
// whatever the pattern. It also gives what POSIX asks for and a backtracker does not: of the matches that
// start leftmost, the longest. `^ $ \b` are settled when the next character is seen, so they need no
// second pass. Only back-references are beyond it; those patterns keep the backtracker below.

#[derive(Clone, Copy)]
enum Inst {
    Char(char),
    Any,
    Class(u32),
    Split(u32, u32),
    Jmp(u32),
    Start,
    End,
    WordB(bool),
    Match,
}

struct Prog {
    insts: Vec<Inst>,
    classes: Vec<(Vec<(char, char)>, bool)>,
    icase: bool,
}

/// What is known about a position when the assertions waiting there are settled.
#[derive(Clone, Copy)]
struct Ctx {
    start: bool,
    end: bool,
    boundary: bool,
}

const PROG_LIMIT: usize = 20_000;
const STATE_LIMIT: usize = 1500;
const UNKNOWN: u32 = u32::MAX;
/// on a transition: a match ended just before this character
const HIT: u32 = 1 << 31;
/// on a state: the character before was a word character / nothing has been read yet
const WORD: u8 = 1;
const AT0: u8 = 2;

impl Prog {
    fn emit(&mut self, n: &Node) -> bool {
        if self.insts.len() > PROG_LIMIT {
            return false;
        }
        match n {
            Node::Char(c) => self.insts.push(Inst::Char(if self.icase { lower(*c) } else { *c })),
            Node::Any => self.insts.push(Inst::Any),
            Node::Class(r, neg) => {
                self.classes.push((r.clone(), *neg));
                self.insts.push(Inst::Class(self.classes.len() as u32 - 1));
            }
            Node::Start => self.insts.push(Inst::Start),
            Node::End => self.insts.push(Inst::End),
            Node::WordB(w) => self.insts.push(Inst::WordB(*w)),
            Node::Group(inner, _) => return self.emit(inner),
            Node::Cat(items) => return items.iter().all(|i| self.emit(i)),
            Node::Alt(branches) => {
                let mut jumps = Vec::new();
                for (k, b) in branches.iter().enumerate() {
                    let last = k + 1 == branches.len();
                    let split = self.insts.len();
                    if !last {
                        self.insts.push(Inst::Split(0, 0));
                    }
                    if !self.emit(b) {
                        return false;
                    }
                    if !last {
                        jumps.push(self.insts.len());
                        self.insts.push(Inst::Jmp(0));
                        self.insts[split] = Inst::Split(split as u32 + 1, self.insts.len() as u32);
                    }
                }
                let end = self.insts.len() as u32;
                for j in jumps {
                    self.insts[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat(inner, min, max, _) => {
                for _ in 0..*min {
                    if !self.emit(inner) {
                        return false;
                    }
                }
                if *max == u32::MAX {
                    let split = self.insts.len();
                    self.insts.push(Inst::Split(0, 0));
                    if !self.emit(inner) {
                        return false;
                    }
                    self.insts.push(Inst::Jmp(split as u32));
                    self.insts[split] = Inst::Split(split as u32 + 1, self.insts.len() as u32);
                } else {
                    let mut splits = Vec::new();
                    for _ in *min..*max {
                        splits.push(self.insts.len());
                        self.insts.push(Inst::Split(0, 0));
                        if !self.emit(inner) {
                            return false;
                        }
                    }
                    let end = self.insts.len() as u32;
                    for s in splits {
                        self.insts[s] = Inst::Split(s as u32 + 1, end);
                    }
                }
            }
            Node::Backref(_) => return false,
        }
        true
    }

    fn takes(&self, inst: Inst, c: char) -> bool {
        match inst {
            Inst::Char(x) => c == x || (self.icase && lower(c) == x),
            Inst::Any => true,
            Inst::Class(k) => {
                let (ranges, negated) = &self.classes[k as usize];
                let hit = |c: char| ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi);
                (hit(c) || (self.icase && (hit(lower(c)) || hit(upper(c))))) != *negated
            }
            _ => false,
        }
    }
}

struct State {
    pcs: Vec<u32>,
    flags: u8,
    next: Box<[u32; 128]>,
    /// the same for characters past ASCII, the few that have come up
    wide: Vec<(char, u32)>,
    /// does the text ending here make a match: 0 not worked out, 1 no, 2 yes
    end: u8,
}

struct Dfa {
    /// a match may start anywhere: the start of the pattern is re-entered at every character
    unanchored: bool,
    states: Vec<State>,
    index: HashMap<(Vec<u32>, u8), u32>,
    inits: [u32; 4],
    mark: Vec<u32>,
    gen: u32,
    stack: Vec<u32>,
    scratch: Vec<u32>,
}

impl Dfa {
    fn new(unanchored: bool, insts: usize) -> Dfa {
        Dfa {
            unanchored,
            states: Vec::new(),
            index: HashMap::new(),
            inits: [UNKNOWN; 4],
            mark: vec![0; insts + 1],
            gen: 0,
            stack: Vec::new(),
            scratch: Vec::new(),
        }
    }

    fn fresh(&mut self) {
        self.gen += 1;
        if self.gen == u32::MAX {
            self.mark.fill(0);
            self.gen = 1;
        }
    }

    /// Everything reachable from `pc` without reading a character. With a `ctx` the assertions met on
    /// the way are settled; without one they stay in the set, to be settled when more is known.
    fn add(&mut self, p: &Prog, pc: u32, ctx: Option<Ctx>, into: &mut Vec<u32>) {
        self.stack.push(pc);
        while let Some(pc) = self.stack.pop() {
            if self.mark[pc as usize] == self.gen {
                continue;
            }
            self.mark[pc as usize] = self.gen;
            let inst = p.insts[pc as usize];
            match inst {
                Inst::Split(a, b) => {
                    self.stack.push(b);
                    self.stack.push(a);
                }
                Inst::Jmp(a) => self.stack.push(a),
                Inst::Start | Inst::End | Inst::WordB(_) => match ctx {
                    None => into.push(pc),
                    Some(c) => {
                        let pass = match inst {
                            Inst::Start => c.start,
                            Inst::End => c.end,
                            Inst::WordB(want) => c.boundary == want,
                            _ => false,
                        };
                        if pass {
                            self.stack.push(pc + 1);
                        }
                    }
                },
                _ => into.push(pc),
            }
        }
    }

    /// The state for a set of positions; `true` when the memory was full and has been emptied for it.
    fn intern(&mut self, mut pcs: Vec<u32>, flags: u8) -> (u32, bool) {
        pcs.sort_unstable();
        let key = (pcs, flags);
        if let Some(&id) = self.index.get(&key) {
            return (id, false);
        }
        let flushed = self.states.len() >= STATE_LIMIT;
        if flushed {
            self.states.clear();
            self.index.clear();
            self.inits = [UNKNOWN; 4];
        }
        let id = self.states.len() as u32;
        self.states.push(State { pcs: key.0.clone(), flags, next: Box::new([UNKNOWN; 128]), wide: Vec::new(), end: 0 });
        self.index.insert(key, id);
        (id, flushed)
    }

    fn init(&mut self, p: &Prog, flags: u8) -> u32 {
        if self.inits[flags as usize] == UNKNOWN {
            self.fresh();
            let mut set = Vec::new();
            self.add(p, 0, None, &mut set);
            let id = self.intern(set, flags).0;
            self.inits[flags as usize] = id;
        }
        self.inits[flags as usize]
    }

    /// From state `st` over the character `c`: the next state, with HIT when a match ended before `c`.
    fn step(&mut self, p: &Prog, st: u32, c: char) -> u32 {
        let flags = self.states[st as usize].flags;
        let word = is_word(c);
        let ctx = Ctx { start: flags & AT0 != 0, end: false, boundary: (flags & WORD != 0) != word };
        let pcs = std::mem::take(&mut self.states[st as usize].pcs);
        let mut settled = std::mem::take(&mut self.scratch);
        settled.clear();
        self.fresh();
        for &pc in &pcs {
            self.add(p, pc, Some(ctx), &mut settled);
        }
        self.states[st as usize].pcs = pcs;
        let hit = settled.iter().any(|&pc| matches!(p.insts[pc as usize], Inst::Match));
        let mut next = Vec::new();
        self.fresh();
        for &pc in &settled {
            if p.takes(p.insts[pc as usize], c) {
                self.add(p, pc + 1, None, &mut next);
            }
        }
        if self.unanchored {
            self.add(p, 0, None, &mut next);
        }
        self.scratch = settled;
        let (id, flushed) = self.intern(next, if word { WORD } else { 0 });
        let t = id | if hit { HIT } else { 0 };
        if !flushed {
            let from = &mut self.states[st as usize];
            if (c as u32) < 128 {
                from.next[c as usize] = t;
            } else if from.wide.len() < 32 {
                from.wide.push((c, t));
            }
        }
        t
    }

    /// Does the text ending in state `st` make a match?
    fn at_end(&mut self, p: &Prog, st: u32) -> bool {
        if self.states[st as usize].end == 0 {
            let flags = self.states[st as usize].flags;
            let ctx = Ctx { start: flags & AT0 != 0, end: true, boundary: flags & WORD != 0 };
            let pcs = std::mem::take(&mut self.states[st as usize].pcs);
            let mut settled = Vec::new();
            self.fresh();
            for &pc in &pcs {
                self.add(p, pc, Some(ctx), &mut settled);
            }
            self.states[st as usize].pcs = pcs;
            let hit = settled.iter().any(|&pc| matches!(p.insts[pc as usize], Inst::Match));
            self.states[st as usize].end = if hit { 2 } else { 1 };
        }
        self.states[st as usize].end == 2
    }

    /// Feed characters from state `st`. `hit` is told each place a match ends, and says whether that is
    /// enough. `whole`: the run is one attempt from a fixed start, and is over when nothing can follow.
    fn drive(
        &mut self,
        p: &Prog,
        mut st: u32,
        text: impl Iterator<Item = (usize, char)>,
        end: usize,
        whole: bool,
        hit: &mut dyn FnMut(usize) -> bool,
    ) {
        for (pos, c) in text {
            let from = &self.states[st as usize];
            let known = if (c as u32) < 128 { from.next[c as usize] } else { from.wide.iter().find(|w| w.0 == c).map_or(UNKNOWN, |w| w.1) };
            let t = if known == UNKNOWN { self.step(p, st, c) } else { known };
            if t & HIT != 0 && hit(pos) {
                return;
            }
            st = t & !HIT;
            if whole && self.states[st as usize].pcs.is_empty() {
                return;
            }
        }
        if self.at_end(p, st) {
            hit(end);
        }
    }
}

/// Text the automaton can walk: a string (positions are bytes) or characters (positions are indexes).
pub trait Text {
    fn size(&self) -> usize;
    fn before(&self, i: usize) -> Option<char>;
    fn from(&self, i: usize) -> impl Iterator<Item = (usize, char)>;
    fn after(&self, i: usize) -> usize;
}

impl Text for str {
    fn size(&self) -> usize {
        self.len()
    }
    fn before(&self, i: usize) -> Option<char> {
        self[..i].chars().next_back()
    }
    fn from(&self, i: usize) -> impl Iterator<Item = (usize, char)> {
        self[i..].char_indices().map(move |(k, c)| (i + k, c))
    }
    fn after(&self, i: usize) -> usize {
        i + self[i..].chars().next().map_or(1, char::len_utf8)
    }
}

impl Text for [char] {
    fn size(&self) -> usize {
        self.len()
    }
    fn before(&self, i: usize) -> Option<char> {
        i.checked_sub(1).map(|k| self[k])
    }
    fn from(&self, i: usize) -> impl Iterator<Item = (usize, char)> {
        self[i..].iter().enumerate().map(move |(k, &c)| (i + k, c))
    }
    fn after(&self, i: usize) -> usize {
        i + 1
    }
}

fn flags_at<T: Text + ?Sized>(t: &T, i: usize) -> u8 {
    match t.before(i) {
        None => AT0,
        Some(c) if is_word(c) => WORD,
        Some(_) => 0,
    }
}

fn lower(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

fn upper(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_uppercase()
    } else {
        c.to_uppercase().next().unwrap_or(c)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Basic syntax spelled as extended: `\(` `\|` `\+` are the operators there, and the bare characters are
/// ordinary.
fn basic_to_extended(p: &str) -> String {
    let c: Vec<char> = p.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '\\' if i + 1 < c.len() => {
                let n = c[i + 1];
                if !"(){}|+?".contains(n) {
                    out.push('\\');
                }
                out.push(n);
                i += 2;
            }
            '[' => {
                // a bracket expression is the same in both
                let start = i;
                i += 1;
                if c.get(i) == Some(&'^') {
                    i += 1;
                }
                if c.get(i) == Some(&']') {
                    i += 1;
                }
                while i < c.len() && c[i] != ']' {
                    if c[i] == '[' && c.get(i + 1) == Some(&':') {
                        while i + 1 < c.len() && !(c[i] == ':' && c[i + 1] == ']') {
                            i += 1;
                        }
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(c.len());
                out.extend(&c[start..i]);
            }
            ch if "(){}|+?".contains(ch) => {
                out.push('\\');
                out.push(ch);
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

struct Parser {
    c: Vec<char>,
    i: usize,
    groups: usize,
}

fn named_class(name: &str, out: &mut Vec<(char, char)>) -> bool {
    match name {
        "alpha" => out.extend([('a', 'z'), ('A', 'Z')]),
        "digit" => out.push(('0', '9')),
        "alnum" => out.extend([('a', 'z'), ('A', 'Z'), ('0', '9')]),
        "upper" => out.push(('A', 'Z')),
        "lower" => out.push(('a', 'z')),
        "space" => out.extend([(' ', ' '), ('\t', '\r')]),
        "blank" => out.extend([(' ', ' '), ('\t', '\t')]),
        "punct" => out.extend([('!', '/'), (':', '@'), ('[', '`'), ('{', '~')]),
        "xdigit" => out.extend([('0', '9'), ('a', 'f'), ('A', 'F')]),
        "print" => out.push((' ', '~')),
        "graph" => out.push(('!', '~')),
        "cntrl" => out.extend([('\0', '\x1f'), ('\x7f', '\x7f')]),
        _ => return false,
    }
    true
}

fn shorthand(e: char) -> Option<Node> {
    Some(match e {
        'd' => Node::Class(vec![('0', '9')], false),
        'D' => Node::Class(vec![('0', '9')], true),
        'w' => Node::Class(vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')], false),
        'W' => Node::Class(vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')], true),
        's' => Node::Class(vec![(' ', ' '), ('\t', '\r')], false),
        'S' => Node::Class(vec![(' ', ' '), ('\t', '\r')], true),
        _ => return None,
    })
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.cat()?];
        while self.peek() == Some('|') {
            self.i += 1;
            branches.push(self.cat()?);
        }
        Ok(if branches.len() == 1 { branches.remove(0) } else { Node::Alt(branches) })
    }

    fn cat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.quantified(atom));
        }
        Ok(Node::Cat(items))
    }

    /// `{m}`, `{m,}`, `{m,n}`; anything else leaves the brace to be an ordinary character.
    fn braces(&mut self) -> Option<(u32, u32)> {
        let close = self.c[self.i..].iter().position(|&c| c == '}')? + self.i;
        let inside: String = self.c[self.i + 1..close].iter().collect();
        let (a, b) = match inside.split_once(',') {
            Some((a, b)) => (a.trim(), Some(b.trim())),
            None => (inside.trim(), None),
        };
        let min: u32 = if a.is_empty() && b.is_some() { 0 } else { a.parse().ok()? };
        let max = match b {
            None => min,
            Some("") => u32::MAX,
            Some(b) => b.parse().ok()?,
        };
        if max < min {
            return None;
        }
        self.i = close + 1;
        Some((min, max))
    }

    fn quantified(&mut self, mut node: Node) -> Node {
        loop {
            let (min, max) = match self.peek() {
                Some('*') => (0, u32::MAX),
                Some('+') => (1, u32::MAX),
                Some('?') => (0, 1),
                Some('{') => match self.braces() {
                    Some(r) => {
                        self.i -= 1; // the shared `+= 1` below
                        r
                    }
                    None => break,
                },
                _ => break,
            };
            self.i += 1;
            let lazy = self.peek() == Some('?');
            if lazy {
                self.i += 1;
            }
            node = Node::Repeat(Box::new(node), min, max, !lazy);
        }
        node
    }

    fn atom(&mut self) -> Result<Node, String> {
        let c = self.c[self.i];
        self.i += 1;
        Ok(match c {
            '(' => {
                let capture = !(self.peek() == Some('?') && self.c.get(self.i + 1) == Some(&':'));
                let n = if capture {
                    self.groups += 1;
                    self.groups
                } else {
                    self.i += 2;
                    0
                };
                let inner = self.alt()?;
                if self.peek() != Some(')') {
                    return Err("Unmatched ( or \\(".into());
                }
                self.i += 1;
                if capture {
                    Node::Group(Box::new(inner), n)
                } else {
                    inner
                }
            }
            '[' => self.class()?,
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '\\' => {
                let Some(e) = self.peek() else { return Err("Trailing backslash".into()) };
                self.i += 1;
                match e {
                    'b' | '<' | '>' => Node::WordB(true),
                    'B' => Node::WordB(false),
                    'n' => Node::Char('\n'),
                    't' => Node::Char('\t'),
                    'r' => Node::Char('\r'),
                    '1'..='9' => Node::Backref(e as usize - '0' as usize),
                    e => shorthand(e).unwrap_or(Node::Char(e)),
                }
            }
            c => Node::Char(c),
        })
    }

    fn class(&mut self) -> Result<Node, String> {
        let negated = self.peek() == Some('^');
        if negated {
            self.i += 1;
        }
        let mut ranges: Vec<(char, char)> = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else { return Err("Unmatched [, [^, [:, [., or [=".into()) };
            self.i += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            if c == '[' && self.peek() == Some(':') {
                if let Some(end) =
                    (self.i..self.c.len().saturating_sub(1)).find(|&k| self.c[k] == ':' && self.c[k + 1] == ']' && k > self.i)
                {
                    let name: String = self.c[self.i + 1..end].iter().collect();
                    if named_class(&name, &mut ranges) {
                        self.i = end + 2;
                        continue;
                    }
                }
            }
            let mut lo = c;
            if c == '\\' {
                match self.peek() {
                    Some(e @ ('d' | 'w' | 's')) => {
                        if let Some(Node::Class(r, _)) = shorthand(e) {
                            ranges.extend(r);
                        }
                        self.i += 1;
                        continue;
                    }
                    Some('n') => lo = '\n',
                    Some('t') => lo = '\t',
                    Some(e @ (']' | '\\' | '-' | '^')) => lo = e,
                    _ => {
                        ranges.push(('\\', '\\'));
                        continue;
                    }
                }
                self.i += 1;
            }
            if self.peek() == Some('-') && self.c.get(self.i + 1).is_some_and(|&n| n != ']') {
                let hi = self.c[self.i + 1];
                self.i += 2;
                if hi < lo {
                    return Err("Invalid range end".into());
                }
                ranges.push((lo, hi));
            } else {
                ranges.push((lo, lo));
            }
        }
        Ok(Node::Class(ranges, negated))
    }
}

type Next<'k> = &'k mut dyn FnMut(usize, &mut Caps) -> bool;

struct Matcher<'a> {
    s: &'a [char],
    icase: bool,
}

impl Matcher<'_> {
    fn same(&self, a: char, b: char) -> bool {
        a == b || (self.icase && lower(a) == lower(b))
    }

    fn in_class(&self, ranges: &[(char, char)], negated: bool, c: char) -> bool {
        let hit = |c: char| ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi);
        (hit(c) || (self.icase && (hit(lower(c)) || hit(upper(c))))) != negated
    }

    /// For the nodes that take exactly one character: does `c` fit?
    fn one(&self, n: &Node, c: char) -> Option<bool> {
        Some(match n {
            Node::Char(x) => self.same(c, *x),
            Node::Any => true,
            Node::Class(r, neg) => self.in_class(r, *neg, c),
            _ => return None,
        })
    }

    fn boundary(&self, i: usize) -> bool {
        let before = i > 0 && is_word(self.s[i - 1]);
        let after = i < self.s.len() && is_word(self.s[i]);
        before != after
    }

    fn step(&self, n: &Node, i: usize, caps: &mut Caps, k: Next) -> bool {
        match n {
            Node::Char(_) | Node::Any | Node::Class(..) => i < self.s.len() && self.one(n, self.s[i]) == Some(true) && k(i + 1, caps),
            Node::Start => i == 0 && k(i, caps),
            Node::End => i == self.s.len() && k(i, caps),
            Node::WordB(want) => self.boundary(i) == *want && k(i, caps),
            Node::Group(inner, idx) => {
                let idx = *idx;
                let old = caps[idx];
                let hit = self.step(inner, i, caps, &mut |j, caps| {
                    let before = caps[idx];
                    caps[idx] = Some((i, j));
                    if k(j, caps) {
                        return true;
                    }
                    caps[idx] = before;
                    false
                });
                if !hit {
                    caps[idx] = old;
                }
                hit
            }
            Node::Cat(items) => self.seq(items, i, caps, k),
            Node::Alt(branches) => {
                for b in branches {
                    if self.step(b, i, caps, k) {
                        return true;
                    }
                }
                false
            }
            Node::Repeat(inner, min, max, greedy) => self.repeat(inner, *min, *max, *greedy, i, 0, caps, k),
            Node::Backref(idx) => match caps.get(*idx).copied().flatten() {
                Some((a, b)) => {
                    let len = b - a;
                    i + len <= self.s.len() && (0..len).all(|t| self.same(self.s[a + t], self.s[i + t])) && k(i + len, caps)
                }
                None => false,
            },
        }
    }

    fn seq(&self, items: &[Node], i: usize, caps: &mut Caps, k: Next) -> bool {
        match items.split_first() {
            None => k(i, caps),
            Some((first, rest)) => self.step(first, i, caps, &mut |j, caps| self.seq(rest, j, caps, k)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(&self, inner: &Node, min: u32, max: u32, greedy: bool, i: usize, count: u32, caps: &mut Caps, k: Next) -> bool {
        if self.one(inner, 'x').is_some() {
            // one character at a time: count how far it can go, then give back (no recursion per character)
            let mut n = 0usize;
            while (n as u64) < max as u64 && i + n < self.s.len() && self.one(inner, self.s[i + n]) == Some(true) {
                n += 1;
            }
            let min = min as usize;
            if n < min {
                return false;
            }
            if greedy {
                let mut j = n;
                loop {
                    if k(i + j, caps) {
                        return true;
                    }
                    if j == min {
                        return false;
                    }
                    j -= 1;
                }
            }
            return (min..=n).any(|j| k(i + j, caps));
        }
        if !greedy && count >= min && k(i, caps) {
            return true;
        }
        if count < max
            && self.step(inner, i, caps, &mut |j, caps| {
                (j > i || count < min) && self.repeat(inner, min, max, greedy, j, count + 1, caps, &mut *k)
            })
        {
            return true;
        }
        greedy && count >= min && k(i, caps)
    }
}

impl Regex {
    pub fn new(pattern: &str, extended: bool, icase: bool) -> Result<Regex, String> {
        let text = if extended { pattern.to_string() } else { basic_to_extended(pattern) };
        let mut p = Parser { c: text.chars().collect(), i: 0, groups: 0 };
        let node = p.alt()?;
        if p.i < p.c.len() {
            return Err("Unmatched ) or \\)".into());
        }
        Ok(Regex::build(node, p.groups, icase))
    }

    /// A pattern that is plain text.
    pub fn fixed(text: &str, icase: bool) -> Regex {
        Regex::build(Node::Cat(text.chars().map(Node::Char).collect()), 0, icase)
    }

    fn build(node: Node, groups: usize, icase: bool) -> Regex {
        let first = match &node {
            Node::Cat(items) if !icase => match items.first() {
                Some(Node::Char(c)) => Some(*c),
                _ => None,
            },
            _ => None,
        };
        Regex { node, groups, icase, first, prog: OnceCell::new(), scan: RefCell::new(None), fix: RefCell::new(None) }
    }

    /// The same pattern, made to match a whole line and nothing less.
    pub fn anchored(self) -> Regex {
        let mut re = Regex::build(Node::Cat(vec![Node::Start, self.node, Node::End]), self.groups, self.icase);
        re.first = None;
        re
    }

    fn prog(&self) -> Option<&Prog> {
        self.prog
            .get_or_init(|| {
                let mut p = Prog { insts: Vec::new(), classes: Vec::new(), icase: self.icase };
                if !p.emit(&self.node) {
                    return None;
                }
                p.insts.push(Inst::Match);
                Some(p)
            })
            .as_ref()
    }

    /// Is there a match in `t` at or after `from`? Some(where the first one to end ends).
    fn any<T: Text + ?Sized>(&self, p: &Prog, t: &T, from: usize) -> Option<usize> {
        let mut guard = self.scan.borrow_mut();
        let d = guard.get_or_insert_with(|| Dfa::new(true, p.insts.len()));
        let st = d.init(p, flags_at(t, from));
        let mut found = None;
        d.drive(p, st, t.from(from), t.size(), false, &mut |pos| {
            found = Some(pos);
            true
        });
        found
    }

    /// The match that starts leftmost at or after `from`, and of those the longest.
    fn leftmost<T: Text + ?Sized>(&self, p: &Prog, t: &T, from: usize) -> Option<(usize, usize)> {
        if from > t.size() {
            return None;
        }
        let first_end = self.any(p, t, from)?;
        let mut guard = self.fix.borrow_mut();
        let d = guard.get_or_insert_with(|| Dfa::new(false, p.insts.len()));
        let mut start = from;
        loop {
            let st = d.init(p, flags_at(t, start));
            let mut last = None;
            d.drive(p, st, t.from(start), t.size(), true, &mut |pos| {
                last = Some(pos);
                false
            });
            if let Some(end) = last {
                return Some((start, end));
            }
            if start >= first_end {
                return None;
            }
            start = t.after(start);
        }
    }

    /// The leftmost-longest match in a string, as byte positions.
    pub fn span(&self, s: &str, from: usize) -> Option<(usize, usize)> {
        match self.prog() {
            Some(p) => self.leftmost(p, s, from),
            None => {
                // by characters, for the backtracker
                let chars: Vec<char> = s.chars().collect();
                let at = s[..from].chars().count();
                let (a, b) = self.find(&chars, at)?[0]?;
                let byte = |n: usize| chars[..n].iter().map(|c| c.len_utf8()).sum::<usize>();
                Some((byte(a), byte(b)))
            }
        }
    }

    /// The first match at or after `from`: the leftmost, and of those the longest.
    pub fn find(&self, s: &[char], from: usize) -> Option<Caps> {
        let m = Matcher { s, icase: self.icase };
        let mut caps: Caps = vec![None; self.groups + 1];
        if let Some(p) = self.prog() {
            let (a, b) = self.leftmost(p, s, from)?;
            if self.groups > 0 {
                // the groups of that match, from the backtracker held to the same ends
                m.step(&self.node, a, &mut caps, &mut |j, _| j == b);
            }
            caps[0] = Some((a, b));
            return Some(caps);
        }
        for start in from..=s.len() {
            if let Some(c) = self.first {
                if s.get(start) != Some(&c) {
                    continue;
                }
            }
            let mut end = None;
            if m.step(&self.node, start, &mut caps, &mut |j, _| {
                end = Some(j);
                true
            }) {
                caps[0] = Some((start, end.unwrap_or(start)));
                return Some(caps);
            }
            caps.iter_mut().for_each(|c| *c = None);
        }
        None
    }

    pub fn is_match(&self, s: &str) -> bool {
        match self.prog() {
            Some(p) => self.any(p, s, 0).is_some(),
            None => {
                let chars: Vec<char> = s.chars().collect();
                self.find(&chars, 0).is_some()
            }
        }
    }
}

/// A sed replacement with `&` and `\1`..`\9` filled in.
pub fn substitute(replacement: &[char], s: &[char], caps: &Caps, out: &mut String) {
    let group = |n: usize, out: &mut String| {
        if let Some(Some((a, b))) = caps.get(n) {
            out.extend(&s[*a..*b]);
        }
    };
    let mut i = 0;
    while i < replacement.len() {
        match replacement[i] {
            '&' => group(0, out),
            '\\' if i + 1 < replacement.len() => {
                i += 1;
                match replacement[i] {
                    d @ '0'..='9' => group(d as usize - '0' as usize, out),
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    c => out.push(c),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pat: &str, text: &str) -> Option<String> {
        let re = Regex::new(pat, true, false).unwrap();
        let s: Vec<char> = text.chars().collect();
        re.find(&s, 0).map(|c| {
            let (a, b) = c[0].unwrap();
            s[a..b].iter().collect()
        })
    }

    #[test]
    fn extended() {
        assert_eq!(m("a+b", "xaaab").as_deref(), Some("aaab"));
        assert_eq!(m("^ab$", "ab").as_deref(), Some("ab"));
        assert_eq!(m("^ab$", "abc"), None);
        assert_eq!(m("(foo|ba+r)x", "a baaarx").as_deref(), Some("baaarx"));
        assert_eq!(m("[0-9]{2,3}", "a1234").as_deref(), Some("123"));
        assert_eq!(m("[[:alpha:]_]+", "12 ab_c 3").as_deref(), Some("ab_c"));
        assert_eq!(m(r"\bcat\b", "concat cat").as_deref(), Some("cat"));
        // POSIX: the longest of the leftmost, whatever the order of the branches
        assert_eq!(m("a.*?c", "abcabc").as_deref(), Some("abcabc"));
        assert_eq!(m("foo|foobar", "a foobar").as_deref(), Some("foobar"));
        assert_eq!(m("x|xy|xyz+", "wxyzzz").as_deref(), Some("xyzzz"));
        assert_eq!(m("^$", "").as_deref(), Some(""));
        assert_eq!(m("^b|c$", "abc").as_deref(), Some("c"));
        assert_eq!(m(r"\bb\w*", "ab bcd").as_deref(), Some("bcd"));
        assert_eq!(m(r"\Bb", "b ab").as_deref(), Some("b"));
        assert_eq!(m("é+", "caféé!").as_deref(), Some("éé"));
        assert_eq!(m("(a|ab)(c|bcd)(d*)", "abcd").as_deref(), Some("abcd"));
        assert_eq!(m("a{2,3}$", "aaaa").as_deref(), Some("aaa"));
        assert_eq!(m("[0-9]+$", "12 345"), Some("345".to_string()));
        assert_eq!(m("a.*c", "abcabc").as_deref(), Some("abcabc"));
        assert_eq!(m(r"(a)(b)?\1", "aa").as_deref(), Some("aa"));
        assert_eq!(m("x*", "abc").as_deref(), Some(""));
        assert_eq!(m(r"\d+\.\d+", "v 10.25 ").as_deref(), Some("10.25"));
        assert_eq!(m("[^a-c]+", "abcxyz").as_deref(), Some("xyz"));
        assert_eq!(m("(ab)*c", "ababc").as_deref(), Some("ababc"));
        assert_eq!(m("a{2}", "a{2}"), None);
        assert_eq!(m("a{x", "a{x").as_deref(), Some("a{x"));
        assert!(Regex::new("(a", true, false).is_err());
        assert!(Regex::new("[a", true, false).is_err());
    }

    #[test]
    fn basic_and_case() {
        let re = Regex::new(r"a\(b\|c\)\+d", false, false).unwrap();
        assert!(re.is_match("xabcbd"));
        assert!(!re.is_match("ad"));
        let plain = Regex::new("a+b(c)", false, false).unwrap();
        assert!(plain.is_match("a+b(c)"));
        assert!(!plain.is_match("aab"));
        assert!(Regex::new("HeLLo", true, true).unwrap().is_match("say hello"));
        assert!(Regex::new("[a-z]+", true, true).unwrap().is_match("ABC"));
        assert!(Regex::fixed("a.b", false).is_match("xa.b"));
        assert!(!Regex::fixed("a.b", false).is_match("xaxb"));
    }

    #[test]
    fn replacement() {
        let re = Regex::new(r"(\w+)@(\w+)", true, false).unwrap();
        let s: Vec<char> = "mail bob@site now".chars().collect();
        let caps = re.find(&s, 0).unwrap();
        let mut out = String::new();
        let rep: Vec<char> = r"[\2:\1:&:\&]".chars().collect();
        substitute(&rep, &s, &caps, &mut out);
        assert_eq!(out, "[site:bob:bob@site:&]");
    }

    #[test]
    fn long_lines_do_not_overflow() {
        let text = "a".repeat(200_000) + "b";
        assert!(Regex::new(".*b", true, false).unwrap().is_match(&text));
        assert!(Regex::new("[a-z]+b$", true, false).unwrap().is_match(&text));
    }
}
