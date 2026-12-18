//! grep, and sed beside it: the two that live on regular expressions.

mod sed;

pub use sed::sed;

use super::regex::{self, Enc, Lines, Regex, Syntax};
use super::*;
use std::collections::VecDeque;

const USAGE: &str = "Usage: grep [OPTION]... PATTERNS [FILE]...\r\nTry 'grep --help' for more information.";

/// Where a line is: its number, and how many bytes come before it.
#[derive(Clone, Copy)]
struct Spot {
    line: usize,
    byte: usize,
}

/// Which names are to be searched: `--include` and `--exclude` in the order they were given.
struct Names(Vec<(bool, String)>);

impl Names {
    /// The last one that fits decides. When none does, a list that begins with an include takes no others.
    fn takes(&self, name: &str, whole_path: bool) -> bool {
        // either slash, in the pattern and in the name
        let name = &name.replace('\\', "/");
        let fits = |glob: &str| {
            let glob = glob.replace('\\', "/");
            let same = |part: &str| wild_str(&glob, part, true);
            same(name) || (whole_path && name.match_indices(['\\', '/']).any(|(k, _)| same(&name[k + 1..])))
        };
        match self.0.iter().rev().find(|(_, glob)| fits(glob)) {
            Some((take, _)) => *take,
            None => self.0.first().is_none_or(|(take, _)| !take),
        }
    }
}

struct Grep<'a> {
    cmd: &'a str,
    patterns: Vec<Regex>,
    /// with -w, the same patterns without the look at the characters around
    loose: Vec<Regex>,
    /// one plain ASCII pattern: lines can be tested as bytes
    needle: Option<Vec<u8>>,
    invert: bool,
    number: bool,
    offset: bool,
    count: bool,
    list: bool,
    list_without: bool,
    only: bool,
    quiet: bool,
    /// what to do with a file that has a NUL in it: say no more than that it matches, or not even look
    binary: Binary,
    with_name: bool,
    /// end a file name with a NUL
    null_name: bool,
    /// lines end in a NUL
    null_data: bool,
    /// a CR before the LF belongs to the line
    keep_cr: bool,
    label: String,
    colour: bool,
    no_messages: bool,
    flush: bool,
    before: usize,
    after: usize,
    /// what goes between groups of lines that are apart, when lines around the matches were asked for
    between: Option<String>,
    max: Option<usize>,
    files: Names,
    folders: Names,
    /// follow links below the folders that were named, and the folders we are in, to see a link back
    follow: bool,
    above: Vec<std::path::PathBuf>,
    skip_devices: bool,
    matched: bool,
    errors: bool,
    printed: bool,
    done: bool,
    out: Out,
}

#[derive(PartialEq)]
enum Binary {
    Say,
    Text,
    Skip,
}

/// A line that ends in `by`, for when that is not the newline; or with `by` the newline, a line with its CR.
fn record(src: &mut Source, by: u8) -> Option<Line<'_>> {
    src.compact();
    let mut scanned = src.pos;
    let end = loop {
        if let Some(i) = src.buf[scanned..].iter().position(|&b| b == by) {
            break scanned + i;
        }
        scanned = src.buf.len();
        if !src.fill() && scanned == src.buf.len() {
            if src.pos == src.buf.len() {
                return None;
            }
            break scanned;
        }
    };
    let body = src.pos..end;
    let stop: &'static [u8] = if by == 0 { b"\0" } else { b"\n" };
    let eol = if end < src.buf.len() { stop } else { b"" };
    src.pos = end + eol.len();
    Some(Line { body: &src.buf[body], eol, end: stop })
}

impl Grep<'_> {
    /// The leftmost match at or after `from`, and of those the longest.
    fn first(&self, s: &str, from: usize) -> Option<(usize, usize)> {
        let found = (0..self.patterns.len()).filter_map(|k| self.span(k, s, from));
        found.min_by(|x, y| x.0.cmp(&y.0).then(y.1.cmp(&x.1)))
    }

    /// Where pattern `k` matches at or after `from`. With -w an empty match counts only where the pattern
    /// could not have matched more, word or not: that is how GNU's grep takes it.
    fn span(&self, k: usize, s: &str, mut from: usize) -> Option<(usize, usize)> {
        loop {
            let (a, b) = self.patterns[k].span(s, from)?;
            let Some(loose) = self.loose.get(k) else { return Some((a, b)) };
            if b > a || loose.span(s, a).is_none_or(|l| l.0 > a || l.1 == a) {
                return Some((a, b));
            }
            from = a + s[a..].chars().next()?.len_utf8();
        }
    }

    /// Is this line one to print?
    fn test(&self, body: &[u8]) -> bool {
        let hit = match &self.needle {
            Some(needle) => needle.is_empty() || body.windows(needle.len()).any(|w| w == &needle[..]),
            None => {
                let (text, _) = regex::text(body);
                (0..self.patterns.len())
                    .any(|k| self.patterns[k].is_match(&text) && (self.loose.is_empty() || self.span(k, &text, 0).is_some()))
            }
        };
        hit != self.invert
    }

    fn trouble(&mut self, what: &str) {
        self.errors = true;
        if !self.no_messages {
            self.out.fail(self.cmd, what);
        }
    }

    fn name(&mut self, label: &str) {
        if self.colour {
            self.out.text(&format!("\x1b[35m\x1b[K{label}\x1b[m\x1b[K"));
        } else {
            self.out.text(label);
        }
    }

    fn prefix(&mut self, label: &str, at: Spot, sep: char) {
        let colour = self.colour;
        let end = if colour { format!("\x1b[36m\x1b[K{sep}\x1b[m\x1b[K") } else { sep.to_string() };
        if self.with_name {
            self.name(label);
            self.out.text(if self.null_name { "\0" } else { &end });
        }
        for (wanted, n) in [(self.number, at.line), (self.offset, at.byte)] {
            if wanted {
                self.out.text(&if colour { format!("\x1b[32m\x1b[K{n}\x1b[m\x1b[K{end}") } else { format!("{n}{end}") });
            }
        }
    }

    fn paint(&mut self, bytes: &[u8]) {
        if self.colour {
            self.out.text("\x1b[01;31m\x1b[K");
        }
        self.out.bytes(bytes);
        if self.colour {
            self.out.text("\x1b[m\x1b[K");
        }
    }

    fn emit(&mut self, label: &str, at: Spot, sep: char, body: &[u8], end: &[u8]) {
        let marked = sep == ':' && !self.invert && (self.only || self.colour);
        if !marked {
            if !self.only {
                self.prefix(label, at, sep);
                self.out.bytes(body);
                self.out.bytes(end);
            }
            return;
        }
        let (text, enc) = regex::text(body);
        let bytes = |a: usize, b: usize| regex::bytes(&text[a..b], enc);
        let place = |k: usize| if enc == Enc::Utf8 { k } else { bytes(0, k).len() };
        if !self.only {
            self.prefix(label, at, sep);
        }
        let (mut from, mut shown) = (0, 0);
        while let Some((a, b)) = self.first(&text, from) {
            if b == a {
                // nothing to show; look on after the next character
                let Some(c) = text[a..].chars().next() else { break };
                from = a + c.len_utf8();
                continue;
            }
            if self.only {
                self.prefix(label, Spot { line: at.line, byte: at.byte + place(a) }, sep);
            } else {
                self.out.bytes(&bytes(shown, a));
            }
            self.paint(&bytes(a, b));
            if self.only {
                self.out.bytes(end);
            }
            (from, shown) = (b, b);
        }
        if !self.only {
            self.out.bytes(&bytes(shown, text.len()));
            self.out.bytes(end);
        }
    }

    fn file(&mut self, name: &str) {
        let mut src = match Source::open(name, true) {
            Ok(s) => s,
            Err(e) => return self.trouble(&e),
        };
        if src.live && self.skip_devices {
            return;
        }
        let label = if name == "-" { self.label.clone() } else { name.to_string() };
        let talks = !(self.quiet || self.list || self.list_without || self.count) && self.max.is_none_or(|m| m > 1);
        if talks && src.is_output() {
            return self.trouble(&format!("input file '{label}' is also the output"));
        }
        let binary = src.binary && !self.null_data && self.binary != Binary::Text;
        if binary && self.binary == Binary::Skip {
            return;
        }
        let (mut hits, mut after_left, mut last_printed) = (0usize, 0usize, 0usize);
        let mut at = Spot { line: 0, byte: src.pos };
        let mut held: VecDeque<(Spot, Vec<u8>)> = VecDeque::new();
        let mut enough = false;
        loop {
            let l = if self.null_data {
                record(&mut src, 0)
            } else if self.keep_cr {
                record(&mut src, b'\n')
            } else {
                src.line()
            };
            let Some(l) = l else { break };
            at.line += 1;
            let here = at;
            at.byte += l.body.len() + l.eol.len();
            let selected = self.test(l.body);
            if let Some(why) = regex::gave_up() {
                self.done = true;
                return self.trouble(&format!("{label}: line {}: {why}", here.line));
            }
            if interrupted() {
                break;
            }
            if selected {
                if enough {
                    break;
                }
                hits += 1;
                self.matched = true;
                if self.quiet {
                    self.done = true;
                    return;
                }
                if self.list || self.list_without {
                    break;
                }
                if !self.count {
                    if binary {
                        self.out.line(&format!("Binary file {label} matches"));
                        break;
                    }
                    let first = held.front().map_or(here.line, |h| h.0.line);
                    if let Some(sep) = self.between.as_ref().filter(|_| self.printed && !(last_printed != 0 && first == last_printed + 1)) {
                        self.out.text(&if self.colour { format!("\x1b[36m\x1b[K{sep}\x1b[m\x1b[K\r\n") } else { format!("{sep}\r\n") });
                    }
                    for (spot, text) in std::mem::take(&mut held) {
                        self.emit(&label, spot, '-', &text, l.end);
                    }
                    self.emit(&label, here, ':', l.body, l.end);
                    self.printed = true;
                    last_printed = here.line;
                    after_left = self.after;
                }
                // after the last one, only what comes with it
                enough = self.max.is_some_and(|m| hits >= m);
            } else if after_left > 0 {
                self.emit(&label, here, '-', l.body, l.end);
                after_left -= 1;
                last_printed = here.line;
            } else if self.before > 0 && !self.count {
                held.push_back((here, l.body.to_vec()));
                if held.len() > self.before {
                    held.pop_front();
                }
            }
            if enough && after_left == 0 {
                break;
            }
            if self.flush || src.idle() {
                self.out.flush();
            }
            if self.out.stop() {
                break;
            }
        }
        if self.out.stop() {
            self.done = true;
            return;
        }
        if let Some(e) = src.error() {
            self.trouble(&e);
        }
        if self.count {
            let (number, offset) = (std::mem::take(&mut self.number), std::mem::take(&mut self.offset));
            self.prefix(&label, at, ':');
            (self.number, self.offset) = (number, offset);
            self.out.line(&hits.to_string());
        }
        if (self.list && hits > 0) || (self.list_without && hits == 0) {
            self.name(&label);
            self.out.text(if self.null_name { "\0" } else { "\r\n" });
        }
        if self.flush {
            self.out.flush();
        }
    }

    fn tree(&mut self, dir: &str) {
        if self.follow {
            let Ok(real) = std::fs::canonicalize(if dir.is_empty() { "." } else { dir }) else { return };
            if self.above.contains(&real) {
                self.out.fail(self.cmd, &format!("{dir}: warning: recursive directory loop"));
                return;
            }
            self.above.push(real);
        }
        match list(dir) {
            Ok(entries) => {
                for e in entries {
                    if self.done || interrupted() {
                        break;
                    }
                    let path = join(dir, &e.name);
                    let names = if e.is_dir() { &self.folders } else { &self.files };
                    if !names.takes(&e.name, false) || (!self.follow && is_link(&path, e.attr)) {
                        continue;
                    }
                    if e.is_dir() {
                        self.tree(&path);
                    } else {
                        self.file(&path);
                    }
                }
            }
            Err(code) => self.trouble(&format!("{dir}: {}", os_error(code))),
        }
        if self.follow {
            self.above.pop();
        }
    }
}

/// A count given to an option. One too large to hold is as good as endless.
fn count(s: &str) -> Option<usize> {
    let digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| s.parse().unwrap_or(usize::MAX))
}

pub fn grep(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let valued = [
        "e",
        "f",
        "A",
        "B",
        "C",
        "m",
        "d",
        "D",
        "regexp",
        "file",
        "after-context",
        "before-context",
        "context",
        "max-count",
        "include",
        "exclude",
        "exclude-from",
        "exclude-dir",
        "directories",
        "devices",
        "binary-files",
        "label",
        "group-separator",
        "color?",
        "colour?",
    ];
    let known = "# E F G P i y v n b c l L o q s w x a I h H r R z Z U extended-regexp fixed-strings basic-regexp perl-regexp \
                 ignore-case invert-match line-number byte-offset count files-with-matches files-without-match only-matching quiet \
                 silent no-messages word-regexp line-regexp text no-filename with-filename recursive dereference-recursive \
                 null-data null binary line-buffered no-group-separator";
    let o = options!(cmd, tail, &valued, Numbers::Flags, known);
    let wrong = |what: &str| fail(cmd, what) + 1;
    let last = |names: &[&str]| o.flags.iter().rev().find(|f| names.contains(&f.0.as_str())).map(|f| f.0.as_str());

    let mut kinds = vec![match cmd {
        "egrep" => Some('E'),
        "fgrep" => Some('F'),
        _ => None,
    }];
    let names = [('E', "extended-regexp"), ('F', "fixed-strings"), ('G', "basic-regexp"), ('P', "perl-regexp")];
    kinds.extend(names.iter().map(|(short, long)| o.any(&[&short.to_string(), long]).then_some(*short)));
    let mut kinds: Vec<char> = kinds.into_iter().flatten().collect();
    kinds.dedup();
    if kinds.len() > 1 {
        return wrong("conflicting matchers specified");
    }
    let (fixed, syntax) = match kinds.first() {
        Some('F') => (true, Syntax::Basic),
        Some('E') => (false, Syntax::Extended),
        Some('P') => (false, Syntax::Perl),
        _ => (false, Syntax::Basic),
    };
    let icase = o.any(&["i", "y", "ignore-case"]);
    let (word, whole) = (o.any(&["w", "word-regexp"]), o.any(&["x", "line-regexp"]));

    let mut args = o.args.clone();
    let mut texts: Vec<String> = Vec::new();
    let pattern_options = ["e", "f", "regexp", "file"];
    for (name, value) in o.flags.iter().filter(|f| pattern_options.contains(&f.0.as_str())) {
        let value = value.as_deref().unwrap_or("");
        if matches!(name.as_str(), "e" | "regexp") {
            // each line of a pattern is a pattern of its own
            texts.extend(value.split('\n').map(|s| s.trim_end_matches('\r').to_string()));
            continue;
        }
        match text_of(&if value == "-" { value.to_string() } else { to_windows(value) }) {
            Ok(d) => texts.extend(decode(&d).lines().map(str::to_string)),
            Err(e) => return wrong(&e),
        }
    }
    if !o.any(&pattern_options) {
        if args.is_empty() {
            io::errln(USAGE);
            return 2;
        }
        texts.extend(args.remove(0).text.split('\n').map(|s| s.trim_end_matches('\r').to_string()));
    }
    let (mut patterns, mut loose) = (Vec::new(), Vec::new());
    for t in &texts {
        let read = || if fixed { Ok(Regex::fixed(t, icase)) } else { Regex::with(t, syntax, icase, Lines::One) };
        let re = match read() {
            Ok(re) => re,
            Err(e) => return wrong(&e),
        };
        // (-P looks for any match that stands apart, as PCRE does)
        if word && !whole && syntax != Syntax::Perl {
            loose.extend(read());
        }
        patterns.push(if whole {
            re.anchored()
        } else if word {
            re.words()
        } else {
            re
        });
    }
    let plain = |t: &str| t.is_ascii() && (fixed || !t.contains(['\\', '[', ']', '.', '*', '^', '$', '+', '?', '(', ')', '{', '}', '|']));
    let needle = match texts.as_slice() {
        [one] if plain(one) && !icase && !word && !whole => Some(one.as_bytes().to_vec()),
        _ => None,
    };

    let length = |names: &[&str]| match o.val(names) {
        None => Ok(None),
        Some(v) => count(v).map(Some).ok_or_else(|| format!("{v}: invalid context length argument")),
    };
    // -3: digits as options of their own, and more of them than a number holds are as good as endless
    let digits = o.flags.iter().any(|f| f.0.len() == 1 && f.0.as_bytes()[0].is_ascii_digit()).then(|| o.digits().unwrap_or(usize::MAX));
    let (before, after, around) = match (length(&["B", "before-context"]), length(&["A", "after-context"]), length(&["C", "context"])) {
        (Ok(b), Ok(a), Ok(c)) => (b, a, c.or(digits).unwrap_or(0)),
        (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return wrong(&e),
    };
    // -A 0 too sets the groups apart
    let asked = before.is_some() || after.is_some() || o.any(&["C", "context"]) || digits.is_some();
    let between = (asked && !o.has("no-group-separator")).then(|| o.val(&["group-separator"]).unwrap_or("--").to_string());
    let max = match o.val(&["m", "max-count"]) {
        None => None,
        // a negative number is no limit
        Some(v) if v.strip_prefix('-').and_then(count).is_some() => None,
        Some(v) => match count(v) {
            Some(n) => Some(n),
            None => return wrong("invalid max count"),
        },
    };
    if max == Some(0) {
        return 1;
    }

    let out = Out::new();
    let colour = match o.val(&["color", "colour"]) {
        Some("always" | "yes" | "force") => true,
        Some("never" | "no" | "none") => false,
        None | Some("" | "auto" | "tty" | "if-tty") => out.colours(),
        Some(v) => return wrong(&format!("invalid argument '{v}' for '--color'")),
    };
    let binary = match last(&["a", "text", "I", "binary-files"]) {
        Some("a" | "text") => Binary::Text,
        Some("I") => Binary::Skip,
        Some(_) => match o.val(&["binary-files"]) {
            Some("binary") => Binary::Say,
            Some("text") => Binary::Text,
            Some("without-match") => Binary::Skip,
            _ => return wrong("unknown binary-files type"),
        },
        None => Binary::Say,
    };
    let folders = match last(&["r", "R", "recursive", "dereference-recursive", "d", "directories"]) {
        Some(name @ ("d" | "directories")) => match o.val(&[name]) {
            Some(v @ ("read" | "skip" | "recurse")) => v,
            v => return wrong(&format!("invalid argument '{}' for '--directories'", v.unwrap_or(""))),
        },
        Some(_) => "recurse",
        None => "read",
    };
    let recursive = folders == "recurse";
    let skip_devices = match o.val(&["D", "devices"]) {
        None | Some("read") => false,
        Some("skip") => true,
        Some(_) => return wrong("unknown devices method"),
    };
    let mut names = Vec::new();
    for (name, value) in &o.flags {
        let value = value.clone().unwrap_or_default();
        match name.as_str() {
            "include" => names.push((true, value)),
            "exclude" => names.push((false, value)),
            "exclude-from" => match text_of(&to_windows(&value)) {
                Ok(d) => names.extend(decode(&d).lines().filter(|l| !l.is_empty()).map(|l| (false, l.to_string()))),
                Err(e) => return wrong(&e),
            },
            _ => {}
        }
    }
    let listing = last(&["l", "files-with-matches", "L", "files-without-match"]);
    let list_without = matches!(listing, Some("L" | "files-without-match"));

    let mut operands = operands(&args);
    if operands.is_empty() {
        operands.push(if recursive { String::new() } else { "-".to_string() });
    }
    let with_name = match last(&["h", "no-filename", "H", "with-filename"]) {
        Some("h" | "no-filename") => false,
        Some(_) => true,
        None => operands.len() > 1 || (recursive && (operands[0].is_empty() || is_dir(&operands[0]))),
    };
    let mut g = Grep {
        cmd,
        patterns,
        loose,
        needle,
        invert: o.any(&["v", "invert-match"]),
        number: o.any(&["n", "line-number"]),
        offset: o.any(&["b", "byte-offset"]),
        count: listing.is_none() && o.any(&["c", "count"]),
        list: listing.is_some() && !list_without,
        list_without,
        only: o.any(&["o", "only-matching"]),
        quiet: o.any(&["q", "quiet", "silent"]),
        binary,
        with_name,
        null_name: o.any(&["Z", "null"]),
        null_data: o.any(&["z", "null-data"]),
        keep_cr: o.any(&["U", "binary"]),
        label: o.val(&["label"]).unwrap_or("(standard input)").to_string(),
        colour,
        no_messages: o.any(&["s", "no-messages"]),
        flush: o.any(&["line-buffered"]),
        before: before.unwrap_or(around),
        after: after.unwrap_or(around),
        between,
        max,
        files: Names(names),
        folders: Names(o.vals(&["exclude-dir"]).iter().map(|d| (false, d.trim_end_matches(['/', '\\']).to_string())).collect()),
        follow: o.any(&["R", "dereference-recursive"]),
        above: Vec::new(),
        skip_devices,
        matched: false,
        errors: false,
        printed: false,
        done: false,
        out,
    };
    for f in &operands {
        if g.done || interrupted() {
            break;
        }
        if f.is_empty() {
            g.tree("");
        } else if f != "-" && is_dir(f) {
            match folders {
                "skip" => {}
                "recurse" if g.folders.takes(f, true) => g.tree(f),
                "recurse" => {}
                _ => g.trouble(&format!("{f}: Is a directory")),
            }
        } else if f == "-" || g.files.takes(f, true) {
            g.file(f);
        }
    }
    if g.errors && !(g.quiet && g.matched) {
        2
    } else {
        i32::from(!g.matched)
    }
}
