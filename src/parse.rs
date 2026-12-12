//! The command-line grammar of cmd.exe: quoting, `^` escapes, redirection, `&` `&&` `||` `|`,
//! parenthesised blocks, IF and FOR. Input arrives one line at a time (already %-expanded); blocks and
//! `^` continuations pull further lines on demand.

#[derive(Debug, Clone, PartialEq)]
pub enum RKind {
    Out,
    Append,
    In,
    /// `n>&m` / `n<&m`
    Dup(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redir {
    pub fd: u8,
    pub kind: RKind,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Simple {
    /// The command token as typed (quotes kept, carets removed).
    pub name: String,
    /// Everything after it, verbatim: spacing and quotes are preserved for the program that receives it.
    pub tail: String,
    pub redirs: Vec<Redir>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CmpOp {
    Eq,
    Equ,
    Neq,
    Lss,
    Leq,
    Gtr,
    Geq,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cond {
    ErrorLevel(String),
    Exist(String),
    Defined(String),
    CmdExtVersion(String),
    Cmp(String, CmpOp, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IfNode {
    pub icase: bool,
    pub not: bool,
    pub cond: Cond,
    pub then: Node,
    pub els: Option<Node>,
    /// `if`, `not`, the condition keyword and `else` as typed: cmd echoes them back unchanged
    pub words: [String; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForKind {
    Files,
    Dirs,
    /// `/R [root]`, optionally with `/D`
    Recurse(Option<String>, bool),
    Range,
    /// `/F ["options"]`
    Lines(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ForNode {
    pub kind: ForKind,
    pub var: char,
    pub set: String,
    pub body: Node,
    /// `do @command`: the body is not echoed
    pub quiet: bool,
    /// `for`, `in` and `do` as typed
    pub words: [String; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Simple(Simple),
    Block(Vec<Node>, Vec<Redir>),
    Seq(Box<Node>, Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Pipe(Box<Node>, Box<Node>),
    If(Box<IfNode>),
    For(Box<ForNode>),
    /// `@statement`: runs without being echoed
    Quiet(Box<Node>),
}

#[derive(Debug)]
pub enum PErr {
    /// "X was unexpected at this time."
    Unexpected(String),
    /// "The syntax of the command is incorrect."
    Syntax,
    /// Input ended inside a block or continuation: the command is dropped silently.
    Eof,
}

pub struct Parsed {
    pub node: Node,
    /// The line began with `@`: do not echo it.
    pub quiet: bool,
}

const QUOTE: char = '\'';
const NEWLINE: char = '\n';

pub fn is_delim(c: char) -> bool {
    matches!(c, ' ' | '\t' | ',' | ';' | '=' | '\x0B' | '\x0C')
}

pub struct Parser<'a> {
    s: Vec<char>,
    i: usize,
    depth: u32,
    more: &'a mut dyn FnMut() -> Option<String>,
    /// The second reading CALL gives its command: IF and FOR are plain names, and the arguments end at the
    /// first redirection (which is not carried out).
    call_mode: bool,
    /// With the Linux bridge on: in the arguments of a Unix command, 'single quotes' keep | & < > ^ as text.
    unix: bool,
    /// command extensions: off, IF has only ==, EXIST and ERRORLEVEL, and FOR has no switches
    ext: bool,
}

impl<'a> Parser<'a> {
    pub fn new(first: &str, more: &'a mut dyn FnMut() -> Option<String>) -> Parser<'a> {
        Parser { s: first.chars().collect(), i: 0, depth: 0, more, call_mode: false, unix: false, ext: true }
    }

    pub fn unix_quotes(mut self, on: bool) -> Parser<'a> {
        self.unix = on;
        self
    }

    pub fn extensions(mut self, on: bool) -> Parser<'a> {
        self.ext = on;
        self
    }

    pub fn for_call(mut self) -> Parser<'a> {
        self.call_mode = true;
        self
    }

    fn peek(&self) -> char {
        self.s.get(self.i).copied().unwrap_or('\n')
    }
    fn at(&self, k: usize) -> char {
        self.s.get(self.i + k).copied().unwrap_or('\n')
    }
    fn eol(&self) -> bool {
        self.peek() == '\n'
    }
    fn skip_delims(&mut self) {
        while is_delim(self.peek()) {
            self.i += 1;
        }
    }
    fn skip_blank(&mut self) {
        while matches!(self.peek(), ' ' | '\t') {
            self.i += 1;
        }
    }
    fn more_line(&mut self, newline: bool) -> bool {
        match (self.more)() {
            Some(l) => {
                if newline {
                    self.s.push('\n');
                }
                self.s.extend(l.chars());
                true
            }
            None => false,
        }
    }

    fn take(&mut self, n: usize) -> String {
        let end = (self.i + n).min(self.s.len());
        let t: String = self.s[self.i..end].iter().collect();
        self.i = end;
        t
    }

    /// Is the keyword here, followed by something that ends a word?
    fn word(&self, kw: &str, also: &str) -> bool {
        for (k, c) in kw.chars().enumerate() {
            if !self.at(k).eq_ignore_ascii_case(&c) {
                return false;
            }
        }
        let n = self.at(kw.len());
        is_delim(n) || n == '\n' || also.contains(n)
    }

    fn help_after(&self, mut offset: usize) -> bool {
        while is_delim(self.at(offset)) {
            offset += 1;
        }
        self.at(offset) == '/' && self.at(offset + 1) == '?'
    }

    /// `^` outside quotes: the next character is literal. At the end of a line the next line is joined on.
    fn caret(&mut self, out: &mut String) {
        self.i += 1; // the caret
        if self.i >= self.s.len() {
            if self.more_line(false) {
                if self.i < self.s.len() && self.s[self.i] != '\n' {
                    // the first character of the continued line is taken literally too
                    out.push(self.s[self.i]);
                    self.i += 1;
                } else if self.i >= self.s.len() {
                    // an empty line: what is taken literally is its line ending, and the command
                    // carries on with the line after (how scripts put a line feed into a variable)
                    out.push('\n');
                    self.more_line(false);
                }
            }
            return;
        }
        if self.s[self.i] == '\n' {
            return;
        }
        out.push(self.s[self.i]);
        self.i += 1;
    }

    /// One complete command, or `None` for an empty line or a label.
    pub fn parse(mut self) -> Result<Option<Parsed>, PErr> {
        self.skip_delims();
        let mut quiet = false;
        while self.peek() == '@' {
            quiet = true;
            self.i += 1;
            self.skip_delims();
        }
        if self.eol() || self.peek() == ':' || self.stray_close() {
            return Ok(None);
        }
        let node = self.statement0()?;
        self.skip_blank();
        if !self.eol() {
            return Err(PErr::Unexpected(self.rest_token()));
        }
        Ok(Some(Parsed { node, quiet }))
    }

    /// The next token, for "X was unexpected at this time."
    fn rest_token(&self) -> String {
        let mut t = String::new();
        let mut k = self.i;
        while k < self.s.len() && !matches!(self.s[k], ' ' | '\t' | '\n') {
            t.push(self.s[k]);
            k += 1;
        }
        t
    }

    fn at_block_end(&self) -> bool {
        self.depth > 0 && self.peek() == ')'
    }

    /// A `)` on its own where a command should start, outside any block. cmd drops it together with the
    /// rest of the line (`)echo` is different: that is a command name).
    fn stray_close(&self) -> bool {
        // a caret in front changes nothing: `^)` is dropped just the same
        let k = usize::from(self.peek() == '^');
        self.depth == 0 && self.at(k) == ')' && matches!(self.at(k + 1), '\n' | ' ' | '\t' | ',' | ';' | '=' | '&' | '|' | '<' | '>' | '(')
    }

    /// After a binary operator the right-hand side may be on the next line.
    fn continue_after_operator(&mut self) -> Result<(), PErr> {
        self.skip_delims();
        if self.i >= self.s.len() && !self.more_line(false) {
            return Err(PErr::Eof);
        }
        Ok(())
    }

    /// A whole statement; a leading `@` silences all of it.
    fn statement(&mut self) -> Result<Node, PErr> {
        self.skip_delims();
        if self.peek() == '@' {
            while self.peek() == '@' {
                self.i += 1;
                self.skip_delims();
            }
            return Ok(Node::Quiet(Box::new(self.statement0()?)));
        }
        self.statement0()
    }

    // a & b
    fn statement0(&mut self) -> Result<Node, PErr> {
        let left = self.statement1()?;
        self.skip_blank();
        if self.peek() == '&' && self.at(1) != '&' {
            self.i += 1;
            self.skip_delims();
            if self.eol() || self.at_block_end() {
                return Ok(left); // a trailing & is allowed
            }
            if self.stray_close() {
                while !self.eol() {
                    self.i += 1;
                }
                return Ok(left);
            }
            let right = self.statement0()?;
            return Ok(Node::Seq(Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    // a || b
    fn statement1(&mut self) -> Result<Node, PErr> {
        let left = self.statement2()?;
        self.skip_blank();
        if self.peek() == '|' && self.at(1) == '|' {
            self.i += 2;
            self.continue_after_operator()?;
            let right = self.statement1()?;
            return Ok(Node::Or(Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    // a && b
    fn statement2(&mut self) -> Result<Node, PErr> {
        let left = self.statement3()?;
        self.skip_blank();
        if self.peek() == '&' && self.at(1) == '&' {
            self.i += 2;
            self.continue_after_operator()?;
            let right = self.statement2()?;
            return Ok(Node::And(Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    // a | b
    fn statement3(&mut self) -> Result<Node, PErr> {
        let left = self.command()?;
        self.skip_blank();
        if self.peek() == '|' && self.at(1) != '|' {
            self.i += 1;
            self.continue_after_operator()?;
            let right = self.statement3()?;
            return Ok(Node::Pipe(Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn redir_ahead(&self) -> bool {
        let c = self.peek();
        c == '>' || c == '<' || (c.is_ascii_digit() && matches!(self.at(1), '>' | '<'))
    }

    fn command(&mut self) -> Result<Node, PErr> {
        self.skip_delims();
        if self.peek() == '@' {
            while self.peek() == '@' {
                self.i += 1;
                self.skip_delims();
            }
            return Ok(Node::Quiet(Box::new(self.command()?)));
        }
        let mut redirs = Vec::new();
        while self.redir_ahead() {
            let fd = if self.peek().is_ascii_digit() {
                let d = self.peek() as u8 - b'0';
                self.i += 1;
                Some(d)
            } else {
                None
            };
            redirs.push(self.redir(fd)?);
            self.skip_delims();
        }
        match self.peek() {
            '(' => return self.block(redirs),
            ')' if self.depth > 0 => return Err(PErr::Unexpected(")".into())),
            ')' | '^' if self.stray_close() => return Err(PErr::Syntax),
            '&' => return Err(PErr::Unexpected(if self.at(1) == '&' { "&&" } else { "&" }.into())),
            '|' => return Err(PErr::Unexpected(if self.at(1) == '|' { "||" } else { "|" }.into())),
            '\n' => {
                if redirs.is_empty() {
                    return Err(PErr::Syntax);
                }
                return Ok(Node::Simple(Simple { name: String::new(), tail: String::new(), redirs }));
            }
            _ => {}
        }
        if redirs.is_empty() {
            if !self.call_mode && self.word("if", "/") && !self.help_after(2) {
                return self.if_statement();
            }
            if !self.call_mode && self.word("for", "/") && !self.help_after(3) {
                return self.for_statement();
            }
            // inside a block `rem)` is still a remark: it swallows the bracket with the rest of the line
            if self.word("rem", if self.depth > 0 { "&|<>)" } else { "&|<>" }) && !self.help_after(3) {
                // a remark swallows the rest of its line: no operators, no redirection, no continuation
                let start = self.i;
                while !self.eol() {
                    self.i += 1;
                }
                let text: String = self.s[start..self.i].iter().collect();
                return Ok(Node::Simple(Simple { name: text[..3].to_string(), tail: text[3..].to_string(), redirs }));
            }
        }
        let name = self.name_token();
        // grep 'a|b' file, sed 's/^x//': what a Unix command is given in single quotes is all text
        let single = self.unix && crate::unix::lookup(&crate::expand::strip_quotes(&name).to_ascii_lowercase()).is_some();
        let tail = self.tail(&mut redirs, single)?;
        Ok(Node::Simple(Simple { name, tail, redirs }))
    }

    fn name_token(&mut self) -> String {
        let mut name = String::new();
        let mut inq = false;
        while !self.eol() {
            let c = self.peek();
            if inq {
                name.push(c);
                self.i += 1;
                inq = c != '"';
                continue;
            }
            match c {
                '"' => {
                    inq = true;
                    name.push(c);
                    self.i += 1;
                }
                '^' => self.caret(&mut name),
                '&' | '|' | '<' | '>' => break,
                ')' if self.depth > 0 => break,
                c if is_delim(c) => break,
                _ => {
                    name.push(c);
                    self.i += 1;
                }
            }
        }
        name
    }

    /// The rest of a simple command. Redirections are lifted out; everything else is kept verbatim.
    fn tail(&mut self, redirs: &mut Vec<Redir>, single: bool) -> Result<String, PErr> {
        let mut tail = String::new();
        let mut inq = false;
        let mut cut: Option<usize> = None;
        while !self.eol() {
            let c = self.peek();
            if inq {
                tail.push(c);
                self.i += 1;
                inq = c != '"';
                continue;
            }
            match c {
                '"' => {
                    inq = true;
                    tail.push(c);
                    self.i += 1;
                }
                // (the same test as the command's own word splitting makes: an apostrophe inside a word,
                // or one that nothing closes, is not a quote)
                QUOTE
                    if single && {
                        let end = self.s[self.i..].iter().position(|&d| d == NEWLINE).map_or(self.s.len(), |p| self.i + p);
                        crate::unix::opens_quote(&tail.chars().collect::<Vec<_>>(), &self.s[self.i + 1..end])
                    } =>
                {
                    tail.push(c);
                    self.i += 1;
                    while !self.eol() {
                        let d = self.peek();
                        tail.push(d);
                        self.i += 1;
                        if d == QUOTE {
                            break;
                        }
                    }
                }
                '^' => self.caret(&mut tail),
                '&' | '|' => break,
                ')' if self.depth > 0 => break,
                '>' | '<' => {
                    // a digit standing on its own just before the operator names the handle
                    let mut fd = None;
                    let b = tail.as_bytes();
                    if let Some(&last) = b.last() {
                        if last.is_ascii_digit() && (b.len() == 1 || is_delim(b[b.len() - 2] as char)) {
                            fd = Some(last - b'0');
                            tail.pop();
                        }
                    }
                    cut.get_or_insert(tail.len());
                    redirs.push(self.redir(fd)?);
                    // blanks between two redirections vanish; any others stay part of the arguments
                    loop {
                        let start = self.i;
                        self.skip_blank();
                        if !self.redir_ahead() {
                            tail.extend(&self.s[start..self.i]);
                            break;
                        }
                        let fd = if self.peek().is_ascii_digit() {
                            let d = self.peek() as u8 - b'0';
                            self.i += 1;
                            Some(d)
                        } else {
                            None
                        };
                        redirs.push(self.redir(fd)?);
                    }
                }
                _ => {
                    tail.push(c);
                    self.i += 1;
                }
            }
        }
        if self.call_mode {
            if let Some(n) = cut {
                tail.truncate(n);
            }
        }
        Ok(tail)
    }

    /// At `>` `>>` or `<`.
    fn redir(&mut self, fd: Option<u8>) -> Result<Redir, PErr> {
        let input = self.peek() == '<';
        self.i += 1;
        let mut kind = if input { RKind::In } else { RKind::Out };
        if !input && self.peek() == '>' {
            self.i += 1;
            kind = RKind::Append;
        }
        let fd = fd.unwrap_or(if input { 0 } else { 1 });
        if self.peek() == '&' {
            if self.at(1).is_ascii_digit() {
                let m = self.at(1) as u8 - b'0';
                self.i += 2;
                return Ok(Redir { fd, kind: RKind::Dup(m), target: String::new() });
            }
            return Err(PErr::Unexpected("&".into()));
        }
        self.skip_blank();
        let mut target = String::new();
        let mut inq = false;
        while !self.eol() {
            let c = self.peek();
            if inq {
                target.push(c);
                self.i += 1;
                inq = c != '"';
                continue;
            }
            match c {
                '"' => {
                    inq = true;
                    target.push(c);
                    self.i += 1;
                }
                '^' => self.caret(&mut target),
                '&' | '|' | '<' | '>' => break,
                ')' if self.depth > 0 => break,
                c if is_delim(c) => break,
                _ => {
                    target.push(c);
                    self.i += 1;
                }
            }
        }
        if target.is_empty() {
            return Err(PErr::Syntax);
        }
        Ok(Redir { fd, kind, target })
    }

    fn block(&mut self, mut redirs: Vec<Redir>) -> Result<Node, PErr> {
        self.i += 1; // (
        self.depth += 1;
        let mut cmds = Vec::new();
        loop {
            self.skip_delims();
            if self.i >= self.s.len() {
                if !self.more_line(true) {
                    return Err(PErr::Eof);
                }
                continue;
            }
            match self.peek() {
                '\n' => {
                    self.i += 1;
                    continue;
                }
                ')' => {
                    self.i += 1;
                    break;
                }
                ':' => {
                    // a label inside a block is not a command
                    while !self.eol() {
                        self.i += 1;
                    }
                    continue;
                }
                _ => {}
            }
            cmds.push(self.statement()?);
            self.skip_blank();
            if !self.eol() && self.peek() != ')' {
                return Err(PErr::Unexpected(self.rest_token()));
            }
        }
        self.depth -= 1;
        self.skip_blank();
        while self.redir_ahead() {
            let fd = if self.peek().is_ascii_digit() {
                let d = self.peek() as u8 - b'0';
                self.i += 1;
                Some(d)
            } else {
                None
            };
            redirs.push(self.redir(fd)?);
            self.skip_blank();
        }
        Ok(Node::Block(cmds, redirs))
    }

    /// An operand of IF: ends at a delimiter (which includes `=`), an operator or the end of the line.
    fn if_token(&mut self) -> Result<String, PErr> {
        self.skip_delims();
        let mut t = String::new();
        let mut inq = false;
        while !self.eol() {
            let c = self.peek();
            if inq {
                t.push(c);
                self.i += 1;
                inq = c != '"';
                continue;
            }
            match c {
                '"' => {
                    inq = true;
                    t.push(c);
                    self.i += 1;
                }
                '^' => self.caret(&mut t),
                '&' | '|' | '<' | '>' => break,
                ')' if self.depth > 0 => break,
                c if is_delim(c) => break,
                _ => {
                    t.push(c);
                    self.i += 1;
                }
            }
        }
        if t.is_empty() {
            return Err(PErr::Syntax);
        }
        Ok(t)
    }

    fn body(&mut self) -> Result<Node, PErr> {
        self.skip_delims();
        if self.eol() {
            return Err(PErr::Syntax);
        }
        if self.at_block_end() {
            return Err(PErr::Unexpected(")".into()));
        }
        self.statement()
    }

    fn if_statement(&mut self) -> Result<Node, PErr> {
        let mut words = [self.take(2), String::new(), String::new(), String::new()];
        self.skip_delims();
        let mut icase = false;
        if self.ext && self.peek() == '/' && self.at(1).eq_ignore_ascii_case(&'i') {
            icase = true;
            self.i += 2;
            self.skip_delims();
        }
        let mut not = false;
        if self.word("not", "") {
            not = true;
            words[1] = self.take(3);
            self.skip_delims();
        }
        let cond = if self.word("errorlevel", "") {
            words[2] = self.take(10);
            Cond::ErrorLevel(self.if_token()?)
        } else if self.word("exist", "") {
            words[2] = self.take(5);
            Cond::Exist(self.if_token()?)
        } else if self.ext && self.word("defined", "") {
            words[2] = self.take(7);
            Cond::Defined(self.if_token()?)
        } else if self.ext && self.word("cmdextversion", "") {
            words[2] = self.take(13);
            Cond::CmdExtVersion(self.if_token()?)
        } else {
            let left = self.if_token()?;
            self.skip_blank();
            let op = if self.peek() == '=' && self.at(1) == '=' {
                self.i += 2;
                CmpOp::Eq
            } else {
                let mut wd = String::new();
                while self.peek().is_ascii_alphabetic() {
                    wd.push(self.peek().to_ascii_uppercase());
                    self.i += 1;
                }
                match if self.ext { wd.as_str() } else { "" } {
                    "EQU" => CmpOp::Equ,
                    "NEQ" => CmpOp::Neq,
                    "LSS" => CmpOp::Lss,
                    "LEQ" => CmpOp::Leq,
                    "GTR" => CmpOp::Gtr,
                    "GEQ" => CmpOp::Geq,
                    _ => {
                        self.i -= wd.len();
                        let tok = self.rest_token();
                        return Err(if tok.is_empty() { PErr::Syntax } else { PErr::Unexpected(tok) });
                    }
                }
            };
            let right = self.if_token()?;
            Cond::Cmp(left, op, right)
        };
        let then = self.body()?;
        self.skip_blank();
        let mut els = None;
        if self.word("else", "(") {
            words[3] = self.take(4);
            els = Some(self.body()?);
        }
        Ok(Node::If(Box::new(IfNode { icase, not, cond, then, els, words })))
    }

    fn for_statement(&mut self) -> Result<Node, PErr> {
        let mut words = [self.take(3), String::new(), String::new()];
        self.skip_delims();
        let mut kind = ForKind::Files;
        if !self.ext && self.peek() == '/' {
            return Err(PErr::Unexpected(self.rest_token()));
        }
        while self.peek() == '/' {
            let sw = self.at(1).to_ascii_lowercase();
            self.i += 2;
            self.skip_delims();
            match sw {
                'd' => {
                    kind = match kind {
                        ForKind::Recurse(root, _) => ForKind::Recurse(root, true),
                        _ => ForKind::Dirs,
                    }
                }
                'l' => kind = ForKind::Range,
                'r' => {
                    let dirs = kind == ForKind::Dirs;
                    let mut root = None;
                    if self.peek() != '%' && self.peek() != '/' {
                        root = Some(self.plain_token());
                        self.skip_delims();
                    }
                    kind = ForKind::Recurse(root, dirs);
                }
                'f' => {
                    let mut opts = String::new();
                    if self.peek() != '%' {
                        opts = self.plain_token();
                        if opts.len() >= 2 && opts.starts_with('"') && opts.ends_with('"') {
                            opts = opts[1..opts.len() - 1].to_string();
                        }
                        self.skip_delims();
                    }
                    kind = ForKind::Lines(opts);
                }
                _ => return Err(PErr::Unexpected(format!("/{}", self.at(0)))),
            }
        }
        if self.peek() != '%' || self.at(1) == '\n' {
            let tok = self.rest_token();
            return Err(if tok.is_empty() { PErr::Syntax } else { PErr::Unexpected(tok) });
        }
        // a second % here means %%i typed at the prompt, where a single % is wanted
        if self.at(1) == '%' {
            return Err(PErr::Unexpected(self.rest_token()));
        }
        let var = self.at(1);
        self.i += 2;
        self.skip_delims();
        if !self.word("in", "(") {
            let tok = self.rest_token();
            return Err(if tok.is_empty() { PErr::Syntax } else { PErr::Unexpected(tok) });
        }
        words[1] = self.take(2);
        self.skip_delims();
        if self.peek() != '(' {
            let tok = self.rest_token();
            return Err(if tok.is_empty() { PErr::Syntax } else { PErr::Unexpected(tok) });
        }
        self.i += 1;
        let mut set = String::new();
        let mut inq = false;
        loop {
            if self.i >= self.s.len() {
                if !self.more_line(true) {
                    return Err(PErr::Eof);
                }
                continue;
            }
            let c = self.s[self.i];
            if c == '\n' {
                set.push(' ');
                self.i += 1;
                inq = false;
                continue;
            }
            if inq {
                set.push(c);
                self.i += 1;
                inq = c != '"';
                continue;
            }
            match c {
                '"' => {
                    inq = true;
                    set.push(c);
                    self.i += 1;
                }
                '^' => self.caret(&mut set),
                ')' => {
                    self.i += 1;
                    break;
                }
                '&' | '|' | '<' | '>' => return Err(PErr::Unexpected(c.to_string())),
                _ => {
                    set.push(c);
                    self.i += 1;
                }
            }
        }
        self.skip_delims();
        if !self.word("do", "(") {
            let tok = self.rest_token();
            return Err(if tok.is_empty() { PErr::Syntax } else { PErr::Unexpected(tok) });
        }
        words[2] = self.take(2);
        self.skip_delims();
        let quiet = self.peek() == '@';
        while self.peek() == '@' {
            self.i += 1;
            self.skip_delims();
        }
        if self.eol() || self.at_block_end() {
            return Err(PErr::Syntax);
        }
        let body = self.statement0()?;
        Ok(Node::For(Box::new(ForNode { kind, var, set, body, quiet, words })))
    }

    /// A whitespace-delimited token that may be quoted (FOR's root folder and options).
    fn plain_token(&mut self) -> String {
        let mut t = String::new();
        let mut inq = false;
        while !self.eol() {
            let c = self.peek();
            if !inq && matches!(c, ' ' | '\t') {
                break;
            }
            if c == '"' {
                inq = !inq;
            } else if c == '^' && !inq {
                self.caret(&mut t);
                continue;
            }
            t.push(c);
            self.i += 1;
        }
        t
    }
}

// ---- turning a parsed command back into text ------------------------------------------------------
//
// Two forms, both measured from cmd.exe: what `echo on` prints before a command runs, and the single
// line handed to a child shell for one side of a pipe. They differ in spacing, and the pipe form
// repeats cmd's own quirks (an IF with anything but `==` does not survive it there either).

impl Redir {
    fn show(&self, out: &mut String) {
        out.push((b'0' + self.fd) as char);
        match &self.kind {
            RKind::Out => out.push('>'),
            RKind::Append => out.push_str(">>"),
            RKind::In => out.push('<'),
            RKind::Dup(m) => {
                out.push_str(if self.fd == 0 { "<&" } else { ">&" });
                out.push((b'0' + m) as char);
            }
        }
        out.push_str(&self.target);
    }
}

/// The items of a FOR set separated by single blanks, as cmd shows them.
fn set_items(set: &str) -> String {
    let mut out = String::new();
    let mut cur = String::new();
    let mut inq = false;
    for c in set.chars().chain(std::iter::once(' ')) {
        if c == '"' {
            inq = !inq;
            cur.push(c);
        } else if !inq && is_delim(c) {
            if !cur.is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&cur);
                cur.clear();
            }
        } else {
            cur.push(c);
        }
    }
    out.push_str(&cur);
    out
}

/// The command as cmd echoes it before running it (`echo on`), or with `one_line` as it is handed to a
/// child shell for one side of a pipe.
pub fn show(n: &Node, one_line: bool) -> String {
    let mut out = String::new();
    show_into(n, &mut out, one_line);
    out
}

/// In the pipe form a blank goes in front of an operator, a redirection or `)` only where the text does
/// not already end with one.
fn gap(out: &mut String) {
    if !out.ends_with(' ') {
        out.push(' ');
    }
}

fn show_into(n: &Node, out: &mut String, one_line: bool) {
    let binary = |a: &Node, op: &str, b: &Node, out: &mut String| {
        show_into(a, out, one_line);
        if one_line {
            gap(out);
        } else {
            out.push(' ');
        }
        out.push_str(op);
        out.push(' ');
        show_into(b, out, one_line);
    };
    match n {
        Node::Simple(c) => {
            out.push_str(&c.name);
            out.push_str(&c.tail);
            if one_line {
                for r in &c.redirs {
                    gap(out);
                    r.show(out);
                }
            } else {
                if !c.tail.is_empty() {
                    out.push(' ');
                }
                for r in &c.redirs {
                    r.show(out);
                    out.push(' ');
                }
            }
        }
        Node::Block(cmds, redirs) => {
            if one_line {
                for r in redirs {
                    r.show(out);
                    out.push(' ');
                }
                out.push_str("( ");
                for (k, c) in cmds.iter().enumerate() {
                    if k > 0 {
                        gap(out);
                        out.push_str("& ");
                    }
                    show_into(c, out, true);
                }
                gap(out);
                out.push(')');
                return;
            }
            out.push('(');
            let multi = cmds.len() > 1;
            if multi {
                out.push_str("\r\n");
            }
            for (k, c) in cmds.iter().enumerate() {
                if k > 0 {
                    out.push_str(" \r\n ");
                }
                show_into(c, out, false);
            }
            if multi {
                out.push_str("\r\n");
            }
            out.push(')');
            for r in redirs {
                out.push(' ');
                r.show(out);
            }
            out.push(' ');
        }
        Node::Seq(a, b) => binary(a, "&", b, out),
        Node::And(a, b) => binary(a, "&&", b, out),
        Node::Or(a, b) => binary(a, "||", b, out),
        Node::Pipe(a, b) => binary(a, "|", b, out),
        Node::Quiet(inner) => {
            if one_line {
                out.push_str("@ ");
                show_into(inner, out, true);
                out.push(' ');
            }
        }
        Node::If(f) => {
            out.push_str(&f.words[0]);
            out.push(' ');
            if f.icase {
                out.push_str("/I ");
            }
            if f.not {
                out.push_str(&f.words[1]);
                out.push(' ');
            }
            match (&f.cond, one_line) {
                (Cond::ErrorLevel(v) | Cond::Exist(v) | Cond::Defined(v) | Cond::CmdExtVersion(v), false) => {
                    out.push_str(&f.words[2]);
                    out.push(' ');
                    out.push_str(v);
                }
                (Cond::Cmp(l, op, r), false) => {
                    out.push_str(l);
                    out.push_str(match op {
                        CmpOp::Eq => " == ",
                        CmpOp::Equ => " EQU ",
                        CmpOp::Neq => " NEQ ",
                        CmpOp::Lss => " LSS ",
                        CmpOp::Leq => " LEQ ",
                        CmpOp::Gtr => " GTR ",
                        CmpOp::Geq => " GEQ ",
                    });
                    out.push_str(r);
                }
                // the pipe form loses every keyword and operator except `==`, exactly as cmd's does
                (Cond::Cmp(l, CmpOp::Eq, r), true) => {
                    out.push_str(l);
                    out.push_str("== ");
                    out.push_str(r);
                }
                (Cond::Cmp(l, _, r), true) => {
                    out.push_str(l);
                    out.push(' ');
                    out.push_str(r);
                }
                (Cond::ErrorLevel(v) | Cond::Exist(v) | Cond::Defined(v) | Cond::CmdExtVersion(v), true) => out.push_str(v),
            }
            out.push(' ');
            show_into(&f.then, out, one_line);
            if let Some(e) = &f.els {
                out.push(' ');
                out.push_str(&f.words[3]);
                out.push(' ');
                show_into(e, out, one_line);
            }
        }
        Node::For(f) => {
            if one_line {
                out.push_str("FOR ");
            } else {
                out.push_str(&f.words[0]);
                out.push(' ');
            }
            let mut plain_set = true;
            match &f.kind {
                ForKind::Files => {}
                // cmd really does echo `for /D` as `for / `
                ForKind::Dirs => out.push_str(if one_line { "/D " } else { "/ " }),
                ForKind::Range => out.push_str("/L "),
                ForKind::Recurse(root, dirs) => {
                    if *dirs {
                        out.push_str("/D ");
                    }
                    out.push_str("/R ");
                    if let Some(r) = root {
                        out.push_str(r);
                        out.push(' ');
                    }
                }
                ForKind::Lines(opts) => {
                    plain_set = false;
                    out.push_str("/F ");
                    if !opts.is_empty() {
                        out.push('"');
                        out.push_str(opts);
                        out.push_str("\" ");
                    }
                }
            }
            out.push('%');
            out.push(f.var);
            let (in_word, do_word) = if one_line { ("in", "do") } else { (f.words[1].as_str(), f.words[2].as_str()) };
            out.push(' ');
            out.push_str(in_word);
            out.push_str(" (");
            if plain_set {
                out.push_str(&set_items(&f.set));
            } else {
                out.push_str(f.set.trim());
            }
            out.push_str(") ");
            out.push_str(do_word);
            out.push(' ');
            if f.quiet && one_line {
                out.push_str("@ ");
                show_into(&f.body, out, true);
                out.push(' ');
            } else {
                if f.quiet {
                    out.push('@');
                }
                show_into(&f.body, out, one_line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse1(line: &str) -> Node {
        let mut none = || None;
        Parser::new(line, &mut none).parse().ok().flatten().expect("a command").node
    }

    #[test]
    fn precedence_and_text_preserved() {
        match parse1("echo a  b & echo c || echo d && echo e | more") {
            Node::Seq(a, b) => {
                assert_eq!(*a, Node::Simple(Simple { name: "echo".into(), tail: " a  b ".into(), redirs: vec![] }));
                assert!(matches!(*b, Node::Or(_, _)));
            }
            n => panic!("{n:?}"),
        }
    }

    #[test]
    fn redirection_handles() {
        let Node::Simple(c) = parse1("echo foo 2>nul x") else { panic!() };
        assert_eq!(c.tail, " foo  x");
        assert_eq!(c.redirs, vec![Redir { fd: 2, kind: RKind::Out, target: "nul".into() }]);
        // a digit glued to a word is text, not a handle
        let Node::Simple(c) = parse1("echo foo2>nul") else { panic!() };
        assert_eq!(c.tail, " foo2");
        assert_eq!(c.redirs[0].fd, 1);
        let Node::Simple(c) = parse1("prog >>log.txt 2>&1") else { panic!() };
        assert_eq!(
            c.redirs,
            vec![
                Redir { fd: 1, kind: RKind::Append, target: "log.txt".into() },
                Redir { fd: 2, kind: RKind::Dup(1), target: String::new() }
            ]
        );
    }

    #[test]
    fn carets_and_quotes() {
        let Node::Simple(c) = parse1("echo a ^& b \"c & d\" ^^") else { panic!() };
        assert_eq!(c.tail, " a & b \"c & d\" ^");
    }

    #[test]
    fn blocks_pull_more_lines() {
        let mut lines = vec![")".to_string(), "echo b".to_string(), "echo a".to_string()];
        let mut more = || lines.pop();
        let p = Parser::new("if 1==1 (", &mut more).parse().ok().flatten().unwrap();
        let Node::If(f) = p.node else { panic!() };
        let Node::Block(cmds, _) = f.then else { panic!() };
        assert_eq!(cmds.len(), 2);
    }

    #[test]
    fn if_else_and_for() {
        let Node::If(f) = parse1("if /i not \"a b\"==\"A B\" (echo x) else echo y") else { panic!() };
        assert!(f.icase && f.not && f.els.is_some());
        assert_eq!(f.cond, Cond::Cmp("\"a b\"".into(), CmpOp::Eq, "\"A B\"".into()));
        let Node::For(f) = parse1("for /f \"tokens=1,2 delims=,\" %a in ('type x') do echo %a & echo z") else { panic!() };
        assert_eq!(f.kind, ForKind::Lines("tokens=1,2 delims=,".into()));
        assert_eq!(f.set, "'type x'");
        assert!(matches!(f.body, Node::Seq(_, _)));
    }

    #[test]
    fn errors() {
        let mut none = || None;
        assert!(matches!(Parser::new("& echo x", &mut none).parse(), Err(PErr::Unexpected(t)) if t == "&"));
        let mut none = || None;
        assert!(matches!(Parser::new("if", &mut none).parse(), Err(PErr::Syntax)));
        let mut none = || None;
        assert!(matches!(Parser::new("(echo a", &mut none).parse(), Err(PErr::Eof)));
    }

    #[test]
    fn echo_text() {
        assert_eq!(show(&parse1("echo a & echo b"), false), "echo a   & echo b ");
        assert_eq!(show(&parse1("echo x >f.txt"), false), "echo x  1>f.txt ");
        assert_eq!(show(&parse1("if 1==1 echo yes"), false), "if 1 == 1 echo yes ");
        // measured from cmd.exe
        assert_eq!(show(&parse1("echo a|find \"a\""), false), "echo a  | find \"a\" ");
        assert_eq!(show(&parse1("echo a&&echo b||echo c"), false), "echo a  && echo b  || echo c ");
        assert_eq!(show(&parse1("(echo a&echo b)"), false), "(echo a  & echo b ) ");
        assert_eq!(show(&parse1("(echo a)>nul"), false), "(echo a ) 1>nul ");
        assert_eq!(show(&parse1("echo x >nul 2>&1 y"), false), "echo x  y 1>nul 2>&1 ");
        assert_eq!(show(&parse1("cd>nul"), false), "cd1>nul ");
        assert_eq!(show(&parse1("cd >nul"), false), "cd  1>nul ");
        assert_eq!(show(&parse1("IF NOT ERRORLEVEL 1 REM"), false), "IF NOT ERRORLEVEL 1 REM");
        assert_eq!(show(&parse1("if /i a==A rem"), false), "if /I a == A rem");
        assert_eq!(show(&parse1("if 1==1 (echo a) else (echo b)"), false), "if 1 == 1 (echo a )  else (echo b ) ");
        assert_eq!(show(&parse1("For /L %i In (1,1,1) Do Rem"), false), "For /L %i In (1 1 1) Do Rem");
        assert_eq!(show(&parse1("for %i in (a,b;c=d \"e f\") do @echo q"), false), "for %i in (a b c d \"e f\") do @echo q ");
        assert_eq!(show(&parse1("for /d %d in (*) do rem"), false), "for / %d in (*) do rem");
        assert_eq!(show(&parse1("if 1==1 @echo x"), false), "if 1 == 1 ");
        assert_eq!(show(&parse1("( @echo x )"), false), "() ");
    }

    #[test]
    fn pipe_child_text() {
        assert_eq!(show(&parse1("call echo x "), true), "call echo x ");
        assert_eq!(show(&parse1("echo y >f.txt 2>&1"), true), "echo y 1>f.txt 2>&1");
        assert_eq!(show(&parse1("echo y>f.txt"), true), "echo y 1>f.txt");
        assert_eq!(show(&parse1("(echo y&echo z)"), true), "( echo y & echo z )");
        assert_eq!(show(&parse1("(echo y )"), true), "( echo y )");
        assert_eq!(show(&parse1("(echo y) 2>&1"), true), "2>&1 ( echo y )");
        assert_eq!(show(&parse1("if 1==2 (echo no) else echo y"), true), "if 1== 2 ( echo no ) else echo y");
        assert_eq!(show(&parse1("if /i not \"a\"==\"b\" echo y"), true), "if /I not \"a\"== \"b\" echo y");
        assert_eq!(show(&parse1("for /l %i in (1,1,1) do echo y"), true), "FOR /L %i in (1 1 1) do echo y");
        assert_eq!(show(&parse1("for /d %d in (dd) do @echo y"), true), "FOR /D %d in (dd) do @ echo y ");
        assert_eq!(show(&parse1("echo x | @echo y"), true), "echo x | @ echo y ");
        assert_eq!(show(&parse1("(@echo y)"), true), "( @ echo y )");
    }

    #[test]
    fn single_quotes_for_unix_commands() {
        let unix = |line: &str| {
            let mut none = || None;
            Parser::new(line, &mut none).unix_quotes(true).parse().ok().flatten().expect("a command").node
        };
        let tail = |n: &Node| match n {
            Node::Simple(c) => c.tail.clone(),
            other => panic!("{other:?}"),
        };
        // operators and carets in single quotes are text, and the text stays as typed
        assert_eq!(tail(&unix("grep 'a|b' f.txt")), " 'a|b' f.txt");
        assert_eq!(tail(&unix("sed 's/^x//;s/a&b/<c>/' f")), " 's/^x//;s/a&b/<c>/' f");
        assert_eq!(tail(&unix("grep -E '(a|b)$' \"x y\"")), " -E '(a|b)$' \"x y\"");
        let Node::Pipe(a, b) = unix("grep 'a|b' f | sort") else { panic!() };
        assert_eq!((tail(&a), tail(&b)), (" 'a|b' f ".to_string(), String::new()));
        // an apostrophe in a word, or one that nothing closes, is no quote
        assert!(matches!(unix("grep don't f | sort | grep can't"), Node::Pipe(..)));
        assert!(matches!(unix("grep ' f | sort"), Node::Pipe(..)));
        // inside double quotes it is a character like any other
        assert!(matches!(unix("grep \"it's\" f | grep 'x'"), Node::Pipe(..)));
        // inside a block the bracket in quotes does not close it
        let Node::Block(cmds, _) = unix("(grep 'a)b' f)") else { panic!() };
        assert_eq!(tail(&cmds[0]), " 'a)b' f");
        // other commands, and every command when the bridge is off, are read as cmd reads them
        assert!(matches!(unix("echo 'a|b'"), Node::Pipe(..)));
        assert!(matches!(parse1("grep 'a|b' f"), Node::Pipe(..)));
    }

    #[test]
    fn blanks_around_redirections() {
        let Node::Simple(c) = parse1("echo y   >a.txt   2>&1") else { panic!() };
        assert_eq!(c.tail, " y   ");
        let Node::Block(cmds, _) = parse1("(echo y  1>a.txt )") else { panic!() };
        let Node::Simple(c) = &cmds[0] else { panic!() };
        assert_eq!(c.tail, " y   ");
    }
}
