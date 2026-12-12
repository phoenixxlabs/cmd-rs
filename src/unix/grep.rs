//! grep and sed: the two that live on regular expressions.

use super::regex::{substitute, Regex};
use super::*;
use std::collections::VecDeque;

struct Grep<'a> {
    cmd: &'a str,
    patterns: Vec<Regex>,
    /// one plain ASCII pattern: lines can be tested as bytes
    needle: Option<Vec<u8>>,
    invert: bool,
    number: bool,
    count: bool,
    list: bool,
    list_without: bool,
    only: bool,
    quiet: bool,
    word: bool,
    as_text: bool,
    with_name: bool,
    colour: bool,
    no_messages: bool,
    before: usize,
    after: usize,
    max: Option<usize>,
    include: Vec<String>,
    exclude: Vec<String>,
    exclude_dir: Vec<String>,
    matched: bool,
    errors: bool,
    printed: bool,
    done: bool,
    out: Out,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Grep<'_> {
    /// The leftmost match at or after `from`, and of those the longest.
    fn first(&self, s: &[char], from: usize) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        for re in &self.patterns {
            let mut at = from;
            while at <= s.len() {
                let Some(caps) = re.find(s, at) else { break };
                let (a, b) = caps[0].unwrap_or((at, at));
                if self.word && ((a > 0 && is_word(s[a - 1])) || (b < s.len() && is_word(s[b])) || a == b) {
                    at = a + 1;
                    continue;
                }
                if best.is_none_or(|(ba, bb)| a < ba || (a == ba && b > bb)) {
                    best = Some((a, b));
                }
                break;
            }
        }
        best
    }

    /// Is this line one to print? The line as characters comes back when it had to be made.
    fn test(&self, body: &[u8]) -> (bool, Option<Vec<char>>) {
        if let Some(needle) = &self.needle {
            if !(self.only || self.colour) {
                let hit = needle.is_empty() || body.windows(needle.len()).any(|w| w == &needle[..]);
                return (hit != self.invert, None);
            }
        }
        if self.word && !(self.only || self.colour) {
            // a whole word somewhere: the match, with no word character on either side of it
            let text = decode(body);
            let hit = self.patterns.iter().any(|re| {
                let mut at = 0;
                while at <= text.len() {
                    let Some((a, b)) = re.span(&text, at) else { break };
                    let inside =
                        a == b || text[..a].chars().next_back().is_some_and(is_word) || text[b..].chars().next().is_some_and(is_word);
                    if !inside {
                        return true;
                    }
                    at = a + text[a..].chars().next().map_or(1, char::len_utf8);
                }
                false
            });
            return (hit != self.invert, None);
        }
        if !(self.word || self.only || self.colour) {
            // only yes or no is wanted: the text as it is, no characters to count
            let text = decode(body);
            let hit = self.patterns.iter().any(|re| re.is_match(&text));
            return (hit != self.invert, None);
        }
        let chars: Vec<char> = decode(body).chars().collect();
        let hit = self.first(&chars, 0).is_some();
        (hit != self.invert, Some(chars))
    }

    fn prefix(&mut self, label: &str, n: usize, sep: char) {
        let mut p = String::new();
        if self.with_name {
            if self.colour {
                p.push_str(&format!("\x1b[35m\x1b[K{label}\x1b[m\x1b[K\x1b[36m\x1b[K{sep}\x1b[m\x1b[K"));
            } else {
                p.push_str(&format!("{label}{sep}"));
            }
        }
        if self.number {
            if self.colour {
                p.push_str(&format!("\x1b[32m\x1b[K{n}\x1b[m\x1b[K\x1b[36m\x1b[K{sep}\x1b[m\x1b[K"));
            } else {
                p.push_str(&format!("{n}{sep}"));
            }
        }
        self.out.text(&p);
    }

    fn emit(&mut self, label: &str, n: usize, sep: char, body: &[u8], chars: Option<Vec<char>>, end: &[u8]) {
        let marked = sep == ':' && !self.invert && (self.only || self.colour);
        if !marked {
            if self.only {
                return;
            }
            self.prefix(label, n, sep);
            self.out.bytes(body);
            self.out.bytes(end);
            return;
        }
        let chars = chars.unwrap_or_else(|| decode(body).chars().collect());
        let colour = self.colour;
        let paint = move |m: &[char]| -> String {
            let m: String = m.iter().collect();
            if colour {
                format!("\x1b[01;31m\x1b[K{m}\x1b[m\x1b[K")
            } else {
                m
            }
        };
        let mut at = 0;
        let mut line = String::new();
        while at <= chars.len() {
            let Some((a, b)) = self.first(&chars, at) else { break };
            if b > a {
                if self.only {
                    let text = paint(&chars[a..b]);
                    self.prefix(label, n, sep);
                    self.out.text(&text);
                    self.out.bytes(end);
                } else {
                    line.extend(&chars[at..a]);
                    line.push_str(&paint(&chars[a..b]));
                }
                at = b;
            } else {
                if !self.only && a < chars.len() {
                    line.extend(&chars[at..=a]);
                }
                at = a + 1;
            }
        }
        if !self.only {
            if at < chars.len() {
                line.extend(&chars[at..]);
            }
            self.prefix(label, n, sep);
            self.out.text(&line);
            self.out.bytes(end);
        }
    }

    fn file(&mut self, name: &str) {
        let mut src = match Source::open(name, true) {
            Ok(s) => s,
            Err(e) => {
                self.errors = true;
                if !self.no_messages {
                    self.out.fail(self.cmd, &e);
                }
                return;
            }
        };
        let binary = src.binary && !self.as_text;
        let label = if name == "-" { "(standard input)" } else { name };
        let context = self.before > 0 || self.after > 0;
        let (mut n, mut hits, mut after_left, mut last_printed) = (0usize, 0usize, 0usize, 0usize);
        let mut held: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
        while let Some(l) = src.line() {
            n += 1;
            let (selected, chars) = self.test(l.body);
            if selected {
                hits += 1;
                self.matched = true;
                if self.quiet {
                    self.done = true;
                    return;
                }
                if self.list {
                    break;
                }
                if !(self.count || self.list_without) {
                    if binary {
                        self.out.line(&format!("Binary file {label} matches"));
                        break;
                    }
                    let first = held.front().map_or(n, |h| h.0);
                    if context && self.printed && !(last_printed != 0 && first == last_printed + 1) {
                        self.out.text(if self.colour { "\x1b[36m\x1b[K--\x1b[m\x1b[K\r\n" } else { "--\r\n" });
                    }
                    for (hn, text) in std::mem::take(&mut held) {
                        self.emit(label, hn, '-', &text, None, l.end);
                    }
                    self.emit(label, n, ':', l.body, chars, l.end);
                    self.printed = true;
                    last_printed = n;
                    after_left = self.after;
                }
                if self.max.is_some_and(|m| hits >= m) {
                    break;
                }
            } else if after_left > 0 {
                self.emit(label, n, '-', l.body, None, l.end);
                after_left -= 1;
                last_printed = n;
            } else if self.before > 0 {
                held.push_back((n, l.body.to_vec()));
                if held.len() > self.before {
                    held.pop_front();
                }
            }
            if src.idle() {
                self.out.flush();
            }
            if self.out.stop() {
                self.done = true;
                return;
            }
        }
        if self.count {
            self.prefix(label, 0, ':');
            self.out.line(&hits.to_string());
        }
        if (self.list && hits > 0) || (self.list_without && hits == 0) {
            let shown = if self.colour { format!("\x1b[35m\x1b[K{label}\x1b[m\x1b[K") } else { label.to_string() };
            self.out.line(&shown);
        }
    }

    fn tree(&mut self, dir: &str) {
        let entries = match list(dir) {
            Ok(v) => v,
            Err(code) => {
                self.errors = true;
                if !self.no_messages {
                    self.out.fail(self.cmd, &format!("{dir}: {}", os_error(code)));
                }
                return;
            }
        };
        let any = |globs: &[String], name: &str| globs.iter().any(|g| wild_str(g, name, true));
        for e in entries {
            if self.done {
                return;
            }
            let path = join(dir, &e.name);
            if e.is_dir() {
                if !is_link(&path, e.attr) && !any(&self.exclude_dir, &e.name) {
                    self.tree(&path);
                }
            } else if (self.include.is_empty() || any(&self.include, &e.name)) && !any(&self.exclude, &e.name) {
                self.file(&path);
            }
        }
    }
}

pub fn grep(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let valued = [
        "e",
        "f",
        "A",
        "B",
        "C",
        "m",
        "regexp",
        "file",
        "after-context",
        "before-context",
        "context",
        "max-count",
        "include",
        "exclude",
        "exclude-dir",
        "d",
        "D",
        "binary-files",
        "label",
    ];
    let o = options!(cmd, tail, &valued, Numbers::Flags);
    let fixed = cmd == "fgrep" || o.any(&["F", "fixed-strings"]);
    let extended = cmd == "egrep" || o.any(&["E", "P", "extended-regexp", "perl-regexp"]);
    let icase = o.any(&["i", "y", "ignore-case"]);
    let (word, whole) = (o.any(&["w", "word-regexp"]), o.any(&["x", "line-regexp"]));
    let mut args = o.args.clone();
    let mut texts: Vec<String> = o.vals(&["e", "regexp"]).iter().map(|s| s.to_string()).collect();
    let pattern_files = o.vals(&["f", "file"]);
    for f in &pattern_files {
        match text_of(&to_windows(f)) {
            Ok(d) => texts.extend(decode(&d).lines().map(str::to_string)),
            Err(e) => return fail(cmd, &e) + 1,
        }
    }
    if texts.is_empty() && pattern_files.is_empty() {
        if args.is_empty() {
            io::errln("Usage: grep [OPTION]... PATTERNS [FILE]...\r\nTry 'grep --help' for more information.");
            return 2;
        }
        texts.push(args.remove(0).text);
    }
    // each line of a pattern is a pattern of its own
    let texts: Vec<String> = texts.iter().flat_map(|t| t.split('\n').map(|s| s.trim_end_matches('\r').to_string())).collect();
    let special: &[char] =
        if extended { &['\\', '[', '.', '*', '^', '$', '+', '?', '(', ')', '{', '|'] } else { &['\\', '[', '.', '*', '^', '$'] };
    let mut patterns = Vec::new();
    let mut plain = true;
    for t in &texts {
        let literal = fixed || !t.contains(special);
        plain &= literal;
        let re = if literal {
            Regex::fixed(t, icase)
        } else {
            match Regex::new(t, extended, icase) {
                Ok(r) => r,
                Err(e) => return fail(cmd, &e) + 1,
            }
        };
        patterns.push(if whole { re.anchored() } else { re });
    }
    let needle = (texts.len() == 1 && plain && texts[0].is_ascii() && !icase && !word && !whole).then(|| texts[0].as_bytes().to_vec());
    let number = |names: &[&str]| o.num(names).ok().flatten();
    let around = number(&["C", "context"]).or(o.digits()).unwrap_or(0);
    let out = Out::new();
    let colour = match o.val(&["color", "colour"]) {
        Some("always") => true,
        Some("never") => false,
        _ => out.colours(),
    };
    let recursive = o.any(&["r", "R", "recursive", "dereference-recursive"]);
    let mut files = operands(&args);
    if files.is_empty() {
        files.push(if recursive { String::new() } else { "-".to_string() });
    }
    let globs = |name: &str| -> Vec<String> { o.vals(&[name]).iter().map(|s| s.to_string()).collect() };
    let mut g = Grep {
        cmd,
        patterns,
        needle,
        invert: o.any(&["v", "invert-match"]),
        number: o.any(&["n", "line-number"]),
        count: o.any(&["c", "count"]),
        list: o.any(&["l", "files-with-matches"]),
        list_without: o.any(&["L", "files-without-match"]),
        only: o.any(&["o", "only-matching"]),
        quiet: o.any(&["q", "quiet", "silent"]),
        word,
        as_text: o.any(&["a", "text"]),
        with_name: ((files.len() > 1 || recursive) && !o.any(&["h", "no-filename"])) || o.any(&["H", "with-filename"]),
        colour,
        no_messages: o.any(&["s", "no-messages"]),
        before: number(&["B", "before-context"]).unwrap_or(around),
        after: number(&["A", "after-context"]).unwrap_or(around),
        max: number(&["m", "max-count"]),
        include: globs("include"),
        exclude: globs("exclude"),
        exclude_dir: globs("exclude-dir"),
        matched: false,
        errors: false,
        printed: false,
        done: false,
        out,
    };
    for f in &files {
        if g.done {
            break;
        }
        if f.is_empty() {
            g.tree("");
        } else if f != "-" && is_dir(f) {
            if recursive {
                g.tree(f);
            } else {
                g.errors = true;
                if !g.no_messages {
                    g.out.fail(cmd, &format!("{f}: Is a directory"));
                }
            }
        } else {
            g.file(f);
        }
    }
    if g.errors && !(g.quiet && g.matched) {
        2
    } else {
        i32::from(!g.matched)
    }
}

enum Addr {
    Line(usize),
    Last,
    Re(Regex),
    /// first~step
    Step(usize, usize),
}

enum Addr2 {
    At(Addr),
    Plus(usize),
}

enum Op {
    Subst {
        re: Regex,
        rep: Vec<char>,
        global: bool,
        nth: usize,
        print: bool,
    },
    Translate(Vec<char>, Vec<char>),
    Append(String),
    Insert(String),
    Change(String),
    Delete,
    DeleteFirst,
    Print,
    PrintFirst,
    List,
    Quit(bool, i32),
    LineNumber,
    Next,
    NextAppend,
    Hold,
    HoldAppend,
    Get,
    GetAppend,
    Exchange,
    Zap,
    /// `{`: where the block ends, to go there when the address does not match
    Block(usize),
    Nothing,
    /// b, t, T: where to go (`None`: the end of the script)
    Branch(Option<usize>),
    BranchIf(Option<usize>),
    BranchIfNot(Option<usize>),
}

struct Cmd {
    a1: Option<Addr>,
    a2: Option<Addr2>,
    negate: bool,
    in_range: bool,
    range_end: usize,
    op: Op,
}

struct Script {
    c: Vec<char>,
    i: usize,
    extended: bool,
    last_re: Option<String>,
}

impl Script {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.i += 1;
        }
    }

    fn number(&mut self) -> usize {
        let n = self.c[self.i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let v = self.c[self.i..self.i + n].iter().collect::<String>().parse().unwrap_or(0);
        self.i += n;
        v
    }

    /// Text up to the delimiter. An escaped delimiter is the delimiter; every other escape stays as it
    /// is for whoever reads the text next. In a pattern, a delimiter inside [brackets] is ordinary.
    fn until(&mut self, delim: char, pattern: bool) -> Result<String, String> {
        let mut out = String::new();
        let mut bracket = false;
        loop {
            let Some(c) = self.peek() else { return Err(format!("unterminated `{delim}'")) };
            self.i += 1;
            if c == '\\' {
                match self.peek() {
                    Some(n) if n == delim && !bracket => out.push(n),
                    Some('\n') => out.push('\n'),
                    Some(n) => {
                        out.push('\\');
                        out.push(n);
                    }
                    None => return Err("trailing backslash".to_string()),
                }
                self.i += 1;
                continue;
            }
            if pattern && c == '[' && !bracket {
                bracket = true;
                out.push(c);
                // a ] straight after [ or [^ is a member, not the end
                if self.peek() == Some('^') {
                    out.push('^');
                    self.i += 1;
                }
                if self.peek() == Some(']') {
                    out.push(']');
                    self.i += 1;
                }
                continue;
            }
            if bracket && c == ']' {
                bracket = false;
            } else if c == delim && !bracket {
                return Ok(out);
            }
            out.push(c);
        }
    }

    fn regex(&mut self, pattern: &str, icase: bool) -> Result<Regex, String> {
        let text = if pattern.is_empty() { self.last_re.clone().ok_or("no previous regular expression")? } else { pattern.to_string() };
        self.last_re = Some(text.clone());
        Regex::new(&text, self.extended, icase)
    }

    fn addr(&mut self) -> Result<Option<Addr>, String> {
        Ok(Some(match self.peek() {
            Some(d) if d.is_ascii_digit() => {
                let n = self.number();
                if self.peek() == Some('~') {
                    self.i += 1;
                    Addr::Step(n, self.number())
                } else {
                    Addr::Line(n)
                }
            }
            Some('$') => {
                self.i += 1;
                Addr::Last
            }
            Some(c @ ('/' | '\\')) => {
                self.i += 1;
                let delim = if c == '\\' {
                    self.i += 1;
                    self.c.get(self.i - 1).copied().ok_or("unexpected end of script")?
                } else {
                    '/'
                };
                let pattern = self.until(delim, true)?;
                let icase = self.peek() == Some('I');
                if icase {
                    self.i += 1;
                }
                Addr::Re(self.regex(&pattern, icase)?)
            }
            _ => return Ok(None),
        }))
    }

    /// The text of a, i and c: the rest of the line, and more lines for as long as one ends in a backslash.
    fn text(&mut self) -> String {
        self.blanks();
        if self.peek() == Some('\\') {
            self.i += 1;
            if self.peek() == Some('\n') {
                self.i += 1;
            }
        }
        let mut t = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '\n' => break,
                '\\' => match self.peek() {
                    Some('t') => {
                        t.push('\t');
                        self.i += 1;
                    }
                    Some(n) => {
                        t.push(n);
                        self.i += 1;
                    }
                    None => {}
                },
                c => t.push(c),
            }
        }
        t
    }

    fn label(&mut self) -> String {
        self.blanks();
        let n = self.c[self.i..].iter().take_while(|c| !matches!(c, ';' | '\n' | '}')).count();
        let name: String = self.c[self.i..self.i + n].iter().collect();
        self.i += n;
        name.trim().to_string()
    }

    fn parse(mut self) -> Result<Vec<Cmd>, String> {
        let mut prog: Vec<Cmd> = Vec::new();
        let mut blocks: Vec<usize> = Vec::new();
        let mut labels: Vec<(String, usize)> = Vec::new();
        let mut jumps: Vec<(usize, String)> = Vec::new();
        loop {
            while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r' | ';')) {
                self.i += 1;
            }
            let Some(c) = self.peek() else { break };
            if c == '#' {
                while self.peek().is_some_and(|c| c != '\n') {
                    self.i += 1;
                }
                continue;
            }
            if c == '}' {
                self.i += 1;
                let start = blocks.pop().ok_or("unexpected `}'")?;
                prog[start].op = Op::Block(prog.len());
                continue;
            }
            if c == ':' {
                self.i += 1;
                let name = self.label();
                labels.push((name, prog.len()));
                continue;
            }
            let a1 = self.addr()?;
            let mut a2 = None;
            self.blanks();
            if a1.is_some() && self.peek() == Some(',') {
                self.i += 1;
                self.blanks();
                a2 = Some(if self.peek() == Some('+') {
                    self.i += 1;
                    Addr2::Plus(self.number())
                } else {
                    Addr2::At(self.addr()?.ok_or("unexpected `,'")?)
                });
            }
            self.blanks();
            let mut negate = false;
            while self.peek() == Some('!') {
                negate = !negate;
                self.i += 1;
                self.blanks();
            }
            let Some(letter) = self.peek() else { return Err("missing command".to_string()) };
            self.i += 1;
            let op = match letter {
                '{' => {
                    blocks.push(prog.len());
                    Op::Block(0)
                }
                's' => {
                    let delim = self.peek().ok_or("unterminated `s' command")?;
                    self.i += 1;
                    let pattern = self.until(delim, true).map_err(|_| "unterminated `s' command")?;
                    let rep: Vec<char> = self.until(delim, false).map_err(|_| "unterminated `s' command")?.chars().collect();
                    let (mut global, mut print, mut icase, mut nth) = (false, false, false, 0);
                    loop {
                        match self.peek() {
                            Some('g') => global = true,
                            Some('p') => print = true,
                            Some('i' | 'I') => icase = true,
                            Some('m' | 'M' | 'e') => {}
                            Some(d) if d.is_ascii_digit() => {
                                nth = self.number();
                                continue;
                            }
                            Some('w') => return Err("the w flag is not supported".to_string()),
                            _ => break,
                        }
                        self.i += 1;
                    }
                    Op::Subst { re: self.regex(&pattern, icase)?, rep, global, nth, print }
                }
                'y' => {
                    let delim = self.peek().ok_or("unterminated `y' command")?;
                    self.i += 1;
                    let from: Vec<char> = super::text::unescape(&self.until(delim, false)?).chars().collect();
                    let to: Vec<char> = super::text::unescape(&self.until(delim, false)?).chars().collect();
                    if from.len() != to.len() {
                        return Err("strings for `y' command are different lengths".to_string());
                    }
                    Op::Translate(from, to)
                }
                'a' => Op::Append(self.text()),
                'i' => Op::Insert(self.text()),
                'c' => Op::Change(self.text()),
                'd' => Op::Delete,
                'D' => Op::DeleteFirst,
                'p' => Op::Print,
                'l' => Op::List,
                'P' => Op::PrintFirst,
                'q' | 'Q' => {
                    self.blanks();
                    Op::Quit(letter == 'q', self.number() as i32)
                }
                '=' => Op::LineNumber,
                'n' => Op::Next,
                'N' => Op::NextAppend,
                'h' => Op::Hold,
                'H' => Op::HoldAppend,
                'g' => Op::Get,
                'G' => Op::GetAppend,
                'x' => Op::Exchange,
                'z' => Op::Zap,
                'b' | 't' | 'T' => {
                    jumps.push((prog.len(), self.label()));
                    match letter {
                        'b' => Op::Branch(None),
                        't' => Op::BranchIf(None),
                        _ => Op::BranchIfNot(None),
                    }
                }
                other => return Err(format!("unknown command: `{other}'")),
            };
            prog.push(Cmd { a1, a2, negate, in_range: false, range_end: 0, op });
        }
        if !blocks.is_empty() {
            return Err("unmatched `{'".to_string());
        }
        for (at, name) in jumps {
            let target = if name.is_empty() {
                None
            } else {
                Some(labels.iter().find(|(n, _)| *n == name).ok_or(format!("can't find label for jump to `{name}'"))?.1)
            };
            prog[at].op = match prog[at].op {
                Op::Branch(_) => Op::Branch(target),
                Op::BranchIf(_) => Op::BranchIf(target),
                _ => Op::BranchIfNot(target),
            };
        }
        // a closing brace needs somewhere to land when it is the last thing in the script
        prog.push(Cmd { a1: None, a2: None, negate: false, in_range: false, range_end: 0, op: Op::Nothing });
        Ok(prog)
    }
}

/// One line of sed's input.
struct Rec {
    text: String,
    eol: &'static [u8],
    end: &'static [u8],
    utf8: bool,
}

/// The input files as one run of lines, with a look ahead for `$`.
struct Feed<'a> {
    cmd: &'a str,
    files: Vec<String>,
    at: usize,
    src: Option<Source>,
    ahead: Option<Rec>,
    failed: bool,
}

impl Feed<'_> {
    fn pull(&mut self) -> Option<Rec> {
        loop {
            if self.src.is_none() {
                let name = self.files.get(self.at)?;
                self.at += 1;
                match Source::open(name, true) {
                    Ok(s) => self.src = Some(s),
                    Err(e) => {
                        fail(self.cmd, &format!("can't read {e}"));
                        self.failed = true;
                        continue;
                    }
                }
            }
            let src = self.src.as_mut()?;
            if let Some(l) = src.line() {
                return Some(Rec { text: decode(l.body).into_owned(), eol: l.eol, end: l.end, utf8: std::str::from_utf8(l.body).is_ok() });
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
        self.ahead.is_none()
    }

    fn idle(&self) -> bool {
        self.ahead.is_none() && self.src.as_ref().is_none_or(|s| s.idle())
    }
}

/// `s///`: the pattern space with the replacement made, or `None` when nothing matched.
fn substitute_in(space: &str, re: &Regex, rep: &[char], global: bool, nth: usize) -> Option<String> {
    let s: Vec<char> = space.chars().collect();
    let mut out = String::new();
    let (mut at, mut count, mut done) = (0usize, 0usize, false);
    let mut last_end = usize::MAX;
    while at <= s.len() {
        let Some(caps) = re.find(&s, at) else { break };
        let (a, b) = caps[0].unwrap_or((at, at));
        out.extend(&s[at..a]);
        // an empty match straight after a match is no match
        if !(a == b && a == last_end) {
            count += 1;
            if count >= nth.max(1) {
                substitute(rep, &s, &caps, &mut out);
                done = true;
            } else {
                out.extend(&s[a..b]);
            }
            last_end = b;
        }
        if a == b {
            if a < s.len() {
                out.push(s[a]);
            }
            at = a + 1;
        } else {
            at = b;
        }
        if done && !global {
            break;
        }
    }
    if !done {
        return None;
    }
    if at < s.len() {
        out.extend(&s[at..]);
    }
    Some(out)
}

/// What sed has printed and not yet handed on, and how the current line ends.
struct Printer {
    buf: Vec<u8>,
    /// a line was printed without its ending: it gets one if anything follows
    pending: Option<&'static [u8]>,
    eol: &'static [u8],
    end: &'static [u8],
    utf8: bool,
}

impl Printer {
    fn load(&mut self, rec: &Rec) {
        self.eol = rec.eol;
        self.end = rec.end;
        self.utf8 = rec.utf8;
    }

    /// `own`: the text is the line itself and ends the way the line did; otherwise it always gets an ending.
    fn put(&mut self, text: &str, own: bool) {
        if let Some(e) = self.pending.take() {
            self.buf.extend_from_slice(e);
        }
        if self.utf8 {
            self.buf.extend_from_slice(text.as_bytes());
        } else {
            self.buf.extend_from_slice(&io::encode(text, console_cp()));
        }
        if own && self.eol.is_empty() {
            self.pending = Some(self.end);
        } else {
            self.buf.extend_from_slice(self.end);
        }
    }
}

/// Run the script over the input. What is printed goes to `sink` a line cycle at a time (with `true` when
/// it is a good moment to show it). Returns the exit code.
fn run_sed(prog: &mut [Cmd], feed: &mut Feed, quiet: bool, sink: &mut dyn FnMut(&[u8], bool) -> bool) -> i32 {
    let mut p = Printer { buf: Vec::new(), pending: None, eol: b"\r\n", end: b"\r\n", utf8: true };
    let (mut space, mut hold) = (String::new(), String::new());
    let mut line = 0usize;
    let mut again = false;
    loop {
        if !again {
            let Some(rec) = feed.next() else { break };
            line += 1;
            p.load(&rec);
            space = rec.text;
        }
        again = false;
        let mut appended: Vec<String> = Vec::new();
        let (mut autoprint, mut replaced) = (!quiet, false);
        let mut quit: Option<i32> = None;
        let mut pc = 0;
        while pc < prog.len() {
            let cmd = &mut prog[pc];
            let matches = |a: &Addr, feed: &mut Feed| -> bool {
                match a {
                    Addr::Line(n) => *n == line,
                    Addr::Last => feed.is_last(),
                    Addr::Re(re) => re.is_match(&space),
                    Addr::Step(first, step) => {
                        if *step == 0 {
                            line == *first
                        } else {
                            line >= *first && (line - first) % step == 0
                        }
                    }
                }
            };
            let hit = match (&cmd.a1, &cmd.a2) {
                (None, _) => true,
                (Some(a), None) => matches(a, feed),
                (Some(a), Some(b)) => {
                    if cmd.in_range {
                        let ends = match b {
                            Addr2::Plus(_) => line >= cmd.range_end,
                            Addr2::At(Addr::Line(n)) => line >= *n,
                            Addr2::At(x) => matches(x, feed),
                        };
                        cmd.in_range = !ends;
                        true
                    } else if matches(a, feed) {
                        cmd.in_range = match b {
                            Addr2::Plus(k) => {
                                cmd.range_end = line + k;
                                *k > 0
                            }
                            Addr2::At(Addr::Line(n)) => *n > line,
                            Addr2::At(_) => true,
                        };
                        true
                    } else {
                        false
                    }
                }
            };
            if hit == cmd.negate {
                pc = match cmd.op {
                    Op::Block(end) => end,
                    _ => pc + 1,
                };
                continue;
            }
            let mut jump: Option<usize> = None;
            let mut end_cycle = false;
            match &cmd.op {
                Op::Subst { re, rep, global, nth, print } => {
                    if let Some(new) = substitute_in(&space, re, rep, *global, *nth) {
                        space = new;
                        replaced = true;
                        if *print {
                            p.put(&space, true);
                        }
                    }
                }
                Op::Translate(from, to) => {
                    space = space.chars().map(|c| from.iter().position(|&f| f == c).map_or(c, |k| to[k])).collect();
                }
                Op::Append(text) => appended.push(text.clone()),
                Op::Insert(text) => p.put(text, false),
                Op::Change(text) => {
                    // a range is replaced by one copy of the text, at its end
                    if !(cmd.a2.is_some() && cmd.in_range) {
                        p.put(text, false);
                    }
                    autoprint = false;
                    end_cycle = true;
                }
                Op::Delete => {
                    autoprint = false;
                    end_cycle = true;
                }
                Op::DeleteFirst => {
                    autoprint = false;
                    end_cycle = true;
                    if let Some(k) = space.find('\n') {
                        space.drain(..=k);
                        again = true;
                    }
                }
                Op::Print => p.put(&space, true),
                Op::List => {
                    // what is really there: escapes for what cannot be seen, a $ at the end, and long
                    // lines folded with a backslash
                    let mut line = String::new();
                    let mut width = 0;
                    for ch in space.chars() {
                        let piece = match ch {
                            '\\' => "\\\\".to_string(),
                            '\n' => "\\n".to_string(),
                            '\t' => "\\t".to_string(),
                            '\r' => "\\r".to_string(),
                            '\u{7}' => "\\a".to_string(),
                            '\u{8}' => "\\b".to_string(),
                            '\u{b}' => "\\v".to_string(),
                            '\u{c}' => "\\f".to_string(),
                            c if (c as u32) < 32 || c as u32 == 127 => format!("\\{:03o}", c as u32),
                            c => c.to_string(),
                        };
                        let n = piece.chars().count();
                        if width + n > 69 {
                            line.push('\\');
                            p.put(&line, false);
                            line.clear();
                            width = 0;
                        }
                        line.push_str(&piece);
                        width += n;
                    }
                    line.push('$');
                    p.put(&line, false);
                }
                Op::PrintFirst => match space.find('\n') {
                    Some(k) => p.put(&space[..k], false),
                    None => p.put(&space, true),
                },
                Op::Quit(print, code) => {
                    autoprint &= *print;
                    quit = Some(*code);
                    end_cycle = true;
                }
                Op::LineNumber => p.put(&line.to_string(), false),
                Op::Next | Op::NextAppend => {
                    let append = matches!(cmd.op, Op::NextAppend);
                    if feed.is_last() {
                        // nothing more to read: what there is gets printed and sed is done
                        quit = Some(0);
                        end_cycle = true;
                    } else if let Some(rec) = feed.next() {
                        if append {
                            space.push('\n');
                            space.push_str(&rec.text);
                        } else {
                            if autoprint {
                                p.put(&space, true);
                            }
                            space = rec.text.clone();
                        }
                        line += 1;
                        p.load(&rec);
                    }
                }
                Op::Hold => hold = space.clone(),
                Op::HoldAppend => {
                    hold.push('\n');
                    hold.push_str(&space);
                }
                Op::Get => space = hold.clone(),
                Op::GetAppend => {
                    space.push('\n');
                    space.push_str(&hold);
                }
                Op::Exchange => std::mem::swap(&mut space, &mut hold),
                Op::Zap => space.clear(),
                Op::Block(_) | Op::Nothing => {}
                Op::Branch(to) => jump = Some(to.unwrap_or(usize::MAX)),
                Op::BranchIf(to) => {
                    if replaced {
                        replaced = false;
                        jump = Some(to.unwrap_or(usize::MAX));
                    }
                }
                Op::BranchIfNot(to) => {
                    if !replaced {
                        jump = Some(to.unwrap_or(usize::MAX));
                    }
                    replaced = false;
                }
            }
            if end_cycle {
                break;
            }
            pc = jump.unwrap_or(pc + 1);
            if interrupted() {
                return 130;
            }
        }
        if autoprint {
            p.put(&space, true);
        }
        for text in appended {
            p.put(&text, false);
        }
        let going = sink(&p.buf, feed.idle());
        p.buf.clear();
        if let Some(code) = quit {
            return code;
        }
        if !going {
            break;
        }
    }
    0
}

pub fn sed(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["e", "f", "expression", "file", "i?", "l", "line-length"], Numbers::Flags);
    let mut scripts: Vec<String> = o.vals(&["e", "expression"]).iter().map(|s| s.to_string()).collect();
    for f in o.vals(&["f", "file"]) {
        match text_of(&to_windows(f)) {
            Ok(d) => scripts.push(decode(&d).replace("\r\n", "\n")),
            Err(e) => return fail(cmd, &format!("couldn't open file {e}")),
        }
    }
    let mut args = o.args.clone();
    if scripts.is_empty() {
        if args.is_empty() {
            io::errln("Usage: sed [OPTION]... {script-only-if-no-other-script} [input-file]...");
            return 1;
        }
        scripts.push(args.remove(0).text);
    }
    let script = Script { c: scripts.join("\n").chars().collect(), i: 0, extended: o.any(&["E", "r", "regexp-extended"]), last_re: None };
    let mut prog = match script.parse() {
        Ok(p) => p,
        Err(e) => return fail(cmd, &format!("-e expression: {e}")),
    };
    let quiet = o.any(&["n", "quiet", "silent"]);
    let in_place = o.val(&["i"]).map(str::to_string).or_else(|| o.has("in-place").then(|| o.val(&["in-place"]).unwrap_or("").to_string()));
    let files = operands(&args);
    let Some(suffix) = in_place else {
        let mut out = Out::new();
        let files = if files.is_empty() { vec!["-".to_string()] } else { files };
        // -s: each file is a text of its own, with its own line numbers and its own last line
        let runs: Vec<Vec<String>> = if o.any(&["s", "separate"]) { files.into_iter().map(|f| vec![f]).collect() } else { vec![files] };
        let mut r = 0;
        for files in runs {
            for c in prog.iter_mut() {
                c.in_range = false;
            }
            let mut feed = Feed { cmd, files, at: 0, src: None, ahead: None, failed: false };
            let code = run_sed(&mut prog, &mut feed, quiet, &mut |bytes, idle| {
                out.bytes(bytes);
                if idle {
                    out.flush();
                }
                !out.stop()
            });
            if code != 0 || feed.failed {
                r = if code == 0 { 2 } else { code };
            }
        }
        return r;
    };
    if files.is_empty() {
        return fail(cmd, "no input files");
    }
    let mut r = 0;
    for f in files {
        for c in prog.iter_mut() {
            c.in_range = false;
        }
        let mut feed = Feed { cmd, files: vec![f.clone()], at: 0, src: None, ahead: None, failed: false };
        let mut result: Vec<u8> = Vec::new();
        run_sed(&mut prog, &mut feed, quiet, &mut |bytes, _| {
            result.extend_from_slice(bytes);
            true
        });
        drop(feed.src.take());
        if feed.failed {
            r = 2;
            continue;
        }
        if !suffix.is_empty() {
            let backup = if suffix.contains('*') { suffix.replace('*', base_name(&f)) } else { format!("{f}{suffix}") };
            if unsafe { CopyFileW(w(&f).as_ptr(), w(&backup).as_ptr(), 0) } == 0 {
                r = fail(cmd, &format!("cannot back up {f}: {}", os_error(last_error())));
                continue;
            }
        }
        if let Err(e) = write_file(&f, &result) {
            r = fail(cmd, &format!("couldn't write {e}"));
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a script over text, the way `sed script` would.
    fn sed_text(script: &str, quiet: bool, extended: bool, input: &str) -> String {
        let dir = std::env::temp_dir().join(format!("cmdrs-sed-{}-{}", std::process::id(), script.len() * 31 + input.len()));
        std::fs::write(&dir, input).unwrap();
        let mut prog = Script { c: script.chars().collect(), i: 0, extended, last_re: None }.parse().unwrap();
        let mut feed = Feed { cmd: "sed", files: vec![dir.to_string_lossy().into_owned()], at: 0, src: None, ahead: None, failed: false };
        let mut got = Vec::new();
        run_sed(&mut prog, &mut feed, quiet, &mut |b, _| {
            got.extend_from_slice(b);
            true
        });
        drop(feed);
        let _ = std::fs::remove_file(&dir);
        String::from_utf8(got).unwrap()
    }

    #[test]
    fn substitution() {
        assert_eq!(substitute_in("abc", &Regex::new("x*", true, false).unwrap(), &['-'], true, 0).unwrap(), "-a-b-c-");
        assert_eq!(substitute_in("baaac", &Regex::new("a*", true, false).unwrap(), &['x'], true, 0).unwrap(), "xbxcx");
        assert_eq!(substitute_in("a a a", &Regex::new("a", true, false).unwrap(), &['b'], false, 2).unwrap(), "a b a");
        assert_eq!(substitute_in("a a a", &Regex::new("a", true, false).unwrap(), &['b'], true, 2).unwrap(), "a b b");
        assert!(substitute_in("abc", &Regex::new("z", true, false).unwrap(), &['b'], true, 0).is_none());
    }

    #[test]
    fn scripts() {
        let text = "one\ntwo\nthree\nfour\n";
        assert_eq!(sed_text("s/o/0/g", false, false, text), "0ne\ntw0\nthree\nf0ur\n");
        assert_eq!(sed_text("2,3p", true, false, text), "two\nthree\n");
        assert_eq!(sed_text("$p", true, false, text), "four\n");
        assert_eq!(sed_text("/two/,/four/d", false, false, text), "one\n");
        assert_eq!(sed_text("2q", false, false, text), "one\ntwo\n");
        assert_eq!(sed_text("1!d", false, false, text), "one\n");
        assert_eq!(sed_text("/t/{s/t/T/;p}", true, false, text), "Two\nThree\n");
        assert_eq!(sed_text("2a added", false, false, text), "one\ntwo\nadded\nthree\nfour\n");
        assert_eq!(sed_text("2i\\\nbefore", false, false, text), "one\nbefore\ntwo\nthree\nfour\n");
        assert_eq!(sed_text("2,3c gone", false, false, text), "one\ngone\nfour\n");
        assert_eq!(sed_text("y/aeiou/AEIOU/", false, false, "queue\n"), "qUEUE\n");
        assert_eq!(sed_text("=", true, false, "a\nb\n"), "1\n2\n");
        assert_eq!(sed_text("N;s/\\n/+/", false, false, text), "one+two\nthree+four\n");
        assert_eq!(sed_text(":a;N;$!ba;s/\\n/,/g", false, false, text), "one,two,three,four\n");
        assert_eq!(sed_text("1!G;h;$!d", false, false, "a\nb\nc\n"), "c\nb\na\n");
        assert_eq!(sed_text("s/(t)(w)/\\2\\1/", false, true, "two\n"), "wto\n");
        assert_eq!(sed_text("s/\\(t\\)\\(w\\)/\\2\\1/", false, false, "two\n"), "wto\n");
        assert_eq!(sed_text("s|/usr/bin|/opt|", false, false, "/usr/bin/x\n"), "/opt/x\n");
        assert_eq!(sed_text("s/a/b/", false, false, "a\r\na"), "b\r\nb");
        assert_eq!(sed_text("p", false, false, "a"), "a\r\na");
        assert_eq!(sed_text("0~2d", false, false, text), "one\nthree\n");
        assert_eq!(sed_text("2,+1d", false, false, text), "one\nfour\n");
        assert_eq!(sed_text("s/[/]/_/g", false, false, "a/b/c\n"), "a_b_c\n");
        assert_eq!(sed_text("/one/I!d", false, false, "ONE\ntwo\n"), "ONE\n");
        assert_eq!(sed_text("$!N;P;D", false, false, "a\nb\nc\n"), "a\nb\nc\n");
    }

    #[test]
    fn bad_scripts() {
        let parse = |s: &str| Script { c: s.chars().collect(), i: 0, extended: false, last_re: None }.parse().is_err();
        assert!(parse("s/a/b"));
        assert!(parse("{p"));
        assert!(parse("p}"));
        assert!(parse("b nowhere"));
        assert!(parse("k"));
        assert!(parse("y/ab/c/"));
    }
}
