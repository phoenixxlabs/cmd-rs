//! diff: the lines that differ between two files, or two folders.

use super::*;
use std::collections::HashMap;

/// A run of lines that differ: lines `a0..a1` of the first file became lines `b0..b1` of the second.
type Group = (usize, usize, usize, usize);

/// Beyond this many differing lines the search for the smallest set of changes is given up, and
/// everything between the first and the last difference is reported as changed.
const MAX_EDITS: usize = 3000;

/// Myers' algorithm over line numbers: which lines of each side have no partner in the other.
fn changed(a: &[u32], b: &[u32]) -> (Vec<bool>, Vec<bool>) {
    let mut del = vec![false; a.len()];
    let mut ins = vec![false; b.len()];
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let (a2, b2) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let (n, m) = (a2.len() as i32, b2.len() as i32);
    if n == 0 || m == 0 {
        del[pre..pre + a2.len()].fill(true);
        ins[pre..pre + b2.len()].fill(true);
        return (del, ins);
    }
    let max = ((n + m) as usize).min(MAX_EDITS) as i32;
    let offset = max + 1;
    let mut v = vec![0i32; 2 * max as usize + 3];
    // what `v` held before each step, for the diagonals that step can look at
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let mut reached = false;
    'search: for d in 0..=max {
        trace.push(v[(offset - d - 1) as usize..=(offset + d + 1) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let idx = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[idx - 1] < v[idx + 1]) { v[idx + 1] } else { v[idx - 1] + 1 };
            let mut y = x - k;
            while x < n && y < m && a2[x as usize] == b2[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                reached = true;
                break 'search;
            }
            k += 2;
        }
    }
    if !reached {
        del[pre..pre + a2.len()].fill(true);
        ins[pre..pre + b2.len()].fill(true);
        return (del, ins);
    }
    let (mut x, mut y) = (n, m);
    for (d, snap) in trace.iter().enumerate().rev() {
        let d = d as i32;
        let at = |k: i32| snap[(k + d + 1) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                ins[pre + prev_y as usize] = true;
            } else {
                del[pre + prev_x as usize] = true;
            }
        }
        x = prev_x;
        y = prev_y;
    }
    (del, ins)
}

fn groups(del: &[bool], ins: &[bool]) -> Vec<Group> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < del.len() || j < ins.len() {
        if i < del.len() && j < ins.len() && !del[i] && !ins[j] {
            i += 1;
            j += 1;
            continue;
        }
        let (a0, b0) = (i, j);
        while i < del.len() && del[i] {
            i += 1;
        }
        while j < ins.len() && ins[j] {
            j += 1;
        }
        if i == a0 && j == b0 {
            // one side ran out: nothing more to pair
            break;
        }
        out.push((a0, i, b0, j));
    }
    out
}

/// How the differences are written.
#[derive(Clone, Copy, PartialEq)]
enum Style {
    Normal,
    Unified,
    Context,
}

struct Diff<'a> {
    cmd: &'a str,
    style: Style,
    /// lines around each change, in the unified and the context formats
    context: usize,
    brief: bool,
    report_same: bool,
    icase: bool,
    all_space: bool,
    space_change: bool,
    trailing_space: bool,
    blank_lines: bool,
    strip_cr: bool,
    recursive: bool,
    /// -N: a file that is only on one side is compared with an empty one
    new_file: bool,
    /// -a: no file is too strange to be shown line by line
    text: bool,
    /// -p: each hunk says which function it is in
    function: bool,
    /// names for the two headings, in place of the files' own
    labels: Vec<String>,
    /// -x: the names to pass over in folders
    exclude: Vec<String>,
    /// the options as typed, for the heading of each pair of files in a folder comparison
    typed: String,
    colour: bool,
    out: Out,
}

type Line<'a> = (&'a [u8], &'a [u8]);

/// 1970-01-01, which is when a file that is not there was last changed
const EPOCH: u64 = 116_444_736_000_000_000;

/// UTF-16 with its mark in front, as Windows PowerShell writes files.
fn wide(d: &[u8]) -> bool {
    d.starts_with(&[0xFF, 0xFE]) && d.len().is_multiple_of(2)
}

impl Diff<'_> {
    /// What two lines must share to count as the same line.
    fn key(&self, (body, eol): Line) -> Vec<u8> {
        let mut k = body.to_vec();
        if self.all_space {
            k.retain(|b| !b.is_ascii_whitespace());
        } else if self.space_change {
            let mut squeezed = Vec::with_capacity(k.len());
            for &b in &k {
                if b.is_ascii_whitespace() {
                    if squeezed.last() != Some(&b' ') {
                        squeezed.push(b' ');
                    }
                } else {
                    squeezed.push(b);
                }
            }
            while squeezed.last() == Some(&b' ') {
                squeezed.pop();
            }
            k = squeezed;
        } else if self.trailing_space {
            while k.last().is_some_and(u8::is_ascii_whitespace) {
                k.pop();
            }
        } else if self.strip_cr {
            k.extend_from_slice(if eol.is_empty() { b"" } else { b"\n" });
        } else {
            k.extend_from_slice(eol);
        }
        if self.icase {
            k.make_ascii_lowercase();
        }
        k
    }

    /// A line of output in a colour, when there are colours.
    fn painted(&mut self, paint: &str, text: &str) {
        if self.colour {
            self.out.line(&format!("{paint}{text}\x1b[0m"));
        } else {
            self.out.line(text);
        }
    }

    fn line(&mut self, mark: &str, (body, eol): Line) {
        let paint = if !self.colour {
            ""
        } else if mark.starts_with(['-', '<']) {
            "\x1b[31m"
        } else if mark.starts_with(['+', '>']) {
            "\x1b[32m"
        } else {
            ""
        };
        self.out.text(paint);
        self.out.text(mark);
        self.out.bytes(body);
        if !paint.is_empty() {
            self.out.text("\x1b[0m");
        }
        if eol.is_empty() {
            self.out.text("\r\n\\ No newline at end of file\r\n");
        } else {
            self.out.bytes(eol);
        }
    }

    fn normal(&mut self, a: &[Line], b: &[Line], groups: &[Group]) {
        let range = |from: usize, to: usize| if to - from == 1 { to.to_string() } else { format!("{},{to}", from + 1) };
        for &(a0, a1, b0, b1) in groups {
            let head = if a0 == a1 {
                format!("{a0}a{}", range(b0, b1))
            } else if b0 == b1 {
                format!("{}d{b0}", range(a0, a1))
            } else {
                format!("{}c{}", range(a0, a1), range(b0, b1))
            };
            self.painted("\x1b[36m", &head);
            for l in &a[a0..a1] {
                self.line("< ", *l);
            }
            if a0 != a1 && b0 != b1 {
                self.out.line("---");
            }
            for l in &b[b0..b1] {
                self.line("> ", *l);
            }
        }
    }

    /// The two lines that name the files, each with the time it was last changed.
    fn heading(&mut self, marks: [&str; 2], names: (&str, &str)) {
        for (k, (mark, name)) in [(marks[0], names.0), (marks[1], names.1)].into_iter().enumerate() {
            let text = match self.labels.get(k) {
                Some(label) => format!("{mark} {label}"),
                None => {
                    let when = match stat(name) {
                        Some(e) => e.mtime,
                        None if name == "-" => now_ft(),
                        None => EPOCH,
                    };
                    format!("{mark} {name}\t{}", full_stamp(when))
                }
            };
            self.painted("\x1b[1m", &text);
        }
    }

    /// -p: the last line before a hunk that begins as the heading of a C function does, cut to forty bytes.
    fn function_before(&self, a: &[Line], first: usize) -> String {
        if !self.function {
            return String::new();
        }
        let begins = |l: &&Line| l.0.first().is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'$' | b'_'));
        match a[..first].iter().rev().find(begins) {
            Some(l) => format!(" {}", String::from_utf8_lossy(&l.0[..l.0.len().min(40)]).trim_end()),
            None => String::new(),
        }
    }

    fn hunks(&self, a: usize, b: usize, groups: &[Group]) -> Vec<(usize, usize, [usize; 4])> {
        hunks(self.context, a, b, groups)
    }

    fn unified(&mut self, names: (&str, &str), a: &[Line], b: &[Line], groups: &[Group]) {
        self.heading(["---", "+++"], names);
        let range = |from: usize, to: usize| match to - from {
            0 => format!("{from},0"),
            1 => (from + 1).to_string(),
            len => format!("{},{len}", from + 1),
        };
        for (i, j, [a_from, a_to, b_from, b_to]) in self.hunks(a.len(), b.len(), groups) {
            let function = self.function_before(a, a_from);
            self.painted("\x1b[36m", &format!("@@ -{} +{} @@{function}", range(a_from, a_to), range(b_from, b_to)));
            let mut at = a_from;
            for &(a0, a1, b0, b1) in &groups[i..=j] {
                for l in &a[at..a0] {
                    self.line(" ", *l);
                }
                for l in &a[a0..a1] {
                    self.line("-", *l);
                }
                for l in &b[b0..b1] {
                    self.line("+", *l);
                }
                at = a1;
            }
            for l in &a[at..a_to] {
                self.line(" ", *l);
            }
        }
    }

    /// The older format of `diff -c`: each hunk shows the old lines and then the new ones, a changed line
    /// marked `!` on both sides.
    fn context(&mut self, names: (&str, &str), a: &[Line], b: &[Line], groups: &[Group]) {
        self.heading(["***", "---"], names);
        // the line before a stretch of none, as GNU has it, and one number for a single line
        let range = |from: usize, to: usize| if to <= from + 1 { to.to_string() } else { format!("{},{to}", from + 1) };
        for (i, j, [a_from, a_to, b_from, b_to]) in self.hunks(a.len(), b.len(), groups) {
            let function = self.function_before(a, a_from);
            self.out.line(&format!("***************{function}"));
            let within = &groups[i..=j];
            self.painted("\x1b[36m", &format!("*** {} ****", range(a_from, a_to)));
            if within.iter().any(|g| g.0 < g.1) {
                let mut at = a_from;
                for &(a0, a1, b0, b1) in within {
                    for l in &a[at..a0] {
                        self.line("  ", *l);
                    }
                    for l in &a[a0..a1] {
                        self.line(if b0 < b1 { "! " } else { "- " }, *l);
                    }
                    at = a1;
                }
                for l in &a[at..a_to] {
                    self.line("  ", *l);
                }
            }
            self.painted("\x1b[36m", &format!("--- {} ----", range(b_from, b_to)));
            if within.iter().any(|g| g.2 < g.3) {
                let mut at = b_from;
                for &(a0, a1, b0, b1) in within {
                    for l in &b[at..b0] {
                        self.line("  ", *l);
                    }
                    for l in &b[b0..b1] {
                        self.line(if a0 < a1 { "! " } else { "+ " }, *l);
                    }
                    at = b1;
                }
                for l in &b[at..b_to] {
                    self.line("  ", *l);
                }
            }
        }
    }

    /// A file as it is on the disk. With -N one that is not there is an empty one.
    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        if self.new_file && name != "-" && stat(name).is_none() {
            return Ok(Vec::new());
        }
        slurp(name)
    }

    /// 0: the same, 1: different, 2: trouble.
    fn files(&mut self, a: &str, b: &str, in_folder: bool) -> i32 {
        // with -N one of the two may be missing, not both
        let neither = self.new_file && !in_folder && [a, b].iter().all(|n| *n != "-" && stat(n).is_none());
        let (mut da, mut db) = match (if neither { slurp(a) } else { self.read(a) }, if neither { slurp(b) } else { self.read(b) }) {
            (Ok(x), Ok(y)) => (x, y),
            (x, y) => {
                for e in [x.err(), y.err()].into_iter().flatten() {
                    self.out.fail(self.cmd, &e);
                }
                return 2;
            }
        };
        // The bytes decide whether two files are the same: one in UTF-16 and one in UTF-8, or one with a
        // byte-order mark and one without, are not, whatever they say.
        if da == db {
            if self.report_same {
                self.out.line(&format!("Files {a} and {b} are identical"));
            }
            return 0;
        }
        // Two files in UTF-16 are compared as the text they hold (GNU calls them binary), and so is one
        // against nothing. In any other pairing the bytes are what is shown, as GNU shows them.
        if (wide(&da) || wide(&db)) && [&da, &db].iter().all(|d| wide(d) || d.is_empty()) {
            da = as_text(da);
            db = as_text(db);
        }
        let binary = |d: &[u8]| d[..d.len().min(8192)].contains(&0);
        if !self.text && (binary(&da) || binary(&db)) {
            let what = if self.brief { "Files" } else { "Binary files" };
            self.out.line(&format!("{what} {a} and {b} differ"));
            return 1;
        }
        let la: Vec<Line> = Lines::new(&da).collect();
        let lb: Vec<Line> = Lines::new(&db).collect();
        let mut seen: HashMap<Vec<u8>, u32> = HashMap::new();
        let mut number = |l: &Line| {
            let next = seen.len() as u32;
            *seen.entry(self.key(*l)).or_insert(next)
        };
        let ia: Vec<u32> = la.iter().map(&mut number).collect();
        let ib: Vec<u32> = lb.iter().map(&mut number).collect();
        let (del, ins) = changed(&ia, &ib);
        let mut found = groups(&del, &ins);
        if self.blank_lines {
            // a line of blanks is a blank line only when blanks are being ignored as well, as GNU has it
            let spaces = self.all_space || self.space_change || self.trailing_space;
            let blank = |l: &Line| if spaces { l.0.iter().all(u8::is_ascii_whitespace) } else { l.0.is_empty() };
            found.retain(|&(a0, a1, b0, b1)| !(la[a0..a1].iter().all(blank) && lb[b0..b1].iter().all(blank)));
        }
        if found.is_empty() {
            if self.report_same {
                self.out.line(&format!("Files {a} and {b} are identical"));
            }
            return 0;
        }
        if self.brief {
            self.out.line(&format!("Files {a} and {b} differ"));
            return 1;
        }
        if in_folder {
            self.out.line(&format!("diff{} {a} {b}", self.typed));
        }
        match self.style {
            Style::Unified => self.unified((a, b), &la, &lb, &found),
            Style::Context => self.context((a, b), &la, &lb, &found),
            Style::Normal => self.normal(&la, &lb, &found),
        }
        1
    }

    /// What a folder holds, without the names -x rules out. One that is not there (the other side of a
    /// folder that -N looks into) holds nothing.
    fn names(&self, dir: &str) -> Result<Vec<Entry>, u32> {
        if self.new_file && stat(dir).is_none() {
            return Ok(Vec::new());
        }
        let mut all = list(dir)?;
        all.retain(|e| !self.exclude.iter().any(|glob| wild_str(glob, &e.name, true)));
        Ok(all)
    }

    fn folders(&mut self, a: &str, b: &str) -> i32 {
        let (la, lb) = match (self.names(a), self.names(b)) {
            (Ok(x), Ok(y)) => (x, y),
            (x, y) => {
                for (dir, e) in [(a, x.err()), (b, y.err())] {
                    if let Some(code) = e {
                        self.out.fail(self.cmd, &format!("{dir}: {}", os_error(code)));
                    }
                }
                return 2;
            }
        };
        let mut r = 0;
        let (mut i, mut j) = (0, 0);
        while (i < la.len() || j < lb.len()) && !self.out.stop() {
            let order = match (la.get(i), lb.get(j)) {
                (Some(x), Some(y)) => x.name.to_lowercase().cmp(&y.name.to_lowercase()),
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Greater,
            };
            if order != std::cmp::Ordering::Equal {
                // on one side only
                let (dir, entry) = if order == std::cmp::Ordering::Less { (a, &la[i]) } else { (b, &lb[j]) };
                let (pa, pb) = (join(a, &entry.name), join(b, &entry.name));
                r = r.max(match (self.new_file, entry.is_dir()) {
                    (false, _) => {
                        self.out.line(&format!("Only in {dir}: {}", entry.name));
                        1
                    }
                    (true, true) if self.recursive => self.folders(&pa, &pb),
                    (true, true) => {
                        self.out.line(&format!("Common subdirectories: {pa} and {pb}"));
                        0
                    }
                    (true, false) => self.files(&pa, &pb, true),
                });
                if order == std::cmp::Ordering::Less {
                    i += 1;
                } else {
                    j += 1;
                }
                continue;
            }
            let (pa, pb) = (join(a, &la[i].name), join(b, &lb[j].name));
            match (la[i].is_dir(), lb[j].is_dir()) {
                (true, true) if self.recursive => r = r.max(self.folders(&pa, &pb)),
                (true, true) => self.out.line(&format!("Common subdirectories: {pa} and {pb}")),
                (false, false) => r = r.max(self.files(&pa, &pb, true)),
                (x, _) => {
                    let kind = |dir: bool| if dir { "directory" } else { "regular file" };
                    self.out.line(&format!("File {pa} is a {} while file {pb} is a {}", kind(x), kind(!x)));
                    r = r.max(1);
                }
            }
            i += 1;
            j += 1;
        }
        r
    }
}

/// The changes in hunks: those close enough to share their lines of context go into one. Each is its
/// first and last change, and the lines it covers on either side. The context may be any number at all.
fn hunks(context: usize, a: usize, b: usize, groups: &[Group]) -> Vec<(usize, usize, [usize; 4])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < groups.len() {
        let mut j = i;
        while j + 1 < groups.len() && groups[j + 1].0 - groups[j].1 <= context.saturating_mul(2) {
            j += 1;
        }
        let lines = [
            groups[i].0.saturating_sub(context),
            groups[j].1.saturating_add(context).min(a),
            groups[i].2.saturating_sub(context),
            groups[j].3.saturating_add(context).min(b),
        ];
        out.push((i, j, lines));
        i = j + 1;
    }
    out
}

/// The options as they were typed, without the two names: GNU repeats them before each pair of files it
/// compares in a folder, the ones with special characters in quotes.
fn typed(tail: &str, valued: &[&str]) -> String {
    let mut out = String::new();
    let mut words = split(tail).into_iter().map(|w| w.text);
    let mut plain = false;
    while let Some(w) = words.next() {
        if plain || !w.starts_with('-') || w.len() == 1 {
            continue;
        }
        if w == "--" {
            plain = true;
            continue;
        }
        // an option that takes a value has it in the same word or in the next one
        let takes_next = match w.strip_prefix("--") {
            Some(long) => valued.contains(&long),
            None => w[1..].chars().position(|c| valued.contains(&c.to_string().as_str())).is_some_and(|p| p + 2 == w.chars().count()),
        };
        for word in std::iter::once(w).chain(if takes_next { words.next() } else { None }) {
            // what a shell would not take as it stands
            let special = word.is_empty()
                || word.starts_with(['#', '~'])
                || word.contains(|c: char| c.is_whitespace() || "!\"$&()*;<=>[^`|?\\'".contains(c));
            out.push_str(&if special { format!(" '{}'", word.replace('\'', "'\\''")) } else { format!(" {word}") });
        }
    }
    out
}

pub fn diff(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let valued = ["U", "unified?", "C", "context?", "label", "L", "x", "exclude", "color?", "colour?"];
    // -d is taken and changes nothing: the smallest set of changes is looked for in any case. `#` is for
    // the digits of -5, the old way to ask for lines of context
    let known = "q brief s report-identical-files i ignore-case w ignore-all-space b ignore-space-change Z ignore-trailing-space \
                 B ignore-blank-lines strip-trailing-cr r recursive u c N new-file a text p show-c-function d minimal normal #";
    let o = options!(cmd, tail, &valued, Numbers::Flags, known);
    let wrong = |what: &str| {
        io::errln(&format!("{cmd}: {what}\r\n{cmd}: Try '{cmd} --help' for more information."));
        2
    };
    let paths = operands(&o.args);
    let [a, b] = paths.as_slice() else {
        return wrong(&match paths.first() {
            Some(p) if paths.len() == 1 => format!("missing operand after '{p}'"),
            Some(_) => format!("extra operand '{}'", paths[2]),
            None => "missing operand".to_string(),
        });
    };
    // a number of lines: one too long to hold is as good as endless
    let lines = |names: &[&str]| -> Result<Option<usize>, String> {
        match o.val(names) {
            None => Ok(None),
            Some(v) if !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()) => Ok(Some(v.parse().unwrap_or(usize::MAX))),
            Some(v) => Err(format!("invalid context length '{v}'")),
        }
    };
    let (unified, context) = match (lines(&["U", "unified"]), lines(&["C", "context"])) {
        (Ok(u), Ok(c)) => (u, c),
        (Err(e), _) | (_, Err(e)) => return wrong(&e),
    };
    let function = o.any(&["p", "show-c-function"]);
    let styles = [o.any(&["u", "U", "unified"]), o.any(&["c", "C", "context"]), o.has("normal")];
    let style = match styles {
        [true, false, false] => Style::Unified,
        [false, true, false] => Style::Context,
        // -p alone is the context format, as GNU has it
        [false, false, false] if function => Style::Context,
        [false, false, _] => Style::Normal,
        _ => return wrong("conflicting output style options"),
    };
    // -5 is for the format that was chosen; a larger number given either way is the one that counts
    let digits = o.flags.iter().any(|f| f.0.len() == 1 && f.0.as_bytes()[0].is_ascii_digit()).then(|| o.digits().unwrap_or(usize::MAX));
    let context = match (unified.or(context), digits) {
        (Some(n), Some(d)) => n.max(d),
        (n, d) => n.or(d).unwrap_or(3),
    };
    let labels: Vec<String> = o.vals(&["label", "L"]).into_iter().map(str::to_string).collect();
    if labels.len() > 2 {
        return wrong("too many file label options");
    }
    let mut d = Diff {
        cmd,
        style,
        context,
        brief: o.any(&["q", "brief"]),
        report_same: o.any(&["s", "report-identical-files"]),
        icase: o.any(&["i", "ignore-case"]),
        all_space: o.any(&["w", "ignore-all-space"]),
        space_change: o.any(&["b", "ignore-space-change"]),
        trailing_space: o.any(&["Z", "ignore-trailing-space"]),
        blank_lines: o.any(&["B", "ignore-blank-lines"]),
        strip_cr: o.has("strip-trailing-cr"),
        recursive: o.any(&["r", "recursive"]),
        new_file: o.any(&["N", "new-file"]),
        text: o.any(&["a", "text"]),
        function,
        labels,
        exclude: o.vals(&["x", "exclude"]).into_iter().map(str::to_string).collect(),
        typed: typed(tail, &valued),
        colour: false,
        out: Out::new(),
    };
    // colour when asked for, and in a dressed window without asking (as a Linux desktop sets it up)
    d.colour = match o.val(&["color", "colour"]) {
        Some("always") => true,
        Some("never") => false,
        Some("auto") => d.out.colours(),
        Some(other) => return wrong(&format!("invalid color '{other}'")),
        None => (sh.fancy || o.any(&["color", "colour"])) && d.out.colours(),
    };
    if a == "-" && b == "-" {
        return 0;
    }
    match (a != "-" && is_dir(a), b != "-" && is_dir(b)) {
        (true, true) => d.folders(a, b),
        // a folder and a file: the file of that name in the folder
        (true, false) => d.files(&join(a, base_name(b)), b, false),
        (false, true) => d.files(a, &join(b, base_name(a)), false),
        (false, false) => d.files(a, b, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(a: &[u32], b: &[u32]) -> Vec<Group> {
        let (del, ins) = changed(a, b);
        groups(&del, &ins)
    }

    #[test]
    fn edits() {
        assert_eq!(found(&[1, 2, 3], &[1, 2, 3]), []);
        assert_eq!(found(&[1, 2, 3], &[1, 9, 3]), [(1, 2, 1, 2)]);
        assert_eq!(found(&[1, 2, 3], &[1, 3]), [(1, 2, 1, 1)]);
        assert_eq!(found(&[1, 3], &[1, 2, 3]), [(1, 1, 1, 2)]);
        assert_eq!(found(&[], &[1, 2]), [(0, 0, 0, 2)]);
        assert_eq!(found(&[1, 2], &[]), [(0, 2, 0, 0)]);
        assert_eq!(found(&[1, 2, 3, 4, 5, 6], &[1, 9, 3, 4, 8, 6]), [(1, 2, 1, 2), (4, 5, 4, 5)]);
        assert_eq!(found(&[1, 2, 3], &[4, 5, 6]), [(0, 3, 0, 3)]);
        // the classic: ABCABBA -> CBABAC takes five edits
        let (del, ins) = changed(&[1, 2, 3, 1, 2, 2, 1], &[3, 2, 1, 2, 1, 3]);
        assert_eq!(del.iter().filter(|&&d| d).count() + ins.iter().filter(|&&d| d).count(), 5);
    }

    #[test]
    fn hunks_and_context() {
        let groups = [(1, 2, 1, 2), (4, 5, 4, 5), (20, 21, 20, 20)];
        assert_eq!(hunks(0, 30, 29, &groups), [(0, 0, [1, 2, 1, 2]), (1, 1, [4, 5, 4, 5]), (2, 2, [20, 21, 20, 20])]);
        assert_eq!(hunks(1, 30, 29, &groups), [(0, 1, [0, 6, 0, 6]), (2, 2, [19, 22, 19, 21])]);
        // -U with the largest number there is: one hunk with the whole of both files, and no overflow
        assert_eq!(hunks(usize::MAX, 30, 29, &groups), [(0, 2, [0, 30, 0, 29])]);
        assert_eq!(hunks(usize::MAX / 2 + 1, 30, 29, &groups), [(0, 2, [0, 30, 0, 29])]);
    }

    #[test]
    fn options_as_typed() {
        let valued = ["U", "unified?", "x", "exclude", "label", "L"];
        assert_eq!(typed("-ru A B", &valued), " -ru");
        assert_eq!(typed("-r -x *.log A B", &valued), " -r -x '*.log'");
        assert_eq!(typed("-rx sub A B", &valued), " -rx sub");
        assert_eq!(typed("-rU5 A B", &valued), " -rU5");
        assert_eq!(typed("-r --exclude=sub --unified A B", &valued), " -r '--exclude=sub' --unified");
        assert_eq!(typed("-r A -q B", &valued), " -r -q");
        assert_eq!(typed("-r -- -A B", &valued), " -r");
        assert_eq!(typed("-r - B", &valued), " -r");
    }
}
