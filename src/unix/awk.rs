//! awk, the language: its words, its grammar and the tree a program becomes. `awkrun.rs` runs the tree.
//!
//! This is POSIX awk with the additions everyone uses from gawk: `**`, `nextfile`, `delete array`,
//! `length(array)`, `gensub`, `asort`, `asorti`, `systime`, `strftime`, `tolower`/`toupper`, `fflush`,
//! a regular expression as RS, and `/dev/stdout` and `/dev/stderr`.

use super::regex::{stack_here, stack_low, Lines, Regex, Syntax};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ere(String),
    Name(String),
    /// a name with its bracket right behind it: a call of a function of the program's own
    Func(String),
    Builtin(&'static str),
    /// punctuation and keywords
    P(&'static str),
    Newline,
    Eof,
}

const KEYWORDS: [&str; 19] = [
    "BEGIN", "END", "function", "if", "else", "while", "for", "do", "break", "continue", "next", "nextfile", "exit", "return", "delete",
    "in", "getline", "print", "printf",
];
pub const BUILTINS: [&str; 28] = [
    "length", "substr", "index", "split", "sub", "gsub", "match", "sprintf", "tolower", "toupper", "int", "sqrt", "exp", "log", "sin",
    "cos", "atan2", "rand", "srand", "system", "close", "fflush", "gensub", "systime", "strftime", "mktime", "asort", "asorti",
];

/// A regular expression as awk writes them.
pub fn ere(text: &str) -> Result<Regex, String> {
    Regex::with(text, Syntax::Awk, false, Lines::One).map_err(|e| format!("/{text}/: {e}"))
}

/// The lowest place the machine's stack may come to while a program is read or run. Brackets within
/// brackets and calls within calls each take some of it, and when it runs out Windows closes the whole
/// shell: so the work stops with an error while there is still room to say so.
pub fn stack_floor() -> usize {
    // what the deepest step may still need below it: a command run, a line printed
    (stack_low() + ROOM).min(stack_here())
}

const ROOM: usize = 192 * 1024;

/// Whether the stack has come down to the floor.
#[inline]
pub fn too_deep(floor: usize) -> bool {
    stack_here() < floor
}

pub const TOO_DEEP: &str = "the program is nested too deeply";

const PUNCT: [&str; 41] = [
    "**=", "**", "+=", "-=", "*=", "/=", "%=", "^=", "==", "<=", ">=", "!=", "!~", "++", "--", "&&", "||", ">>", "{", "}", "(", ")", "[",
    "]", ";", ",", "+", "-", "*", "/", "%", "^", "!", ">", "<", "|", "?", ":", "~", "$", "=",
];

/// The escapes of a string: `\n`, `\t`, `\"`, `\/`, `\033`, `\x1b`.
pub fn unescape(c: &[char], i: &mut usize, out: &mut String) {
    // c[*i] is the character after the backslash
    let Some(&e) = c.get(*i) else {
        out.push('\\');
        return;
    };
    *i += 1;
    match e {
        'n' => out.push('\n'),
        't' => out.push('\t'),
        'r' => out.push('\r'),
        'a' => out.push('\x07'),
        'b' => out.push('\x08'),
        'f' => out.push('\x0c'),
        'v' => out.push('\x0b'),
        '\\' | '"' | '/' => out.push(e),
        '0'..='7' => {
            let mut n = e as u32 - '0' as u32;
            let mut digits = 1;
            while digits < 3 && c.get(*i).is_some_and(|d| ('0'..='7').contains(d)) {
                n = n * 8 + (c[*i] as u32 - '0' as u32);
                *i += 1;
                digits += 1;
            }
            out.push(char::from_u32(n).unwrap_or('?'));
        }
        'x' if c.get(*i).is_some_and(char::is_ascii_hexdigit) => {
            let mut n = 0;
            let mut digits = 0;
            while digits < 2 && c.get(*i).is_some_and(char::is_ascii_hexdigit) {
                n = n * 16 + c[*i].to_digit(16).unwrap_or(0);
                *i += 1;
                digits += 1;
            }
            out.push(char::from_u32(n).unwrap_or('?'));
        }
        other => {
            out.push('\\');
            out.push(other);
        }
    }
}

/// A string with its escapes worked out, as `-v name=value` and `-F` take them.
pub fn escaped(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\\' {
            i += 1;
            unescape(&c, &mut i, &mut out);
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            ' ' | '\t' | '\r' => i += 1,
            '\n' => {
                out.push(Tok::Newline);
                i += 1;
            }
            '\\' if c.get(i + 1) == Some(&'\n') => i += 2,
            '\\' if c.get(i + 1) == Some(&'\r') && c.get(i + 2) == Some(&'\n') => i += 3,
            '#' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                loop {
                    match c.get(i) {
                        None | Some('\n') => return Err("a string is not closed".into()),
                        Some('"') => break,
                        Some('\\') => {
                            i += 1;
                            unescape(&c, &mut i, &mut s);
                        }
                        Some(&x) => {
                            s.push(x);
                            i += 1;
                        }
                    }
                }
                i += 1;
                out.push(Tok::Str(s));
            }
            '0'..='9' | '.' if ch != '.' || c.get(i + 1).is_some_and(char::is_ascii_digit) => {
                let start = i;
                if ch == '0' && matches!(c.get(i + 1), Some('x' | 'X')) && c.get(i + 2).is_some_and(char::is_ascii_hexdigit) {
                    i += 2;
                    let mut n = 0f64;
                    while let Some(d) = c.get(i).and_then(|d| d.to_digit(16)) {
                        n = n * 16.0 + d as f64;
                        i += 1;
                    }
                    out.push(Tok::Num(n));
                    continue;
                }
                while c.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
                if c.get(i) == Some(&'.') {
                    i += 1;
                    while c.get(i).is_some_and(char::is_ascii_digit) {
                        i += 1;
                    }
                }
                if matches!(c.get(i), Some('e' | 'E')) {
                    let mut k = i + 1;
                    if matches!(c.get(k), Some('+' | '-')) {
                        k += 1;
                    }
                    if c.get(k).is_some_and(char::is_ascii_digit) {
                        while c.get(k).is_some_and(char::is_ascii_digit) {
                            k += 1;
                        }
                        i = k;
                    }
                }
                let text: String = c[start..i].iter().collect();
                out.push(Tok::Num(text.parse().unwrap_or(0.0)));
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = i;
                while c.get(i).is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_') {
                    i += 1;
                }
                let word: String = c[start..i].iter().collect();
                if word == "func" {
                    out.push(Tok::P("function"));
                } else if let Some(k) = KEYWORDS.iter().find(|k| **k == word) {
                    out.push(Tok::P(k));
                } else if let Some(b) = BUILTINS.iter().find(|b| **b == word) {
                    out.push(Tok::Builtin(b));
                } else if c.get(i) == Some(&'(') {
                    out.push(Tok::Func(word));
                } else {
                    out.push(Tok::Name(word));
                }
            }
            '/' if !matches!(
                out.last(),
                Some(Tok::Num(_) | Tok::Str(_) | Tok::Ere(_) | Tok::Name(_) | Tok::Builtin(_) | Tok::P(")" | "]" | "++" | "--"))
            ) =>
            {
                // a regular expression: to the next slash that is not escaped and not inside brackets
                i += 1;
                let mut s = String::new();
                let mut bracket = false;
                loop {
                    match c.get(i) {
                        None | Some('\n') => return Err("a regular expression is not closed".into()),
                        Some('/') if !bracket => break,
                        Some('\\') if c.get(i + 1) == Some(&'/') => {
                            s.push('/');
                            i += 2;
                            continue;
                        }
                        Some('\\') if c.get(i + 1).is_some() => {
                            s.push('\\');
                            s.push(c[i + 1]);
                            i += 2;
                            continue;
                        }
                        Some('[') if !bracket => {
                            bracket = true;
                            s.push('[');
                            i += 1;
                            // a ] right after [ or [^ is a member, not the end
                            if c.get(i) == Some(&'^') {
                                s.push('^');
                                i += 1;
                            }
                            if c.get(i) == Some(&']') {
                                s.push(']');
                                i += 1;
                            }
                            continue;
                        }
                        Some(']') => bracket = false,
                        _ => {}
                    }
                    s.push(c[i]);
                    i += 1;
                }
                i += 1;
                out.push(Tok::Ere(s));
            }
            _ => {
                let rest: String = c[i..(i + 3).min(c.len())].iter().collect();
                let Some(p) = PUNCT.iter().find(|p| rest.starts_with(**p)) else {
                    return Err(format!("the character '{ch}' has no meaning here"));
                };
                i += p.len();
                out.push(Tok::P(match *p {
                    "**" => "^",
                    "**=" => "^=",
                    other => other,
                }));
            }
        }
    }
    out.push(Tok::Eof);
    Ok(out)
}

// ---- the tree ----------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Var {
    Global(usize),
    Local(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rel {
    Lt,
    Le,
    Eq,
    Ne,
    Gt,
    Ge,
}

pub enum Get {
    Main,
    File(Box<Expr>),
    Cmd(Box<Expr>),
}

pub enum Expr {
    Num(f64),
    Str(Rc<str>),
    Ere(Rc<Regex>),
    Var(Var),
    Field(Box<Expr>),
    Index(Var, Vec<Expr>),
    Assign(Box<Expr>, Option<Op>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Plus(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Cmp(Rel, Box<Expr>, Box<Expr>),
    /// `~` (false) or `!~` (true)
    Match(bool, Box<Expr>, Box<Expr>),
    Concat(Box<Expr>, Box<Expr>),
    In(Vec<Expr>, Var),
    /// the variable, +1 or -1, and whether the old value is the answer
    IncDec(Box<Expr>, f64, bool),
    Call(&'static str, Vec<Expr>),
    User(usize, Vec<Expr>),
    Getline(Get, Option<Box<Expr>>),
    Group(Box<Expr>),
}

impl Expr {
    /// Take out what hangs below this expression, leaving it one that is let go of in a single step.
    fn strip(&mut self, pile: &mut Vec<Expr>) {
        let leaf = |e: &Expr| matches!(e, Expr::Num(_) | Expr::Str(_) | Expr::Ere(_) | Expr::Var(_));
        let mut take = |e: &mut Expr| {
            if !leaf(e) {
                pile.push(std::mem::replace(e, Expr::Num(0.0)));
            }
        };
        match self {
            Expr::Num(_) | Expr::Str(_) | Expr::Ere(_) | Expr::Var(_) => {}
            Expr::Field(a) | Expr::Not(a) | Expr::Neg(a) | Expr::Plus(a) | Expr::IncDec(a, ..) | Expr::Group(a) => take(a),
            Expr::Assign(a, _, b) | Expr::And(a, b) | Expr::Or(a, b) | Expr::Bin(_, a, b) | Expr::Cmp(_, a, b) => {
                take(a);
                take(b);
            }
            Expr::Match(_, a, b) | Expr::Concat(a, b) => {
                take(a);
                take(b);
            }
            Expr::Cond(a, b, c) => {
                take(a);
                take(b);
                take(c);
            }
            Expr::Index(_, list) | Expr::In(list, _) | Expr::Call(_, list) | Expr::User(_, list) => list.iter_mut().for_each(take),
            Expr::Getline(from, into) => {
                if let Get::File(a) | Get::Cmd(a) = from {
                    take(a);
                }
                if let Some(a) = into {
                    take(a);
                }
            }
        }
    }
}

/// A sum of a hundred thousand terms is a tree a hundred thousand deep, and letting go of it one call
/// inside another would run out of stack: it is taken apart from a pile here.
impl Drop for Expr {
    fn drop(&mut self) {
        let mut pile = Vec::new();
        self.strip(&mut pile);
        while let Some(mut e) = pile.pop() {
            e.strip(&mut pile);
        }
    }
}

pub enum Stmt {
    Expr(Expr),
    /// what to print, and where: `>`, `>>` or `|` and the name
    Print(Vec<Expr>, Option<(&'static str, Expr)>),
    Printf(Vec<Expr>, Option<(&'static str, Expr)>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
    Do(Box<Stmt>, Expr),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Box<Stmt>>, Box<Stmt>),
    ForIn(Var, Var, Box<Stmt>),
    Block(Vec<Stmt>),
    Next,
    NextFile,
    Exit(Option<Expr>),
    Return(Option<Expr>),
    Break,
    Continue,
    Delete(Var, Option<Vec<Expr>>),
}

pub enum Pattern {
    Begin,
    End,
    Always,
    When(Expr),
    /// from a record that fits the first to one that fits the second
    Range(Expr, Expr),
}

pub struct Rule {
    pub pattern: Pattern,
    /// no action: print the record
    pub action: Option<Vec<Stmt>>,
}

pub struct Function {
    pub name: String,
    pub params: usize,
    /// which parameters are used as arrays
    pub arrays: Vec<bool>,
    pub body: Vec<Stmt>,
    defined: bool,
}

pub struct Program {
    pub rules: Vec<Rule>,
    pub functions: Vec<Function>,
    pub globals: Vec<String>,
}

/// The variables awk itself keeps, in the places the interpreter knows them by.
pub const SPECIAL: [&str; 16] =
    ["NR", "NF", "FNR", "FS", "OFS", "ORS", "RS", "FILENAME", "SUBSEP", "RSTART", "RLENGTH", "CONVFMT", "OFMT", "ENVIRON", "ARGC", "ARGV"];
pub const NR: usize = 0;
pub const NF: usize = 1;
pub const FNR: usize = 2;
pub const FS: usize = 3;
pub const OFS: usize = 4;
pub const ORS: usize = 5;
pub const RS: usize = 6;
pub const FILENAME: usize = 7;
pub const SUBSEP: usize = 8;
pub const RSTART: usize = 9;
pub const RLENGTH: usize = 10;
pub const CONVFMT: usize = 11;
pub const OFMT: usize = 12;
pub const ENVIRON: usize = 13;
pub const ARGC: usize = 14;
pub const ARGV: usize = 15;

struct Parser {
    t: Vec<Tok>,
    i: usize,
    globals: Vec<String>,
    index: HashMap<String, usize>,
    functions: Vec<Function>,
    /// inside a function: its number and the names of its parameters
    scope: Option<(usize, Vec<String>)>,
    /// (the function called, which argument, the caller, which of its parameters was handed on)
    handed: Vec<(usize, usize, usize, usize)>,
    /// inside print: `>` sends the output somewhere, it does not compare
    no_gt: bool,
    floor: usize,
}

type Res<T> = Result<T, String>;

fn lvalue(e: &Expr) -> bool {
    matches!(e, Expr::Var(_) | Expr::Field(_) | Expr::Index(..))
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.t[self.i]
    }
    fn at(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::P(x) if *x == p)
    }
    fn next(&mut self) -> Tok {
        let t = self.t[self.i].clone();
        if self.i + 1 < self.t.len() {
            self.i += 1;
        }
        t
    }
    fn eat(&mut self, p: &str) -> bool {
        let hit = self.at(p);
        if hit {
            self.i += 1;
        }
        hit
    }
    fn expect(&mut self, p: &str) -> Res<()> {
        if self.eat(p) {
            Ok(())
        } else {
            Err(format!("expected {p} but found {}", self.shown()))
        }
    }
    fn shown(&self) -> String {
        match self.peek() {
            Tok::Num(n) => n.to_string(),
            Tok::Str(s) => format!("\"{s}\""),
            Tok::Ere(s) => format!("/{s}/"),
            Tok::Name(s) | Tok::Func(s) => s.clone(),
            Tok::Builtin(s) | Tok::P(s) => s.to_string(),
            Tok::Newline => "the end of the line".into(),
            Tok::Eof => "the end of the program".into(),
        }
    }
    fn newlines(&mut self) {
        while *self.peek() == Tok::Newline {
            self.i += 1;
        }
    }
    /// Blank lines and stray semicolons between statements.
    fn gaps(&mut self) {
        while *self.peek() == Tok::Newline || self.at(";") {
            self.i += 1;
        }
    }

    fn global(&mut self, name: &str) -> usize {
        if let Some(&k) = self.index.get(name) {
            return k;
        }
        self.globals.push(name.to_string());
        self.index.insert(name.to_string(), self.globals.len() - 1);
        self.globals.len() - 1
    }

    fn var(&mut self, name: &str) -> Var {
        if let Some((_, params)) = &self.scope {
            if let Some(k) = params.iter().position(|p| p == name) {
                return Var::Local(k);
            }
        }
        Var::Global(self.global(name))
    }

    /// A variable used the way only an array is.
    fn array(&mut self, name: &str) -> Var {
        let v = self.var(name);
        if let (Var::Local(k), Some((f, _))) = (v, &self.scope) {
            self.functions[*f].arrays[k] = true;
        }
        v
    }

    fn function(&mut self, name: &str) -> usize {
        if let Some(k) = self.functions.iter().position(|f| f.name == name) {
            return k;
        }
        self.functions.push(Function { name: name.to_string(), params: 0, arrays: Vec::new(), body: Vec::new(), defined: false });
        self.functions.len() - 1
    }

    fn ere(text: &str) -> Res<Expr> {
        ere(text).map(|r| Expr::Ere(Rc::new(r)))
    }

    // ---- expressions, loosest binding first ------------------------------------------------------

    fn expr(&mut self) -> Res<Expr> {
        let left = self.ternary()?;
        let op = match self.peek() {
            Tok::P("=") => None,
            Tok::P("+=") => Some(Op::Add),
            Tok::P("-=") => Some(Op::Sub),
            Tok::P("*=") => Some(Op::Mul),
            Tok::P("/=") => Some(Op::Div),
            Tok::P("%=") => Some(Op::Mod),
            Tok::P("^=") => Some(Op::Pow),
            _ => return Ok(left),
        };
        if !lvalue(&left) {
            return Err("only a variable, a field or an array element can be assigned to".into());
        }
        self.i += 1;
        self.newlines();
        let right = self.expr()?;
        Ok(Expr::Assign(Box::new(left), op, Box::new(right)))
    }

    fn ternary(&mut self) -> Res<Expr> {
        let cond = self.or()?;
        if !self.eat("?") {
            return Ok(cond);
        }
        self.newlines();
        let yes = self.expr()?;
        self.newlines();
        self.expect(":")?;
        self.newlines();
        let no = self.expr()?;
        Ok(Expr::Cond(Box::new(cond), Box::new(yes), Box::new(no)))
    }

    fn or(&mut self) -> Res<Expr> {
        let mut left = self.and()?;
        while self.eat("||") {
            self.newlines();
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Res<Expr> {
        let mut left = self.membership()?;
        while self.eat("&&") {
            self.newlines();
            left = Expr::And(Box::new(left), Box::new(self.membership()?));
        }
        Ok(left)
    }

    fn membership(&mut self) -> Res<Expr> {
        let mut left = self.matching()?;
        while self.at("in") {
            self.i += 1;
            let Tok::Name(name) = self.next() else { return Err("'in' wants the name of an array after it".into()) };
            left = Expr::In(vec![left], self.array(&name));
        }
        Ok(left)
    }

    fn matching(&mut self) -> Res<Expr> {
        let mut left = self.comparison()?;
        loop {
            let negated = match self.peek() {
                Tok::P("~") => false,
                Tok::P("!~") => true,
                _ => return Ok(left),
            };
            self.i += 1;
            left = Expr::Match(negated, Box::new(left), Box::new(self.comparison()?));
        }
    }

    fn comparison(&mut self) -> Res<Expr> {
        let mut left = self.concat()?;
        // command | getline [variable]
        while self.at("|") && matches!(self.t.get(self.i + 1), Some(Tok::P("getline"))) {
            self.i += 2;
            let into = self.getline_target()?;
            left = Expr::Getline(Get::Cmd(Box::new(left)), into);
        }
        let rel = match self.peek() {
            Tok::P("<") => Rel::Lt,
            Tok::P("<=") => Rel::Le,
            Tok::P("==") => Rel::Eq,
            Tok::P("!=") => Rel::Ne,
            Tok::P(">") if !self.no_gt => Rel::Gt,
            Tok::P(">=") => Rel::Ge,
            _ => return Ok(left),
        };
        self.i += 1;
        Ok(Expr::Cmp(rel, Box::new(left), Box::new(self.concat()?)))
    }

    fn concat(&mut self) -> Res<Expr> {
        let mut left = self.additive()?;
        // two values side by side are joined
        while matches!(
            self.peek(),
            Tok::Num(_) | Tok::Str(_) | Tok::Name(_) | Tok::Func(_) | Tok::Builtin(_) | Tok::P("$" | "(" | "!" | "-" | "+" | "++" | "--")
        ) {
            // ...unless the sign is plainly an operator between them
            if matches!(self.peek(), Tok::P("!" | "-" | "+")) {
                break;
            }
            if matches!(self.peek(), Tok::P("++" | "--")) && !matches!(self.t.get(self.i + 1), Some(Tok::Name(_) | Tok::P("$"))) {
                break;
            }
            left = Expr::Concat(Box::new(left), Box::new(self.additive()?));
        }
        Ok(left)
    }

    fn additive(&mut self) -> Res<Expr> {
        let mut left = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Tok::P("+") => Op::Add,
                Tok::P("-") => Op::Sub,
                _ => return Ok(left),
            };
            self.i += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.multiplicative()?));
        }
    }

    fn multiplicative(&mut self) -> Res<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::P("*") => Op::Mul,
                Tok::P("/") => Op::Div,
                Tok::P("%") => Op::Mod,
                _ => return Ok(left),
            };
            self.i += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Res<Expr> {
        if too_deep(self.floor) {
            return Err(TOO_DEEP.into());
        }
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat("+") {
            return Ok(Expr::Plus(Box::new(self.unary()?)));
        }
        self.power()
    }

    fn power(&mut self) -> Res<Expr> {
        let base = self.postfix()?;
        if !self.eat("^") {
            return Ok(base);
        }
        // to the right first: 2^3^2 is 2^9, and the exponent may carry a sign
        let exponent = if matches!(self.peek(), Tok::P("-" | "+" | "!")) { self.unary()? } else { self.power()? };
        Ok(Expr::Bin(Op::Pow, Box::new(base), Box::new(exponent)))
    }

    fn postfix(&mut self) -> Res<Expr> {
        let e = self.primary()?;
        if lvalue(&e) {
            if self.eat("++") {
                return Ok(Expr::IncDec(Box::new(e), 1.0, true));
            }
            if self.eat("--") {
                return Ok(Expr::IncDec(Box::new(e), -1.0, true));
            }
        }
        Ok(e)
    }

    fn getline_target(&mut self) -> Res<Option<Box<Expr>>> {
        if matches!(self.peek(), Tok::Name(_) | Tok::P("$")) {
            let e = self.primary()?;
            if !lvalue(&e) {
                return Err("getline wants a variable to read into".into());
            }
            return Ok(Some(Box::new(e)));
        }
        Ok(None)
    }

    fn list(&mut self, close: &str) -> Res<Vec<Expr>> {
        let mut items = Vec::new();
        self.newlines();
        if self.at(close) {
            return Ok(items);
        }
        loop {
            self.newlines();
            items.push(self.expr()?);
            self.newlines();
            if !self.eat(",") {
                return Ok(items);
            }
        }
    }

    fn primary(&mut self) -> Res<Expr> {
        if too_deep(self.floor) {
            return Err(TOO_DEEP.into());
        }
        match self.next() {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s.into())),
            Tok::Ere(s) => Parser::ere(&s),
            Tok::P("$") => {
                let inner = if self.eat("++") {
                    Expr::IncDec(Box::new(self.primary()?), 1.0, false)
                } else if self.eat("--") {
                    Expr::IncDec(Box::new(self.primary()?), -1.0, false)
                } else if self.eat("-") {
                    Expr::Neg(Box::new(self.primary()?))
                } else {
                    self.primary()?
                };
                Ok(Expr::Field(Box::new(inner)))
            }
            Tok::P(sign @ ("++" | "--")) => {
                let e = self.primary()?;
                if !lvalue(&e) {
                    return Err(format!("{sign} wants a variable"));
                }
                Ok(Expr::IncDec(Box::new(e), if sign == "++" { 1.0 } else { -1.0 }, false))
            }
            Tok::P("-") => Ok(Expr::Neg(Box::new(self.primary()?))),
            Tok::P("+") => Ok(Expr::Plus(Box::new(self.primary()?))),
            Tok::P("!") => Ok(Expr::Not(Box::new(self.primary()?))),
            Tok::P("(") => {
                let outer = std::mem::replace(&mut self.no_gt, false);
                let mut items = self.list(")")?;
                self.no_gt = outer;
                self.expect(")")?;
                if items.len() == 1 && !self.at("in") {
                    return Ok(Expr::Group(Box::new(items.remove(0))));
                }
                if items.is_empty() {
                    return Err("there is nothing between ( and )".into());
                }
                // (i, j) in array
                if !self.eat("in") {
                    return Err("a list in brackets is only for '(i, j) in array'".into());
                }
                let Tok::Name(name) = self.next() else { return Err("'in' wants the name of an array after it".into()) };
                Ok(Expr::In(items, self.array(&name)))
            }
            Tok::Name(name) => {
                if self.eat("[") {
                    let subs = self.list("]")?;
                    self.expect("]")?;
                    if subs.is_empty() {
                        return Err(format!("{name}[] has no subscript"));
                    }
                    return Ok(Expr::Index(self.array(&name), subs));
                }
                Ok(Expr::Var(self.var(&name)))
            }
            Tok::Func(name) => {
                self.expect("(")?;
                let args = self.list(")")?;
                self.expect(")")?;
                let callee = self.function(&name);
                if let Some((caller, _)) = &self.scope {
                    for (k, a) in args.iter().enumerate() {
                        if let Expr::Var(Var::Local(p)) = a {
                            self.handed.push((callee, k, *caller, *p));
                        }
                    }
                }
                Ok(Expr::User(callee, args))
            }
            Tok::Builtin(name) => {
                let args = if self.eat("(") {
                    let a = self.list(")")?;
                    self.expect(")")?;
                    a
                } else if name == "length" {
                    Vec::new()
                } else {
                    return Err(format!("{name} wants its arguments in brackets"));
                };
                // split(s, a): the second is an array, and so are both of asort(a, b)
                let arrays: &[usize] = match name {
                    "split" => &[1],
                    "asort" | "asorti" => &[0, 1],
                    _ => &[],
                };
                for at in arrays {
                    if let (Some(Expr::Var(Var::Local(k))), Some((f, _))) = (args.get(*at), &self.scope) {
                        self.functions[*f].arrays[*k] = true;
                    }
                }
                Ok(Expr::Call(name, args))
            }
            Tok::P("getline") => {
                let into = self.getline_target()?;
                if self.eat("<") {
                    let file = self.primary()?;
                    return Ok(Expr::Getline(Get::File(Box::new(file)), into));
                }
                Ok(Expr::Getline(Get::Main, into))
            }
            _ => {
                self.i -= 1;
                Err(format!("{} is not expected here", self.shown()))
            }
        }
    }

    // ---- statements ------------------------------------------------------------------------------

    /// The end of a simple statement: a semicolon, the end of the line, or the brace that closes the block.
    fn end(&mut self) -> Res<()> {
        if self.eat(";") || *self.peek() == Tok::Newline {
            if *self.peek() == Tok::Newline {
                self.i += 1;
            }
            return Ok(());
        }
        if self.at("}") || *self.peek() == Tok::Eof {
            return Ok(());
        }
        Err(format!("{} is not expected here", self.shown()))
    }

    fn block(&mut self) -> Res<Vec<Stmt>> {
        self.expect("{")?;
        let mut body = Vec::new();
        loop {
            self.gaps();
            if self.eat("}") {
                return Ok(body);
            }
            if *self.peek() == Tok::Eof {
                return Err("a { is not closed".into());
            }
            body.push(self.stmt()?);
        }
    }

    /// The body of a loop or an `if`: one statement, on this line or the next.
    fn body(&mut self) -> Res<Box<Stmt>> {
        if self.eat(";") {
            return Ok(Box::new(Stmt::Block(Vec::new())));
        }
        self.newlines();
        Ok(Box::new(self.stmt()?))
    }

    fn simple(&mut self) -> Res<Stmt> {
        match self.peek().clone() {
            Tok::P(word @ ("print" | "printf")) => {
                self.i += 1;
                self.no_gt = true;
                let items = self.print_items();
                let to = match items {
                    Ok(_) => match self.peek().clone() {
                        Tok::P(how @ (">" | ">>" | "|")) => {
                            self.i += 1;
                            Some(self.concat().map(|e| (how, e)))
                        }
                        _ => None,
                    },
                    Err(_) => None,
                };
                self.no_gt = false;
                let items = items?;
                let to = to.transpose()?;
                if word == "printf" && items.is_empty() {
                    return Err("printf wants a format".into());
                }
                Ok(if word == "print" { Stmt::Print(items, to) } else { Stmt::Printf(items, to) })
            }
            Tok::P("delete") => {
                self.i += 1;
                let Tok::Name(name) = self.next() else { return Err("delete wants the name of an array".into()) };
                let array = self.array(&name);
                if self.eat("[") {
                    let subs = self.list("]")?;
                    self.expect("]")?;
                    return Ok(Stmt::Delete(array, Some(subs)));
                }
                Ok(Stmt::Delete(array, None))
            }
            _ => Ok(Stmt::Expr(self.expr()?)),
        }
    }

    /// What follows print: nothing, a list, or a list in brackets.
    fn print_items(&mut self) -> Res<Vec<Expr>> {
        if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::P(";" | "}" | ">" | ">>" | "|")) {
            return Ok(Vec::new());
        }
        if self.at("(") {
            // print (a, b) > "file": the brackets hold the whole list when nothing but the end follows them
            let mut depth = 0;
            let mut k = self.i;
            while k < self.t.len() {
                match &self.t[k] {
                    Tok::P("(") => depth += 1,
                    Tok::P(")") => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                k += 1;
            }
            if matches!(self.t.get(k + 1), Some(Tok::Newline | Tok::Eof | Tok::P(";" | "}" | ">" | ">>" | "|"))) {
                self.i += 1;
                self.no_gt = false;
                let items = self.list(")");
                self.no_gt = true;
                let items = items?;
                self.expect(")")?;
                return Ok(items);
            }
        }
        let mut items = vec![self.expr()?];
        while self.eat(",") {
            self.newlines();
            items.push(self.expr()?);
        }
        Ok(items)
    }

    fn stmt(&mut self) -> Res<Stmt> {
        if too_deep(self.floor) {
            return Err(TOO_DEEP.into());
        }
        match self.peek().clone() {
            Tok::P("{") => Ok(Stmt::Block(self.block()?)),
            Tok::P("if") => {
                self.i += 1;
                self.expect("(")?;
                let cond = self.expr()?;
                self.expect(")")?;
                let yes = self.body()?;
                // an else may come after the end of the line
                let mark = self.i;
                self.gaps();
                if self.eat("else") {
                    let no = self.body()?;
                    return Ok(Stmt::If(cond, yes, Some(no)));
                }
                self.i = mark;
                Ok(Stmt::If(cond, yes, None))
            }
            Tok::P("while") => {
                self.i += 1;
                self.expect("(")?;
                let cond = self.expr()?;
                self.expect(")")?;
                Ok(Stmt::While(cond, self.body()?))
            }
            Tok::P("do") => {
                self.i += 1;
                let body = self.body()?;
                self.gaps();
                self.expect("while")?;
                self.expect("(")?;
                let cond = self.expr()?;
                self.expect(")")?;
                self.end()?;
                Ok(Stmt::Do(body, cond))
            }
            Tok::P("for") => {
                self.i += 1;
                self.expect("(")?;
                let shape = matches!(self.t.get(self.i + 1), Some(Tok::P("in"))) && matches!(self.t.get(self.i + 3), Some(Tok::P(")")));
                if let (true, Tok::Name(key), Some(Tok::Name(array))) = (shape, self.peek().clone(), self.t.get(self.i + 2).cloned()) {
                    self.i += 4;
                    let key = self.var(&key);
                    let array = self.array(&array);
                    return Ok(Stmt::ForIn(key, array, self.body()?));
                }
                let init = if self.at(";") { None } else { Some(Box::new(self.simple()?)) };
                self.expect(";")?;
                self.newlines();
                let cond = if self.at(";") { None } else { Some(self.expr()?) };
                self.expect(";")?;
                self.newlines();
                let step = if self.at(")") { None } else { Some(Box::new(self.simple()?)) };
                self.expect(")")?;
                Ok(Stmt::For(init, cond, step, self.body()?))
            }
            Tok::P(";") => {
                self.i += 1;
                Ok(Stmt::Block(Vec::new()))
            }
            Tok::P(word @ ("break" | "continue" | "next" | "nextfile")) => {
                self.i += 1;
                self.end()?;
                Ok(match word {
                    "break" => Stmt::Break,
                    "continue" => Stmt::Continue,
                    "next" => Stmt::Next,
                    _ => Stmt::NextFile,
                })
            }
            Tok::P(word @ ("exit" | "return")) => {
                self.i += 1;
                let value = if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::P(";" | "}")) { None } else { Some(self.expr()?) };
                self.end()?;
                if word == "return" && self.scope.is_none() {
                    return Err("return is for inside a function".into());
                }
                Ok(if word == "exit" { Stmt::Exit(value) } else { Stmt::Return(value) })
            }
            _ => {
                let s = self.simple()?;
                self.end()?;
                Ok(s)
            }
        }
    }

    fn program(&mut self) -> Res<Vec<Rule>> {
        let mut rules = Vec::new();
        loop {
            self.gaps();
            match self.peek().clone() {
                Tok::Eof => return Ok(rules),
                Tok::P(word @ ("BEGIN" | "END")) => {
                    self.i += 1;
                    self.newlines();
                    let action = self.block()?;
                    rules.push(Rule { pattern: if word == "BEGIN" { Pattern::Begin } else { Pattern::End }, action: Some(action) });
                }
                Tok::P("function") => {
                    self.i += 1;
                    let name = match self.next() {
                        Tok::Name(n) | Tok::Func(n) => n,
                        _ => return Err("function wants a name".into()),
                    };
                    self.expect("(")?;
                    let mut params = Vec::new();
                    self.newlines();
                    while let Tok::Name(p) = self.peek().clone() {
                        self.i += 1;
                        params.push(p);
                        self.newlines();
                        if !self.eat(",") {
                            break;
                        }
                        self.newlines();
                    }
                    self.expect(")")?;
                    self.newlines();
                    let k = self.function(&name);
                    if self.functions[k].defined {
                        return Err(format!("the function {name} is defined twice"));
                    }
                    self.functions[k].defined = true;
                    self.functions[k].params = params.len();
                    self.functions[k].arrays = vec![false; params.len()];
                    self.scope = Some((k, params));
                    let body = self.block();
                    self.scope = None;
                    self.functions[k].body = body?;
                }
                Tok::P("{") => {
                    let action = self.block()?;
                    rules.push(Rule { pattern: Pattern::Always, action: Some(action) });
                }
                _ => {
                    let first = self.expr()?;
                    let pattern = if self.eat(",") {
                        self.newlines();
                        Pattern::Range(first, self.expr()?)
                    } else {
                        Pattern::When(first)
                    };
                    let action = if self.at("{") { Some(self.block()?) } else { None };
                    rules.push(Rule { pattern, action });
                }
            }
        }
    }
}

pub fn parse(src: &str) -> Result<Program, String> {
    let mut p = Parser {
        t: lex(src)?,
        i: 0,
        globals: Vec::new(),
        index: HashMap::new(),
        functions: Vec::new(),
        scope: None,
        handed: Vec::new(),
        no_gt: false,
        floor: stack_floor(),
    };
    for name in SPECIAL {
        p.global(name);
    }
    let rules = p.program()?;
    if let Some(f) = p.functions.iter().find(|f| !f.defined) {
        return Err(format!("the function {} is called but never defined", f.name));
    }
    // a parameter handed on to a function that uses it as an array is an array here too
    loop {
        let mut changed = false;
        for &(callee, arg, caller, param) in &p.handed {
            if p.functions[callee].arrays.get(arg) == Some(&true) && !p.functions[caller].arrays[param] {
                p.functions[caller].arrays[param] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(Program { rules, functions: p.functions, globals: p.globals })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        let t = lex("a = b / 2 ; $1 ~ /x\\/y[/]z/ { n++ } # note\nf(1) g (2) 0x10 1e3 .5").unwrap();
        assert!(t.contains(&Tok::P("/")));
        assert!(t.contains(&Tok::Ere("x/y[/]z".into())));
        assert!(t.contains(&Tok::Func("f".into())));
        assert!(t.contains(&Tok::Name("g".into())));
        assert!(t.contains(&Tok::Num(16.0)));
        assert!(t.contains(&Tok::Num(1000.0)));
        assert!(t.contains(&Tok::Num(0.5)));
        assert!(lex("\"open").is_err());
    }

    #[test]
    fn grammar() {
        for good in [
            "{ print }",
            "BEGIN { x = 1; y = x ? 2 : 3 }\nEND { print x, y > \"out\" }",
            "/a/, /b/ { n += $2 ^ 2 }",
            "NR > 1 && $1 !~ /^#/",
            "function f(a, b,   i) { for (i in a) b[i] = a[i]; return i }\n{ f(x, y) }",
            "{ if (x) print 1; else print 2 }",
            "{ if (x)\n print 1\nelse\n print 2 }",
            "{ while ((getline line < \"f\") > 0) n++; \"date\" | getline now; close(\"date\") }",
            "{ print(1, 2) > \"/dev/stderr\"; printf \"%d\\n\", $NF-1 | \"sort\" }",
            "{ a[$1, $2]++; if (($1, $2) in a) delete a[$1, $2]; delete a }",
            "{ do { i-- } while (i > 0); for (;;) break }",
            "{ print length, length($0), length() }",
            "{ x = y z; x = y -1; x = -y; x = !y; x = y ** 2; x **= 2 }",
            "{ print > $1 \".txt\" }",
            "{ $(NF+1) = $NF++ + ++$1 }",
        ] {
            if let Err(e) = parse(good) {
                panic!("{good}: {e}");
            }
        }
        for bad in ["{ print ", "{ x = }", "BEGIN", "{ f(1) }", "function f(a) { return } function f(b) { }", "{ 1 = 2 }", "{ a[] }"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    /// A hundred thousand brackets, signs or blocks inside one another are refused: each used to take a
    /// piece of the stack until none was left, which closed the shell. A sum of as many terms is not deep to
    /// read, but it is a tree that deep, and letting go of it must not run out of stack either.
    #[test]
    fn nesting() {
        let many = 100_000;
        for (open, close) in [
            ("(", ")"),
            ("-", ""),
            ("!", ""),
            ("$", ""),
            ("+", ""),
            ("a[", "]"),
            ("length(", ")"),
            ("1 ? ", " : 0"),
            ("x = ", ""),
            ("2 ^ ", ""),
            ("f(", ")"),
        ] {
            let source = format!("function f(a) {{ return a }}\nBEGIN {{ x = {}1{} }}", open.repeat(many), close.repeat(many));
            assert_eq!(parse(&source).err().as_deref(), Some(TOO_DEEP), "{open}");
        }
        for (open, close) in
            [("{", "}"), ("if (1) ", ""), ("if (0) x = 2; else ", ""), ("while (0) ", ""), ("do ", " while (0)"), ("for (;;) ", "")]
        {
            let source = format!("BEGIN {{ {}x = 1{} }}", open.repeat(many), close.repeat(many));
            assert_eq!(parse(&source).err().as_deref(), Some(TOO_DEEP), "{open}");
        }
        for chain in ["1 + ", "1 * ", "1 \"a\" ", "1 || ", "1 && ", "1 ~ ", "1 in a in ", "1 < ", "1, "] {
            let source = format!("BEGIN {{ x = f({}1) }}\nfunction f(a) {{ return a }}", chain.repeat(many));
            match parse(&source) {
                Ok(program) => drop(program),
                Err(e) => assert!(e != TOO_DEEP || chain == "1 < ", "{chain}: {e}"),
            }
            assert!(parse(&format!("BEGIN {{ x = {}1 ) }}", chain.repeat(many))).is_err(), "{chain}");
        }
        // what is merely long is taken
        assert!(parse(&format!("BEGIN {{ x = {}1{} }}", "(".repeat(40), ")".repeat(40))).is_ok());
        assert!(parse(&format!("BEGIN {{ {}x = 1 }}", "if (y) x = 2; else ".repeat(40))).is_ok());
    }
}
