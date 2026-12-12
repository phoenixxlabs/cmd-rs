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

struct Diff<'a> {
    cmd: &'a str,
    /// lines of context, when the unified format was asked for
    unified: Option<usize>,
    brief: bool,
    report_same: bool,
    icase: bool,
    all_space: bool,
    space_change: bool,
    blank_lines: bool,
    strip_cr: bool,
    recursive: bool,
    /// the options as typed, for the heading of each pair of files in a folder comparison
    typed: String,
    colour: bool,
    out: Out,
}

type Line<'a> = (&'a [u8], &'a [u8]);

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
            self.out.line(&head);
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

    fn unified(&mut self, names: (&str, &str), a: &[Line], b: &[Line], groups: &[Group], context: usize) {
        for (mark, name) in [("---", names.0), ("+++", names.1)] {
            let when = stat(name).map_or(String::new(), |e| format!("\t{}", full_stamp(e.mtime)));
            self.out.line(&format!("{mark} {name}{when}"));
        }
        let range = |from: usize, to: usize| match to - from {
            0 => format!("{from},0"),
            1 => (from + 1).to_string(),
            len => format!("{},{len}", from + 1),
        };
        let mut i = 0;
        while i < groups.len() {
            // changes close enough to share their context go into one hunk
            let mut j = i;
            while j + 1 < groups.len() && groups[j + 1].0 - groups[j].1 <= 2 * context {
                j += 1;
            }
            let (a_from, a_to) = (groups[i].0.saturating_sub(context), (groups[j].1 + context).min(a.len()));
            let (b_from, b_to) = (groups[i].2.saturating_sub(context), (groups[j].3 + context).min(b.len()));
            let (on, off) = if self.colour { ("\x1b[36m", "\x1b[0m") } else { ("", "") };
            self.out.line(&format!("{on}@@ -{} +{} @@{off}", range(a_from, a_to), range(b_from, b_to)));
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
            i = j + 1;
        }
    }

    /// 0: the same, 1: different, 2: trouble.
    fn files(&mut self, a: &str, b: &str, in_folder: bool) -> i32 {
        let (da, db) = match (text_of(a), text_of(b)) {
            (Ok(x), Ok(y)) => (x, y),
            (x, y) => {
                for e in [x.err(), y.err()].into_iter().flatten() {
                    self.out.fail(self.cmd, &e);
                }
                return 2;
            }
        };
        if da == db {
            if self.report_same {
                self.out.line(&format!("Files {a} and {b} are identical"));
            }
            return 0;
        }
        let binary = |d: &[u8]| d[..d.len().min(8192)].contains(&0);
        if binary(&da) || binary(&db) {
            self.out.line(&format!("Binary files {a} and {b} differ"));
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
            let blank = |l: &Line| l.0.iter().all(u8::is_ascii_whitespace);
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
        match self.unified {
            Some(context) => self.unified((a, b), &la, &lb, &found, context),
            None => self.normal(&la, &lb, &found),
        }
        1
    }

    fn folders(&mut self, a: &str, b: &str) -> i32 {
        let (la, lb) = match (list(a), list(b)) {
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
            match order {
                std::cmp::Ordering::Less => {
                    self.out.line(&format!("Only in {a}: {}", la[i].name));
                    r = r.max(1);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    self.out.line(&format!("Only in {b}: {}", lb[j].name));
                    r = r.max(1);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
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
            }
        }
        r
    }
}

pub fn diff(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["U", "unified", "label", "L"], Numbers::Flags);
    let paths = operands(&o.args);
    let [a, b] = paths.as_slice() else {
        io::errln(&match paths.first() {
            Some(p) if paths.len() == 1 => format!("{cmd}: missing operand after '{p}'"),
            Some(_) => format!("{cmd}: extra operand '{}'", paths[2]),
            None => format!("{cmd}: missing operand"),
        });
        return 2;
    };
    let context = match o.num(&["U", "unified"]) {
        Ok(n) => n,
        Err(e) => return fail(cmd, &e) + 1,
    };
    let unified = context.or((o.any(&["u", "unified", "c"])).then_some(3));
    let typed: String =
        split(tail).iter().filter(|w| w.text.starts_with('-') && w.text.len() > 1).map(|w| format!(" {}", w.text)).collect();
    let mut d = Diff {
        cmd,
        unified,
        brief: o.any(&["q", "brief"]),
        report_same: o.any(&["s", "report-identical-files"]),
        icase: o.any(&["i", "ignore-case"]),
        all_space: o.any(&["w", "ignore-all-space"]),
        space_change: o.any(&["b", "ignore-space-change", "Z", "ignore-trailing-space"]),
        blank_lines: o.any(&["B", "ignore-blank-lines"]),
        strip_cr: o.has("strip-trailing-cr"),
        recursive: o.any(&["r", "recursive"]),
        typed,
        colour: false,
        out: Out::new(),
    };
    // colour when asked for, and in a dressed window without asking (as a Linux desktop sets it up)
    d.colour = match o.val(&["color", "colour"]) {
        Some("always") => true,
        Some("never") => false,
        Some(_) => d.out.colours(),
        None => (sh.fancy || o.any(&["color", "colour"])) && d.out.colours(),
    };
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
}
