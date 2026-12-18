//! The regular-expression engine of grep, sed, awk, find and less: the POSIX syntaxes with GNU's additions
//! (and `\d`), and Perl's for `grep -P`.
//!
//! A pattern is compiled to a small program. Whether and where it matches is found by running the program
//! as an automaton, in time that grows with the text and not with its choices; which group matched what,
//! or Perl's idea of which match comes first, is then settled inside the span that was found, where no
//! place is looked at twice. Nothing here calls itself once for each character: a panic or a full stack
//! would take the whole shell with it. Patterns with back-references or with Perl's look around need a
//! search that can take very long; that one is kept to a budget, and says so when it runs out.

mod bytes;
mod parse;
mod perl;

pub use bytes::{bytes, text, Enc, Piece};
pub use parse::{lower, upper, Lines, Syntax};

use parse::{is_word, At, Node, Set};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where each group matched; index 0 is the whole match.
pub type Caps = Vec<Option<(usize, usize)>>;

/// A search was given up. The command that asked must not take "no match" for an answer then.
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// Did a search give up since this was last asked? Then this is what to say.
pub fn gave_up() -> Option<&'static str> {
    (GAVE_UP.load(Ordering::Relaxed) && GAVE_UP.swap(false, Ordering::Relaxed))
        .then_some("the pattern takes too long to match against a line this long")
}

/// Where the machine's stack ends: the lowest address of the stretch that is set aside for it.
pub fn stack_low() -> usize {
    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn VirtualQuery(address: *const core::ffi::c_void, info: *mut core::ffi::c_void, size: usize) -> usize;
    }
    // MEMORY_BASIC_INFORMATION: its second word is where the stretch that the address lies in begins
    let mut info = [0usize; 8];
    let here = info.as_ptr() as usize;
    let got = unsafe { VirtualQuery(here as *const _, info.as_mut_ptr().cast(), std::mem::size_of_val(&info)) };
    // no answer: as if a quarter of a megabyte were left
    if got == 0 || info[1] == 0 || info[1] > here {
        here.saturating_sub(256 * 1024)
    } else {
        info[1]
    }
}

/// Where the stack has come to.
#[inline(always)]
pub fn stack_here() -> usize {
    let here = 0u8;
    &here as *const u8 as usize
}

/// Whether reading a pattern has taken as much of the stack as it may. Brackets inside brackets are read
/// by functions that call themselves, and the program is made from the tree by others that go as deep
/// again; so reading may take half of what there was when it began (`top`), less what Windows keeps back.
/// The answer no longer depends on a pattern being compiled with a megabyte to spare: awk makes them at
/// the bottom of its own calls.
fn cramped(top: usize, low: &mut usize) -> bool {
    if *low == 0 {
        *low = stack_low();
    }
    let here = stack_here();
    let left = here.saturating_sub(*low + 32 * 1024);
    left == 0 || top.saturating_sub(here) > left
}

pub struct Regex {
    prog: Prog,
    /// for a pattern that is beyond the automaton: the same without what makes it so. It matches at least
    /// wherever the real one does, and so rules out most of the text quickly.
    loose: Option<Prog>,
    groups: usize,
    /// Perl's rule: of the matches at one place the first to be found, not the longest
    perl: bool,
    /// the text every match begins with, for skipping ahead to it
    prefix: String,
    /// the pattern is that text and nothing more
    literal: bool,
    /// the automaton's remembered states: one set for "is there a match anywhere", one for "how far does
    /// a match that starts here go"
    scan: RefCell<Option<Dfa>>,
    fix: RefCell<Option<Dfa>>,
    /// room for the other search, kept from one line to the next
    room: RefCell<Room>,
}

// ---- the program -------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Inst {
    Char(char),
    /// a letter in either case, given in lower case
    Fold(char),
    Any,
    /// any character but the newline
    Line,
    Set(u32),
    /// go on at both; the first is tried first
    Split(u32, u32),
    Jmp(u32),
    At(At),
    Open(u32),
    Close(u32),
    /// the same around a copy that may be left out: if it matches nothing, what the group held is put back
    OpenSpare(u32),
    CloseSpare(u32),
    Back(u32, bool),
    /// loops over something that can be empty: note where a turn begins, and leave after an empty one
    Mark(u32),
    Loop(u32, u32),
    /// a pattern of its own follows, up to its Match: is it there (or not there)? `Some(n)`: n characters back
    Around(Option<u16>, bool, u32),
    Atomic(u32),
    Keep,
    Match,
}

impl Inst {
    /// Takes one character, whatever the rest of the program does.
    fn single(self) -> bool {
        matches!(self, Inst::Char(_) | Inst::Fold(_) | Inst::Any | Inst::Line | Inst::Set(_))
    }
}

/// The most instructions a pattern may come to.
const PROG_LIMIT: usize = 100_000;
const NONE: u32 = u32::MAX;

struct Prog {
    insts: Vec<Inst>,
    sets: Vec<Rc<Set>>,
    /// instructions that can be come to in more than one way are numbered: the search notes those
    joints: Vec<u32>,
    joint_count: usize,
    /// for Perl's rules: the Loop that ends the innermost loop an instruction is in
    loops: Vec<u32>,
    /// and how many numbers a joint has, one for each count of loops whose turn has taken nothing yet
    levels: u32,
    /// groups that a back-reference asks for
    refs: Vec<u32>,
    groups: usize,
    /// one more for each Mark
    marks: usize,
    /// what the pattern asks of the character before a place
    words: bool,
    lines: bool,
    /// Perl's rules: a word character is an ASCII one, and the branches and copies have its order
    perl: bool,
    loose: bool,
    limit: usize,
    /// inside a further copy of something repeated
    further: bool,
}

impl Prog {
    fn new(node: &Node, groups: usize, perl: bool, loose: bool, limit: usize) -> Option<Prog> {
        let mut p = Prog {
            insts: Vec::new(),
            sets: Vec::new(),
            joints: Vec::new(),
            loops: Vec::new(),
            levels: 1,
            joint_count: 0,
            refs: Vec::new(),
            groups,
            marks: 0,
            words: false,
            lines: false,
            perl,
            loose,
            limit,
            further: false,
        };
        if !p.emit(node) {
            return None;
        }
        if !p.refs.is_empty() {
            // (a|)+\1 may mean the last turn, the empty one
            for i in p.insts.iter_mut() {
                match *i {
                    Inst::OpenSpare(g) => *i = Inst::Open(g),
                    Inst::CloseSpare(g) => *i = Inst::Close(g),
                    _ => {}
                }
            }
        }
        p.insts.push(Inst::Match);
        p.number();
        Some(p)
    }

    fn number(&mut self) {
        self.joints = vec![NONE; self.insts.len()];
        for k in 0..self.insts.len() {
            match self.insts[k] {
                Inst::Split(..) => self.joints[k] = 0,
                Inst::Jmp(to) => self.joints[to as usize] = 0,
                Inst::Loop(_, head) => {
                    self.joints[head as usize] = 0;
                    self.joints[k + 1] = 0;
                }
                _ => {}
            }
        }
        self.loops = vec![NONE; if self.perl { self.insts.len() } else { 0 }];
        for k in 0..self.loops.len() {
            if let Inst::Loop(_, head) = self.insts[k] {
                // the inner ones come first and keep what is theirs
                self.loops[head as usize + 1..=k].iter_mut().filter(|l| **l == NONE).for_each(|l| *l = k as u32);
            }
        }
        let depth = |k: usize| std::iter::successors(Some(self.loops[k]), |l| self.outer(*l)).take_while(|l| *l != NONE).count();
        self.levels = 1 + (0..self.loops.len()).map(depth).max().unwrap_or(0) as u32;
        self.joint_count = 0;
        for j in self.joints.iter_mut().filter(|j| **j != NONE) {
            *j = self.joint_count as u32;
            self.joint_count += self.levels as usize;
        }
    }

    fn here(&self) -> u32 {
        self.insts.len() as u32
    }

    /// A place for an instruction that is known only later.
    fn hole(&mut self) -> usize {
        self.insts.push(Inst::Match);
        self.insts.len() - 1
    }

    fn at(&mut self, a: At) {
        self.words |= matches!(a, At::Word | At::NotWord | At::WordStart | At::WordEnd | At::Clear | At::ClearAfter);
        self.lines |= matches!(a, At::LineStart | At::LineEnd);
        self.insts.push(Inst::At(a));
    }

    /// Add the instructions for a node; false when that is too many.
    fn emit(&mut self, n: &Node) -> bool {
        if self.insts.len() > self.limit {
            return false;
        }
        match n {
            Node::Char(c, fold) => self.insts.push(if *fold && cased(*c) { Inst::Fold(lower(*c)) } else { Inst::Char(*c) }),
            Node::Any(all) => self.insts.push(if *all { Inst::Any } else { Inst::Line }),
            Node::Set(set) => {
                // the copies of a repeated set share one
                let known = self.sets.iter().rev().take(8).position(|s| Rc::ptr_eq(s, set));
                let k = known.map_or(self.sets.len(), |back| self.sets.len() - 1 - back);
                if known.is_none() {
                    self.sets.push(set.clone());
                }
                self.insts.push(Inst::Set(k as u32));
            }
            Node::At(a) => self.at(*a),
            Node::Group(inner, n) => {
                self.insts.push(Inst::Open(*n as u32));
                let good = self.emit(inner);
                self.insts.push(Inst::Close(*n as u32));
                return good;
            }
            Node::Cat(items) => return items.iter().all(|i| self.emit(i)),
            Node::Alt(branches) => return self.branches(branches),
            Node::Repeat(inner, min, max, greedy) => return self.repeat(inner, *min, *max, *greedy),
            Node::Backref(..) if self.loose => {
                // anything at all
                let at = self.here();
                self.insts.extend([Inst::Split(at + 1, at + 3), Inst::Any, Inst::Jmp(at)]);
            }
            Node::Backref(n, fold) => {
                if !self.refs.contains(&(*n as u32)) {
                    self.refs.push(*n as u32);
                }
                self.insts.push(Inst::Back(*n as u32, *fold));
            }
            Node::Around { .. } | Node::Keep if self.loose => {}
            Node::Atomic(inner) if self.loose => return self.emit(inner),
            Node::Around { inner, behind, negated } => {
                let Ok(behind) = behind.map(u16::try_from).transpose() else { return false };
                let hole = self.hole();
                let good = self.emit(inner);
                self.insts.push(Inst::Match);
                self.insts[hole] = Inst::Around(behind, *negated, self.here());
                return good;
            }
            Node::Atomic(inner) => {
                let hole = self.hole();
                let good = self.emit(inner);
                self.insts.push(Inst::Match);
                self.insts[hole] = Inst::Atomic(self.here());
                return good;
            }
            Node::Keep => self.insts.push(Inst::Keep),
        }
        true
    }

    fn branches(&mut self, branches: &[Node]) -> bool {
        // the order they are tried in. GNU has an empty first branch wait for the second.
        let mut order: Vec<&Node> = branches.iter().collect();
        if !self.perl && order.len() > 1 && order[0].is_empty() {
            order.swap(0, 1);
        }
        let mut jumps = Vec::new();
        for (k, b) in order.iter().enumerate() {
            if k + 1 == order.len() {
                if !self.emit(b) {
                    return false;
                }
                break;
            }
            let split = self.hole();
            if !self.emit(b) {
                return false;
            }
            jumps.push(self.hole());
            self.insts[split] = Inst::Split(split as u32 + 1, self.here());
        }
        for j in jumps {
            self.insts[j] = Inst::Jmp(self.here());
        }
        true
    }

    fn repeat(&mut self, inner: &Node, min: u32, max: u32, greedy: bool) -> bool {
        let fork = |into: u32, past: u32| if greedy { Inst::Split(into, past) } else { Inst::Split(past, into) };
        for k in 0..min {
            let before = self.insts.len();
            if !self.copy(inner, k > 0 && max == u32::MAX, k > 0) {
                return false;
            }
            if self.insts.len() == before {
                return true; // nothing, however often
            }
        }
        if max == u32::MAX {
            let head = self.hole();
            let mark = (!self.loose && inner.nullable()).then_some(self.marks as u32);
            if let Some(m) = mark {
                self.marks += 1;
                self.insts.push(Inst::Mark(m));
            }
            if !self.copy(inner, mark.is_some(), min > 0) {
                return false;
            }
            self.insts.push(mark.map_or(Inst::Jmp(head as u32), |m| Inst::Loop(m, head as u32)));
            self.insts[head] = fork(head as u32 + 1, self.here());
            return true;
        }
        let extra = (max - min) as usize;
        if self.insts.len() + extra > self.limit {
            return false;
        }
        if self.perl {
            // x{0,3} as (x(x(x)?)?)?
            let mut holes = Vec::new();
            for _ in 0..extra {
                holes.push(self.hole());
                if !self.emit(inner) {
                    return false;
                }
            }
            for h in holes {
                self.insts[h] = fork(h as u32 + 1, self.here());
            }
            return true;
        }
        // ((x?x)?x)?, as GNU has it: as many as can be comes before what each of them takes
        let first = self.insts.len();
        for _ in 0..extra {
            self.hole();
        }
        for k in 0..extra {
            if !self.copy(inner, k == 0, min > 0 || k > 0) {
                return false;
            }
            // without this copy and those before it: go on with the next
            let hole = first + extra - 1 - k;
            self.insts[hole] = fork(hole as u32 + 1, self.here());
        }
        true
    }

    /// One of the copies that a count makes. GNU's library lets a group keep what it held when the first copy
    /// that may be left out (`spare`) matches nothing, and forgets about that inside `further` copies.
    fn copy(&mut self, inner: &Node, spare: bool, further: bool) -> bool {
        let outer = self.further;
        self.further |= further;
        let good = match inner {
            Node::Group(body, n) if spare && !outer && !self.perl => {
                self.insts.push(Inst::OpenSpare(*n as u32));
                let good = self.emit(body);
                self.insts.push(Inst::CloseSpare(*n as u32));
                good
            }
            _ => self.emit(inner),
        };
        self.further = outer;
        good
    }

    /// Put a condition before everything and another after it.
    fn wrap(&mut self, before: At, after: At) {
        for i in self.insts.iter_mut() {
            match i {
                Inst::Split(a, b) => {
                    *a += 1;
                    *b += 1;
                }
                Inst::Jmp(a) | Inst::Loop(_, a) | Inst::Around(_, _, a) | Inst::Atomic(a) => *a += 1,
                _ => {}
            }
        }
        self.insts.pop();
        self.at(before);
        self.insts.rotate_right(1);
        self.at(after);
        self.insts.push(Inst::Match);
        self.number();
    }

    /// The loop around the one that the Loop at `end` closes: what follows a loop is in the next one out.
    fn outer(&self, end: u32) -> Option<u32> {
        (end != NONE).then(|| self.loops.get(end as usize + 1).copied().unwrap_or(NONE))
    }

    fn word(&self, c: char) -> bool {
        if self.perl {
            c.is_ascii_alphanumeric() || c == '_'
        } else {
            is_word(c)
        }
    }

    #[inline]
    fn takes(&self, inst: Inst, c: char) -> bool {
        match inst {
            Inst::Char(x) => c == x,
            Inst::Fold(x) => lower(c) == x,
            Inst::Any => true,
            Inst::Line => c != '\n',
            Inst::Set(k) => self.sets[k as usize].takes(c),
            _ => false,
        }
    }
}

fn cased(c: char) -> bool {
    lower(c) != c || upper(c) != c
}

/// What is known about a place: what stands on either side of it.
#[derive(Clone, Copy)]
struct Ctx {
    start: bool,
    end: bool,
    word_before: bool,
    word_after: bool,
    line_before: bool,
    line_after: bool,
}

impl Ctx {
    fn holds(self, a: At) -> bool {
        match a {
            At::Start => self.start,
            At::End => self.end,
            At::LineStart => self.start || self.line_before,
            At::LineEnd => self.end || self.line_after,
            At::Word => self.word_before != self.word_after,
            At::NotWord => self.word_before == self.word_after,
            At::WordStart => !self.word_before && self.word_after,
            At::WordEnd => self.word_before && !self.word_after,
            At::Clear => !self.word_before,
            At::ClearAfter => !self.word_after,
        }
    }
}

// ---- the text ----------------------------------------------------------------------------------------

/// Text the engine can walk: a string (positions are bytes) or characters (positions are indexes).
pub trait Text {
    fn size(&self) -> usize;
    /// How much of the text a character takes up.
    fn width(c: char) -> usize;
    fn before(&self, i: usize) -> Option<char>;
    /// The character at `i`, and where the next one is.
    fn at(&self, i: usize) -> Option<(char, usize)>;
    fn from(&self, i: usize) -> impl Iterator<Item = (usize, char)>;
    /// Where a piece of plain text is, at or after `i`, and where it ends.
    fn seek(&self, what: &str, i: usize) -> Option<(usize, usize)>;
}

impl Text for str {
    fn size(&self) -> usize {
        self.len()
    }
    fn width(c: char) -> usize {
        c.len_utf8()
    }
    fn before(&self, i: usize) -> Option<char> {
        self[..i].chars().next_back()
    }
    #[inline]
    fn at(&self, i: usize) -> Option<(char, usize)> {
        match self.as_bytes().get(i) {
            None => None,
            Some(b) if b.is_ascii() => Some((*b as char, i + 1)),
            Some(_) => self[i..].chars().next().map(|c| (c, i + c.len_utf8())),
        }
    }
    fn from(&self, i: usize) -> impl Iterator<Item = (usize, char)> {
        self[i..].char_indices().map(move |(k, c)| (i + k, c))
    }
    fn seek(&self, what: &str, i: usize) -> Option<(usize, usize)> {
        let rest = self.get(i..)?;
        let mut c = what.chars();
        // one character by itself has a quicker way
        let k = match (c.next(), c.next()) {
            (Some(one), None) => rest.find(one),
            _ => rest.find(what),
        }?;
        Some((i + k, i + k + what.len()))
    }
}

impl Text for [char] {
    fn size(&self) -> usize {
        self.len()
    }
    fn width(_: char) -> usize {
        1
    }
    fn before(&self, i: usize) -> Option<char> {
        i.checked_sub(1).map(|k| self[k])
    }
    fn at(&self, i: usize) -> Option<(char, usize)> {
        self.get(i).map(|&c| (c, i + 1))
    }
    fn from(&self, i: usize) -> impl Iterator<Item = (usize, char)> {
        self[i..].iter().enumerate().map(move |(k, &c)| (i + k, c))
    }
    fn seek(&self, what: &str, i: usize) -> Option<(usize, usize)> {
        let n = what.chars().count();
        let k = (i..(self.len() + 1).saturating_sub(n)).find(|&k| what.chars().eq(self[k..k + n].iter().copied()))?;
        Some((k, k + n))
    }
}

// ---- the automaton -----------------------------------------------------------------------------------
//
// The program is run as a DFA whose states are built as the text asks for them and then remembered, so a
// line costs one table lookup per character whatever the pattern. It gives what POSIX asks for: of the
// matches that start leftmost, the longest. `^ $ \b` are settled when the next character is seen, so they
// need no second pass.

const STATE_LIMIT: usize = 1500;
/// and the most places all of those states may add up to
const PLACE_LIMIT: usize = 2_000_000;
/// on a transition: a match ended just before this character
const HIT: u32 = 1 << 31;
/// on a state: the character before was a word character / nothing has been read yet / it was a newline
const WORD: u8 = 1;
const AT0: u8 = 2;
const NL: u8 = 4;
const WIDE: usize = 64;

struct State {
    pcs: Rc<[u32]>,
    flags: u8,
    next: Box<[u32; 128]>,
    /// the same for characters past ASCII, as they come up
    wide: Vec<(char, u32)>,
    /// does the text ending here make a match: 0 not worked out, 1 no, 2 yes
    end: u8,
}

struct Dfa {
    /// a match may start anywhere: the start of the pattern is re-entered at every character
    unanchored: bool,
    states: Vec<State>,
    index: HashMap<(Rc<[u32]>, u8), u32>,
    places: usize,
    inits: [u32; 8],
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
            places: 0,
            inits: [NONE; 8],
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

    /// Everything reachable from `pc` without reading a character. With a `ctx` the places met on the way
    /// are settled; without one they stay in the set, to be settled when more is known.
    fn add(&mut self, p: &Prog, pc: u32, ctx: Option<Ctx>, into: &mut Vec<u32>) {
        self.stack.push(pc);
        while let Some(pc) = self.stack.pop() {
            if self.mark[pc as usize] == self.gen {
                continue;
            }
            self.mark[pc as usize] = self.gen;
            match p.insts[pc as usize] {
                Inst::Split(a, b) => {
                    self.stack.push(b);
                    self.stack.push(a);
                }
                Inst::Jmp(a) | Inst::Loop(_, a) => self.stack.push(a),
                Inst::Open(_) | Inst::Close(_) | Inst::OpenSpare(_) | Inst::CloseSpare(_) | Inst::Mark(_) => self.stack.push(pc + 1),
                Inst::At(a) => match ctx {
                    None => into.push(pc),
                    Some(c) if c.holds(a) => self.stack.push(pc + 1),
                    Some(_) => {}
                },
                _ => into.push(pc),
            }
        }
    }

    /// The state for a set of places; `true` when the memory was full and has been emptied for it.
    fn intern(&mut self, pcs: &mut [u32], flags: u8) -> (u32, bool) {
        pcs.sort_unstable();
        let key: (Rc<[u32]>, u8) = ((&*pcs).into(), flags);
        if let Some(&id) = self.index.get(&key) {
            return (id, false);
        }
        let flushed = self.states.len() >= STATE_LIMIT || self.places > PLACE_LIMIT;
        if flushed {
            self.states.clear();
            self.index.clear();
            self.places = 0;
            self.inits = [NONE; 8];
        }
        let id = self.states.len() as u32;
        self.places += key.0.len();
        self.states.push(State { pcs: key.0.clone(), flags, next: Box::new([NONE; 128]), wide: Vec::new(), end: 0 });
        self.index.insert(key, id);
        (id, flushed)
    }

    fn init(&mut self, p: &Prog, flags: u8) -> u32 {
        if self.inits[flags as usize] == NONE {
            self.fresh();
            let mut set = Vec::new();
            self.add(p, 0, None, &mut set);
            let id = self.intern(&mut set, flags).0;
            self.inits[flags as usize] = id;
        }
        self.inits[flags as usize]
    }

    /// The places of state `st` once it is known that `c` comes next (or nothing does), in `scratch`; true
    /// when one of them is the end of the pattern.
    fn settle(&mut self, p: &Prog, st: u32, c: Option<char>) -> bool {
        let ctx = ctx_of(p, self.states[st as usize].flags, c);
        let pcs = self.states[st as usize].pcs.clone();
        let mut settled = std::mem::take(&mut self.scratch);
        settled.clear();
        self.fresh();
        for &pc in pcs.iter() {
            self.add(p, pc, Some(ctx), &mut settled);
        }
        let hit = settled.iter().any(|&pc| matches!(p.insts[pc as usize], Inst::Match));
        self.scratch = settled;
        hit
    }

    /// From state `st` over the character `c`: the next state, with HIT when a match ended before `c`.
    fn step(&mut self, p: &Prog, st: u32, c: char) -> u32 {
        let hit = self.settle(p, st, Some(c));
        let settled = std::mem::take(&mut self.scratch);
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
        let (id, flushed) = self.intern(&mut next, flags_after(p, c));
        let t = id | if hit { HIT } else { 0 };
        if !flushed {
            let from = &mut self.states[st as usize];
            if (c as u32) < 128 {
                from.next[c as usize] = t;
            } else {
                if from.wide.is_empty() {
                    from.wide = vec![('\0', NONE); WIDE];
                }
                from.wide[c as usize % WIDE] = (c, t);
            }
        }
        t
    }

    /// Does the text ending in state `st` make a match?
    fn at_end(&mut self, p: &Prog, st: u32) -> bool {
        if self.states[st as usize].end == 0 {
            let hit = self.settle(p, st, None);
            self.states[st as usize].end = if hit { 2 } else { 1 };
        }
        self.states[st as usize].end == 2
    }

    /// Feed characters from state `st`. `hit` is told each place a match ends, and says whether that is
    /// enough. `whole`: the run is one attempt from a fixed start, and is over when nothing can follow.
    /// Returns how far it read.
    fn drive(
        &mut self,
        p: &Prog,
        mut st: u32,
        text: impl Iterator<Item = (usize, char)>,
        end: usize,
        whole: bool,
        hit: &mut dyn FnMut(usize) -> bool,
    ) -> usize {
        for (pos, c) in text {
            let from = &self.states[st as usize];
            let known = if (c as u32) < 128 {
                from.next[c as usize]
            } else {
                from.wide.get(c as usize % WIDE).filter(|w| w.0 == c).map_or(NONE, |w| w.1)
            };
            let t = if known == NONE { self.step(p, st, c) } else { known };
            if t & HIT != 0 && hit(pos) {
                return pos;
            }
            st = t & !HIT;
            if whole && self.states[st as usize].pcs.is_empty() {
                return pos;
            }
        }
        if self.at_end(p, st) {
            hit(end);
        }
        end
    }
}

fn flags_after(p: &Prog, c: char) -> u8 {
    if p.words && p.word(c) {
        WORD
    } else if p.lines && c == '\n' {
        NL
    } else {
        0
    }
}

fn flags_at<T: Text + ?Sized>(p: &Prog, t: &T, i: usize) -> u8 {
    t.before(i).map_or(AT0, |c| flags_after(p, c))
}

fn ctx_of(p: &Prog, flags: u8, next: Option<char>) -> Ctx {
    Ctx {
        start: flags & AT0 != 0,
        end: next.is_none(),
        word_before: flags & WORD != 0,
        word_after: p.words && next.is_some_and(|c| p.word(c)),
        line_before: flags & NL != 0,
        line_after: next == Some('\n'),
    }
}

/// The leftmost match at or after `from` and its longest end, with all starts followed at once. Slower
/// than the automaton for each character, but it never goes back.
fn sweep<T: Text + ?Sized>(p: &Prog, t: &T, from: usize) -> Option<(usize, usize)> {
    let mut mark = vec![0usize; p.insts.len()];
    let mut turn = 0;
    let mut stack: Vec<u32> = Vec::new();
    // where we are in the program and where that attempt began, earliest first
    let mut now: Vec<(u32, usize)> = Vec::new();
    let mut next: Vec<(u32, usize)> = Vec::new();
    let mut best: Option<(usize, usize)> = None;
    let mut pos = from;
    let mut flags = flags_at(p, t, from);
    loop {
        if best.is_none() {
            now.push((0, pos));
        }
        if now.is_empty() || (turn & 0xFFF == 0xFFF && super::interrupted()) {
            return best;
        }
        let here = t.at(pos);
        let c = here.map(|h| h.0);
        let ctx = ctx_of(p, flags, c);
        turn += 1;
        next.clear();
        for &(pc, start) in &now {
            if best.is_some_and(|b| b.0 < start) {
                break;
            }
            stack.push(pc);
            while let Some(pc) = stack.pop() {
                if mark[pc as usize] == turn {
                    continue;
                }
                mark[pc as usize] = turn;
                match p.insts[pc as usize] {
                    Inst::Split(a, b) => stack.extend([b, a]),
                    Inst::Jmp(a) | Inst::Loop(_, a) => stack.push(a),
                    Inst::Open(_) | Inst::Close(_) | Inst::OpenSpare(_) | Inst::CloseSpare(_) | Inst::Mark(_) => stack.push(pc + 1),
                    Inst::At(a) if ctx.holds(a) => stack.push(pc + 1),
                    Inst::Match => best = Some((start, pos)),
                    inst if c.is_some_and(|c| p.takes(inst, c)) => next.push((pc + 1, start)),
                    _ => {}
                }
            }
        }
        std::mem::swap(&mut now, &mut next);
        let Some((c, after)) = here else { return best };
        flags = flags_after(p, c);
        pos = after;
    }
}

// ---- the search --------------------------------------------------------------------------------------
//
// One path through the program at a time, the likeliest first, with a list of the turnings not taken. It
// says which group matched what. Without back-references a place in the program at a place in the text has
// but one future: it is noted, and never tried again.

/// How many steps a search with back-references may take for one match.
const STEPS: u64 = 60_000_000;
/// the most turnings to keep (16 bytes each)
const JOBS: usize = 8_000_000;
/// the most notes of places already tried, where they are not bits
const NOTES: usize = 1 << 20;
/// the most bits, in words of 64
const WORDS: u64 = 1 << 24;
const UNSET: usize = usize::MAX;

enum Job {
    Try(u32, usize),
    /// put a slot back to what it held
    Put(u32, usize),
    /// put back the number that stands for the group values
    Values(u64),
    /// a run of single characters may give one back: where it goes on, and the first place it may end...
    Less(u32, usize),
    /// ...and where it ends now (always just under its Less)
    Now(usize),
}

#[derive(Default)]
struct Room {
    jobs: Vec<Job>,
    /// for each group where it starts and ends; the same again for the spare copies; then the marks
    slots: Vec<usize>,
    bits: Vec<u64>,
    notes: Vec<Note>,
    noted: usize,
    turn: u32,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Note {
    values: u64,
    pos: usize,
    joint: u32,
    turn: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Goal {
    /// a match that ends at the end of the stretch
    Whole,
    First,
    Longest,
}

/// Every bit of the result hangs on every bit of `x`.
fn mix(x: u64) -> u64 {
    let x = (x ^ x >> 30).wrapping_add(0x9E37_79B9_7F4A_7C15).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ x >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ x >> 31
}

struct Search<'a, T: Text + ?Sized> {
    p: &'a Prog,
    t: &'a T,
    room: &'a mut Room,
    /// the stretch of text being searched
    from: usize,
    to: usize,
    /// places tried are bits; otherwise they are notes with the group values in them
    plain: bool,
    /// a number made from the values of the groups that are asked for, and whose notes these are
    values: u64,
    owner: u64,
    owners: u64,
    steps: u64,
    /// when to look at the clock, so to speak
    check: u64,
    over: bool,
}

impl<'a, T: Text + ?Sized> Search<'a, T> {
    fn new(p: &'a Prog, t: &'a T, room: &'a mut Room, from: usize, to: usize, plain: bool) -> Search<'a, T> {
        let mut over = false;
        if plain {
            let words = (p.joint_count as u64 * (to - from + 1) as u64).div_ceil(64);
            over = words > WORDS;
            room.bits.clear();
            room.bits.resize(if over { 0 } else { words as usize }, 0);
        } else {
            room.turn = room.turn.wrapping_add(1);
            if room.turn == 0 || room.notes.is_empty() {
                room.notes.clear();
                room.notes.resize(1 << 10, Note::default());
                room.turn = 1;
            }
            room.noted = 0;
        }
        if over {
            GAVE_UP.store(true, Ordering::Relaxed);
        }
        Search { p, t, room, from, to, plain, values: 0, owner: 0, owners: 0, steps: 0, check: 1 << 16, over }
    }

    /// One attempt from `pos`: where it ends. The slots then say what the groups are.
    fn attempt(&mut self, pos: usize, goal: Goal) -> Option<usize> {
        self.room.jobs.clear();
        self.room.slots.clear();
        self.room.slots.resize(4 * (self.p.groups + 1) + self.p.marks, UNSET);
        self.room.slots[0] = pos;
        self.values = 0;
        let end = self.run(0, pos, goal)?;
        self.room.slots[1] = end;
        // \K inside a look ahead can put the start past the end
        self.room.slots[0] = self.room.slots[0].min(end);
        Some(end)
    }

    fn copy(&self, caps: &mut Caps) {
        caps.clear();
        caps.extend(
            self.room.slots[..2 * (self.p.groups + 1)]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| (s[1] != UNSET && s[0] <= s[1]).then_some((s[0], s[1]))),
        );
    }

    fn look_up(&mut self) {
        self.check = self.steps + (1 << 16);
        // the command looks at Ctrl+C too, and will not take this for an answer
        self.over |= super::interrupted();
        if (!self.plain && self.steps > STEPS) || self.room.jobs.len() > JOBS {
            GAVE_UP.store(true, Ordering::Relaxed);
            self.over = true;
        }
    }

    /// How many of the loops around `pc` are in a turn that has taken nothing so far. Perl ends a loop with
    /// such a turn before it tries the turn another way, so the same place in the program is another place
    /// to be when it is come to again with nothing taken: no dead end.
    fn level(&self, pc: u32, pos: usize) -> u32 {
        let began = |end: &u32| match self.p.insts[*end as usize] {
            Inst::Loop(m, _) => self.room.slots[4 * (self.p.groups + 1) + m as usize],
            _ => UNSET,
        };
        let around = std::iter::successors(self.p.loops.get(pc as usize).copied(), |l| self.p.outer(*l));
        around.take_while(|l| *l != NONE).filter(|l| began(l) == pos).count() as u32
    }

    /// Has this place in the program been tried at this place in the text? It has from now on.
    #[inline]
    fn seen(&mut self, joint: u32, pos: usize) -> bool {
        self.steps += 1;
        if self.steps >= self.check {
            self.look_up();
        }
        if self.over {
            return true;
        }
        if self.plain {
            let k = (pos - self.from) * self.p.joint_count + joint as usize;
            let bit = 1u64 << (k % 64);
            let word = &mut self.room.bits[k / 64];
            let seen = *word & bit != 0;
            *word |= bit;
            return seen;
        }
        let note = Note { joint, values: self.values, pos, turn: self.room.turn };
        let k = mix(self.values ^ (pos as u64) << 24 ^ joint as u64) as usize & (self.room.notes.len() - 1);
        if self.room.notes[k] == note {
            return true;
        }
        self.room.notes[k] = note;
        self.room.noted += 1;
        // forgetting what was tried costs time, never an answer
        if self.room.noted > self.room.notes.len() / 2 && self.room.notes.len() < NOTES {
            let size = self.room.notes.len() * 4;
            self.room.notes.clear();
            self.room.notes.resize(size, Note::default());
            self.room.noted = 0;
        }
        false
    }

    fn put(&mut self, slot: usize, v: usize) {
        self.room.jobs.push(Job::Put(slot as u32, self.room.slots[slot]));
        self.room.slots[slot] = v;
    }

    /// The number for the group values as they are: with others it is another search from here on.
    fn number(&self) -> u64 {
        let slots = &self.room.slots;
        let one = |h: u64, g: &u32| mix(mix(h ^ slots[2 * *g as usize] as u64) ^ slots[2 * *g as usize + 1] as u64);
        self.p.refs.iter().fold(self.owner, one)
    }

    /// A group was opened or closed.
    fn changed(&mut self, group: u32) {
        if !self.plain && self.p.refs.contains(&group) {
            self.room.jobs.push(Job::Values(self.values));
            self.values = self.number();
        }
    }

    fn ctx(&self, pos: usize) -> Ctx {
        ctx_of(self.p, flags_at(self.p, self.t, pos), self.t.at(pos).map(|a| a.0))
    }

    /// Where the text of group `g` ends if it comes again at `pos`.
    fn again(&mut self, g: u32, fold: bool, pos: usize) -> Option<usize> {
        let (mut a, b) = (self.room.slots[2 * g as usize], self.room.slots[2 * g as usize + 1]);
        if a == UNSET || b == UNSET || a > b {
            return None;
        }
        let mut at = pos;
        while a < b {
            let (x, next) = self.t.at(a)?;
            let (y, after) = self.t.at(at)?;
            self.steps += 1;
            if x != y && !(fold && lower(x) == lower(y)) {
                return None;
            }
            (a, at) = (next, after);
        }
        Some(at)
    }

    fn unwind(&mut self, floor: usize) {
        while self.room.jobs.len() > floor {
            match self.room.jobs.pop() {
                Some(Job::Put(slot, old)) => self.room.slots[slot as usize] = old,
                Some(Job::Values(old)) => self.values = old,
                _ => {}
            }
        }
    }

    /// Where a place `n` characters before `pos` is.
    fn back(&self, n: u16, mut pos: usize) -> Option<usize> {
        for _ in 0..n {
            pos -= T::width(self.t.before(pos)?);
        }
        Some(pos)
    }

    /// Copy what group `g` and those inside it (which are numbered after it) hold to their spare slots, or
    /// back from there.
    fn spare(&mut self, g: u32, back: bool) {
        let spare = 2 * (self.p.groups + 1);
        for k in 2 * g as usize..spare {
            let (to, from) = if back { (k, spare + k) } else { (spare + k, k) };
            if self.room.slots[to] != self.room.slots[from] {
                self.put(to, self.room.slots[from]);
            }
        }
    }

    /// Run the program from `pc` with the text at `pos`. It calls itself only for a pattern inside the
    /// pattern, (?=...) and (?>...).
    fn run(&mut self, pc: u32, pos: usize, goal: Goal) -> Option<usize> {
        let floor = self.room.jobs.len();
        let mut best: Option<(usize, Vec<usize>)> = None;
        self.room.jobs.push(Job::Try(pc, pos));
        while self.room.jobs.len() > floor && !self.over {
            let (mut pc, mut pos) = match self.room.jobs.pop() {
                Some(Job::Try(pc, pos)) => (pc, pos),
                Some(Job::Put(slot, old)) => {
                    self.room.slots[slot as usize] = old;
                    continue;
                }
                Some(Job::Values(old)) => {
                    self.values = old;
                    continue;
                }
                Some(Job::Less(exit, least)) => {
                    let Some(Job::Now(now)) = self.room.jobs.pop() else { continue };
                    let shorter = now - self.t.before(now).map_or(1, T::width);
                    if shorter > least {
                        self.room.jobs.extend([Job::Now(shorter), Job::Less(exit, least)]);
                    }
                    (exit, shorter)
                }
                _ => continue,
            };
            loop {
                let joint = self.p.joints[pc as usize];
                if joint != NONE && self.seen(joint + self.level(pc, pos), pos) {
                    break;
                }
                match self.p.insts[pc as usize] {
                    Inst::Split(a, b) => {
                        // one character again and again: run as far as it goes, then give back
                        if a == pc + 1 && matches!(self.p.insts.get(a as usize + 1), Some(Inst::Jmp(to)) if *to == pc) {
                            let one = self.p.insts[a as usize];
                            if one.single() {
                                let least = pos;
                                while pos < self.to {
                                    match self.t.at(pos) {
                                        Some((c, n)) if self.p.takes(one, c) && !self.seen(joint, n) => pos = n,
                                        _ => break,
                                    }
                                }
                                if pos > least {
                                    self.room.jobs.extend([Job::Now(pos), Job::Less(b, least)]);
                                }
                                pc = b;
                                continue;
                            }
                        }
                        self.room.jobs.push(Job::Try(b, pos));
                        pc = a;
                    }
                    Inst::Jmp(a) => pc = a,
                    Inst::At(a) => {
                        if !self.ctx(pos).holds(a) {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Open(g) => {
                        self.put(2 * g as usize, pos);
                        self.changed(g);
                        pc += 1;
                    }
                    Inst::Close(g) => {
                        self.put(2 * g as usize + 1, pos);
                        self.changed(g);
                        pc += 1;
                    }
                    Inst::OpenSpare(g) => {
                        self.spare(g, false);
                        self.put(2 * g as usize, pos);
                        self.changed(g);
                        pc += 1;
                    }
                    Inst::CloseSpare(g) => {
                        let held = self.room.slots[2 * (self.p.groups + 1) + 2 * g as usize + 1] != UNSET;
                        if held && self.room.slots[2 * g as usize] == pos {
                            self.spare(g, true);
                        } else {
                            self.put(2 * g as usize + 1, pos);
                        }
                        self.changed(g);
                        pc += 1;
                    }
                    Inst::Back(g, fold) => {
                        let Some(end) = self.again(g, fold, pos) else { break };
                        pos = end;
                        pc += 1;
                    }
                    Inst::Mark(m) => {
                        self.put(4 * (self.p.groups + 1) + m as usize, pos);
                        pc += 1;
                    }
                    Inst::Loop(m, head) => {
                        let empty = self.room.slots[4 * (self.p.groups + 1) + m as usize] == pos;
                        pc = if empty { pc + 1 } else { head };
                    }
                    Inst::Around(behind, negated, next) => {
                        let mark = self.room.jobs.len();
                        let found = self.back(behind.unwrap_or(0), pos).is_some_and(|at| self.inner(pc + 1, at).is_some());
                        if found == negated || self.over {
                            self.unwind(mark);
                            break;
                        }
                        self.keep(mark);
                        pc = next;
                    }
                    Inst::Atomic(next) => {
                        let mark = self.room.jobs.len();
                        let Some(end) = self.inner(pc + 1, pos) else { break };
                        self.keep(mark);
                        pos = end;
                        pc = next;
                    }
                    Inst::Keep => {
                        self.put(0, pos);
                        pc += 1;
                    }
                    Inst::Match => match goal {
                        Goal::Whole if pos != self.to => break,
                        Goal::Longest if pos < self.to => {
                            if best.as_ref().is_none_or(|b| pos > b.0) {
                                best = Some((pos, self.room.slots.clone()));
                            }
                            break;
                        }
                        _ => return Some(pos),
                    },
                    inst => match self.t.at(pos) {
                        Some((c, n)) if pos < self.to && self.p.takes(inst, c) => {
                            pos = n;
                            pc += 1;
                        }
                        _ => break,
                    },
                }
            }
        }
        self.unwind(floor);
        if self.over {
            return None;
        }
        let (end, slots) = best?;
        self.room.slots = slots;
        Some(end)
    }

    /// A pattern inside the pattern. Its notes are its own: to be asked again is no failure.
    fn inner(&mut self, pc: u32, pos: usize) -> Option<usize> {
        let (owner, values) = (self.owner, self.values);
        self.owners += 1;
        self.owner = mix(self.owners);
        self.values = self.number();
        let end = self.run(pc, pos, Goal::First);
        (self.owner, self.values) = (owner, values);
        end
    }

    /// The turnings not taken since `mark` are off, but what they would have put back is still needed.
    fn keep(&mut self, mark: usize) {
        let mut k = mark;
        for i in mark..self.room.jobs.len() {
            if matches!(self.room.jobs[i], Job::Put(..)) {
                self.room.jobs.swap(k, i);
                k += 1;
            }
        }
        self.room.jobs.truncate(k);
        if let (true, Some(&g)) = (k > mark, self.p.refs.first()) {
            self.changed(g);
        }
    }
}

// ---- the pattern -------------------------------------------------------------------------------------

/// The text a match must begin with, as far as it is known. `exact` ends up false when there is more to
/// the pattern than that. Returns whether what follows this node adds to it.
fn prefix(n: &Node, into: &mut String, exact: &mut bool) -> bool {
    match n {
        Node::Char(c, fold) if !(*fold && cased(*c)) => into.push(*c),
        Node::Cat(items) => return items.iter().all(|i| prefix(i, into, exact)),
        Node::Group(inner, _) => {
            *exact = false;
            return prefix(inner, into, exact);
        }
        Node::At(_) | Node::Around { .. } => *exact = false,
        Node::Repeat(inner, 1.., ..) => {
            *exact = false;
            prefix(inner, into, exact);
            return false;
        }
        _ => {
            *exact = false;
            return false;
        }
    }
    true
}

impl Regex {
    /// grep's syntax, basic or extended.
    pub fn new(pattern: &str, extended: bool, icase: bool) -> Result<Regex, String> {
        Regex::with(pattern, if extended { Syntax::Extended } else { Syntax::Basic }, icase, Lines::One)
    }

    pub fn with(pattern: &str, syntax: Syntax, icase: bool, lines: Lines) -> Result<Regex, String> {
        if syntax == Syntax::Perl {
            let mut p = perl::Parser::new(pattern, icase);
            let node = p.parse()?;
            return Regex::build(&node, p.groups, true, PROG_LIMIT).ok_or(parse::TOO_BIG.to_string());
        }
        let mut p = parse::Parser::new(pattern, syntax, icase, lines);
        let node = p.parse()?;
        Regex::build(&node, p.groups, false, PROG_LIMIT).ok_or(parse::TOO_BIG.to_string())
    }

    /// A pattern that is plain text.
    pub fn fixed(text: &str, icase: bool) -> Regex {
        let node = Node::Cat(text.chars().map(|c| Node::Char(c, icase)).collect());
        Regex::build(&node, 0, false, usize::MAX).expect("plain text has no limit")
    }

    fn build(node: &Node, groups: usize, perl: bool, limit: usize) -> Option<Regex> {
        let prog = Prog::new(node, groups, perl, false, limit)?;
        let beyond = |i: &Inst| matches!(i, Inst::Back(..) | Inst::Around(..) | Inst::Atomic(_) | Inst::Keep);
        let loose = if prog.insts.iter().any(beyond) { Some(Prog::new(node, groups, perl, true, limit)?) } else { None };
        let (mut text, mut literal) = (String::new(), true);
        prefix(node, &mut text, &mut literal);
        literal &= !text.is_empty();
        Some(Regex {
            prog,
            loose,
            groups,
            perl,
            prefix: text,
            literal,
            scan: RefCell::new(None),
            fix: RefCell::new(None),
            room: RefCell::default(),
        })
    }

    fn wrap(mut self, before: At, after: At) -> Regex {
        self.prog.wrap(before, after);
        if let Some(p) = self.loose.as_mut() {
            p.wrap(before, after);
        }
        self.literal = false;
        self
    }

    /// The same pattern, made to match a whole line and nothing less.
    pub fn anchored(self) -> Regex {
        self.wrap(At::Start, At::End)
    }

    /// The same pattern, with no word character allowed on either side of a match.
    pub fn words(self) -> Regex {
        self.wrap(At::Clear, At::ClearAfter)
    }

    /// How many groups the pattern has.
    pub fn groups(&self) -> usize {
        self.groups
    }

    /// Is there a match in `t` at or after `from`? Some(where the first one to end ends).
    fn any<T: Text + ?Sized>(&self, p: &Prog, t: &T, from: usize) -> Option<usize> {
        let mut guard = self.scan.borrow_mut();
        let d = guard.get_or_insert_with(|| Dfa::new(true, p.insts.len()));
        let st = d.init(p, flags_at(p, t, from));
        let mut found = None;
        d.drive(p, st, t.from(from), t.size(), false, &mut |pos| {
            found = Some(pos);
            true
        });
        found
    }

    /// The match that starts leftmost at or after `from`, and of those the longest.
    fn leftmost<T: Text + ?Sized>(&self, p: &Prog, t: &T, from: usize) -> Option<(usize, usize)> {
        let first_end = self.any(p, t, from)?;
        let mut guard = self.fix.borrow_mut();
        let d = guard.get_or_insert_with(|| Dfa::new(false, p.insts.len()));
        let mut start = from;
        let mut work = 0;
        loop {
            let st = d.init(p, flags_at(p, t, start));
            let mut last = None;
            let read = d.drive(p, st, t.from(start), t.size(), true, &mut |pos| {
                last = Some(pos);
                false
            });
            if let Some(end) = last {
                return Some((start, end));
            }
            if start >= first_end {
                return None;
            }
            work += read - start;
            start = t.at(start)?.1;
            // each start reads far before it fails: that would come to the square of the length
            if work > 4096 + 16 * (start - from) {
                return sweep(p, t, start);
            }
        }
    }

    /// For the patterns that are beyond the automaton.
    fn hunt<T: Text + ?Sized>(&self, loose: &Prog, t: &T, from: usize, goal: Goal, caps: Option<&mut Caps>) -> Option<(usize, usize)> {
        let (mut at, _) = self.leftmost(loose, t, from)?;
        let mut room = self.room.borrow_mut();
        let mut s = Search::new(&self.prog, t, &mut room, from, t.size(), false);
        loop {
            if let Some(end) = s.attempt(at, goal) {
                if let Some(caps) = caps {
                    s.copy(caps);
                }
                return Some((s.room.slots[0], end));
            }
            if s.over {
                return None;
            }
            at = t.at(at)?.1;
            if !self.prefix.is_empty() {
                at = t.seek(&self.prefix, at)?.0;
            }
        }
    }

    fn find_in<T: Text + ?Sized>(&self, t: &T, mut from: usize, caps: Option<&mut Caps>) -> Option<(usize, usize)> {
        if from > t.size() {
            return None;
        }
        if !self.prefix.is_empty() {
            let (a, b) = t.seek(&self.prefix, from)?;
            if self.literal {
                if let Some(caps) = caps {
                    caps.clear();
                    caps.push(Some((a, b)));
                }
                return Some((a, b));
            }
            from = a;
        }
        if let Some(loose) = &self.loose {
            return self.hunt(loose, t, from, if self.perl { Goal::First } else { Goal::Longest }, caps);
        }
        let (a, b) = self.leftmost(&self.prog, t, from)?;
        let choices = self.perl && self.prog.joint_count > 0;
        if !choices && (caps.is_none() || self.groups == 0) {
            if let Some(caps) = caps {
                caps.clear();
                caps.push(Some((a, b)));
            }
            return Some((a, b));
        }
        let mut room = self.room.borrow_mut();
        let mut s = Search::new(&self.prog, t, &mut room, a, b, true);
        let end = s.attempt(a, if self.perl { Goal::First } else { Goal::Whole })?;
        if let Some(caps) = caps {
            s.copy(caps);
        }
        Some((a, end))
    }

    /// The first match at or after `from`, as byte positions: the leftmost, and of those the longest (in
    /// Perl's syntax the one Perl would take).
    pub fn span(&self, s: &str, from: usize) -> Option<(usize, usize)> {
        self.find_in(s, from, None)
    }

    /// The same with the groups.
    pub fn captures(&self, s: &str, from: usize, caps: &mut Caps) -> bool {
        self.find_in(s, from, Some(caps)).is_some()
    }

    /// The same for text that is already cut into characters, and counted in them.
    pub fn find(&self, s: &[char], from: usize) -> Option<Caps> {
        let mut caps = Caps::new();
        self.find_in(s, from, Some(&mut caps)).map(|_| caps)
    }

    pub fn is_match(&self, s: &str) -> bool {
        let mut from = 0;
        if !self.prefix.is_empty() {
            let Some((a, _)) = s.seek(&self.prefix, 0) else { return false };
            if self.literal {
                return true;
            }
            from = a;
        }
        match &self.loose {
            Some(loose) => self.hunt(loose, s, from, Goal::First, None).is_some(),
            None => self.any(&self.prog, s, from).is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pat: &str, text: &str) -> Option<String> {
        Regex::new(pat, true, false).unwrap().span(text, 0).map(|(a, b)| text[a..b].to_string())
    }

    fn perl(pat: &str, text: &str) -> Option<String> {
        Regex::with(pat, Syntax::Perl, false, Lines::One).unwrap().span(text, 0).map(|(a, b)| text[a..b].to_string())
    }

    /// The groups of the first match, `-` for one that took no part.
    fn groups(re: &Regex, text: &str) -> String {
        let mut caps = Caps::new();
        if !re.captures(text, 0, &mut caps) {
            return "no match".into();
        }
        caps.iter().map(|c| c.map_or("-", |(a, b)| &text[a..b])).collect::<Vec<_>>().join(",")
    }

    fn g(pat: &str, text: &str) -> String {
        groups(&Regex::new(pat, true, false).unwrap(), text)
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
        assert!(Regex::fixed("É", true).is_match("é"));
    }

    /// Where `^ $ * \{` are operators and where they are characters.
    #[test]
    fn places_and_characters() {
        let basic = |p: &str, t: &str| Regex::new(p, false, false).unwrap().span(t, 0).map(|(a, b)| t[a..b].to_string());
        for (p, t, want) in [
            ("US$5", "US$5", "US$5"),
            ("^* item", "* item", "* item"),
            ("*a", "x*a", "*a"),
            (r"\(*a\)", "*a", "*a"),
            (r"b\|*a", "*a", "*a"),
            ("a^b", "a^b", "a^b"),
            (r"\+a", "+a", "+a"),
            (r"\{1\}a", "{1}a", "{1}a"),
            (r"a\{2,3\}", "aaaa", "aaa"),
            (r"x\?b", "ab", "b"),
            (r"[\]", r"a\b", r"\"),
            ("[]a]*", "a]b", "a]"),
            ("[%--]*", "-9", "-"),
            (r"\(ab*\)\1", "xabbabb", "abbabb"),
        ] {
            assert_eq!(basic(p, t).as_deref(), Some(want), "{p}");
        }
        assert_eq!(basic(r"a\(^b\)", "a^b"), None);
        assert_eq!(m("US$5", "US$5"), None);
        for (p, t, want) in
            [("*a", "*a", "a"), ("{1}a", "1}a", "a"), ("a)", "a)", "a)"), ("a{,2}", "aaa", "aa"), ("a{1a}", "a{1a}", "a{1a}")]
        {
            assert_eq!(m(p, t).as_deref(), Some(want), "{p}");
        }
        for (p, syntax) in [
            ("*a", Syntax::SedExtended),
            ("a{", Syntax::SedExtended),
            ("a)", Syntax::SedExtended),
            ("a**", Syntax::SedBasic),
            (r"a\)", Syntax::Basic),
            (r"a\{1", Syntax::Basic),
            (r"\(a\1\)", Syntax::Basic),
            ("a{2,1}", Syntax::Extended),
            ("a{}", Syntax::Extended),
            ("a{40000}", Syntax::Extended),
            ("(a{1000}){1000}", Syntax::Extended),
            ("[b-a]", Syntax::Extended),
            ("[a-z-9]", Syntax::Extended),
            ("[[:foo:]]", Syntax::Extended),
            ("[:alpha:]", Syntax::Extended),
            (r"a\", Syntax::Extended),
            (r"(a)\2", Syntax::Extended),
        ] {
            assert!(Regex::with(p, syntax, false, Lines::One).is_err(), "{p}");
        }
        assert!(Regex::with(r"[\]x]", Syntax::Awk, false, Lines::One).unwrap().is_match("]"));
        assert!(Regex::with("*a", Syntax::Awk, false, Lines::One).unwrap().is_match("*a"));
        assert!(Regex::with(r"\x41\102", Syntax::Awk, false, Lines::One).unwrap().is_match("AB"));
    }

    /// Groups as GNU's library reports them.
    #[test]
    fn captures() {
        assert_eq!(g("(a|ab)(c|bcd)(d*)", "abcd"), "abcd,a,bcd,");
        assert_eq!(g("(a*)*", "aa"), "aa,aa");
        assert_eq!(g("(a*){1,2}", "aa"), "aa,aa");
        assert_eq!(g("(a*){0,3}", "aa"), "aa,");
        assert_eq!(g("(a|ab|b){0,2}", "ab"), "ab,b");
        assert_eq!(g("((a)|b)*", "ab"), "ab,b,a");
        assert_eq!(g("(|a)(a|)", "a"), "a,a,");
        assert_eq!(g("(x)?(a)", "a"), "a,-,a");
        assert_eq!(g("(a?){3}b", "aab"), "aab,");
        assert_eq!(g(r"(a+)(b+)\1", "aabba"), "abba,a,bb");
    }

    #[test]
    fn several_lines() {
        let re = |p: &str| Regex::with(p, Syntax::SedExtended, false, Lines::Many).unwrap();
        assert_eq!(re("^b").span("a\nb", 0), Some((2, 3)));
        assert_eq!(re("a$").span("a\nb", 0), Some((0, 1)));
        assert_eq!(re("a.b").span("a\nb", 0), None);
        assert_eq!(re("a[^x]b").span("a\nb", 0), None);
        assert_eq!(re("\\`b").span("a\nb", 0), None);
        let apart = Regex::with("^b|a.|a$", Syntax::SedExtended, false, Lines::Apart).unwrap();
        assert_eq!(apart.span("a\nb", 0), None);
        assert!(Regex::new("a.b", true, false).unwrap().is_match("a\nb"));
        assert!(!Regex::new("^b", true, false).unwrap().is_match("a\nb"));
    }

    #[test]
    fn perls_syntax() {
        for (p, t, want) in [
            ("a.*?b", "aabab", "aab"),
            ("a+?", "aaa", "a"),
            ("foo|foobar", "foobar", "foo"),
            ("(?<=a)b", "bab", "b"),
            ("(?<=a|bc)d", "bcd", "d"),
            ("(?<!a)b", "abcb", "b"),
            ("a(?=b)", "acab", "a"),
            ("a(?!b).", "abac", "ac"),
            (r"foo\Kbar", "foobar", "bar"),
            // nothing, any number of times, as the last thing in the program
            (r"\K(?:){0,3}", "ab", ""),
            // a turn that takes nothing ends the loop, before the turn is tried another way
            (" (b?|A)*", " bA", " b"),
            (r"(b|a|\K)*c", "abbbc", "c"),
            ("(?i)AB", "xab", "ab"),
            ("(?i:A)B", "aB", "aB"),
            ("(?:ab)+", "ababa", "abab"),
            (r"\x41\x{42}", "AB", "AB"),
            (r"[\d\s]+", "a1 2b", "1 2"),
            (r"\Qa.b\E+", "a.bb", "a.bb"),
            (r"(?<n>a)\k<n>", "baa", "aa"),
            (r"(a)\g{-1}", "baa", "aa"),
            (r"(?x) a \  b # c", "a b", "a b"),
            (r"\h+\w", "a \tb", " \tb"),
            ("a{,2}", "a{,2}", "a{,2}"),
            (r"\101", "A", "A"),
            (r"(a)(b)\2", "abb", "abb"),
            (r"[^\W\d]+", "12ab3", "ab"),
        ] {
            assert_eq!(perl(p, t).as_deref(), Some(want), "{p}");
        }
        assert_eq!(perl("a++ab", "aaab"), None);
        assert_eq!(perl("(?>a+)ab", "aaab"), None);
        assert_eq!(perl(r"\w", "é"), None);
        assert_eq!(groups(&Regex::with("(?=(a+))a*b", Syntax::Perl, false, Lines::One).unwrap(), "aab"), "aab,aa");
        for p in [
            "a**",
            "*a",
            "(a",
            "a)",
            "[a",
            r"a\",
            r"(a)\2",
            "(?<=a+)b",
            r"\p{L}",
            "(?R)",
            "(a)(?1)",
            "(a)(?(1)b)",
            "(*UTF8)a",
            r"\y",
            "(?z)",
            "a{2,1}",
            "[z-a]",
            "(?|a|b)",
            r"\X",
        ] {
            assert!(Regex::with(p, Syntax::Perl, false, Lines::One).is_err(), "{p}");
        }
    }

    /// What used to run out of stack, or out of patience.
    #[test]
    fn long_lines_and_many_choices() {
        let text = "a".repeat(200_000) + "b";
        assert!(Regex::new(".*b", true, false).unwrap().is_match(&text));
        assert!(Regex::new("[a-z]+b$", true, false).unwrap().is_match(&text));
        let pairs = "ab".repeat(200_000);
        assert_eq!(g("^(ab)*$", &pairs), format!("{pairs},ab"));
        assert_eq!(g("^(a|b)*$", &pairs), format!("{pairs},b"));
        let words = "word ".repeat(40_000);
        assert_eq!(m(r"(\w+ )+", &words).map(|w| w.len()), Some(words.len()));
        assert_eq!(perl("(?:ab)+$", &pairs).map(|w| w.len()), Some(pairs.len()));
        // every start reads to the end and fails there
        assert_eq!(m("a*c|x", &(text.clone() + "x")).as_deref(), Some("x"));
        let many = "a".repeat(30);
        assert_eq!(g("^(a?){30}a{30}$", &many), format!("{many},"));
        assert!(!Regex::new(r"(a+)+\1b", true, false).unwrap().is_match(&"a".repeat(40)));
        assert!(!Regex::with("(?=a)(a+)+$", Syntax::Perl, false, Lines::One).unwrap().is_match(&("a".repeat(40) + "b")));
        // nesting and length of the pattern itself
        for p in ["(".repeat(50_000), "[".repeat(50_000), "$".repeat(50_000), "a".repeat(50_000), format!("a{}", "*".repeat(50_000))] {
            for syntax in [Syntax::Basic, Syntax::Extended, Syntax::Perl] {
                let _ = Regex::with(&p, syntax, false, Lines::One);
            }
        }
        let deep = format!("{}a{}", "(".repeat(100), ")".repeat(100));
        assert!(Regex::new(&deep, true, false).unwrap().is_match("a"));
    }

    /// A search that cannot end in time says so, and is not taken for a line that does not match.
    #[test]
    fn giving_up() {
        let text = "ab".repeat(3000);
        let re = Regex::new(r"(.*)(.*)(.*)\1\2\3x", true, false).unwrap();
        gave_up();
        assert!(!re.is_match(&(text + "xc")) || gave_up().is_none());
    }
}
