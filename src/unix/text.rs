//! The text filters: cat, head, tail, wc, sort, uniq, cut, tr, tee, nl, tac, rev, seq, yes, printf, xargs,
//! base64, xxd and the checksums.

use super::*;
use std::cmp::Ordering;

pub fn cat(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -u: nothing is held back for long in any case
    let o = options!(
        cmd,
        tail,
        &[],
        Numbers::Flags,
        "A show-all e E show-ends t T show-tabs v show-nonprinting n number b number-nonblank s squeeze-blank u"
    );
    let all = o.any(&["A", "show-all"]);
    let (number, nonblank, squeeze) = (o.any(&["n", "number"]), o.any(&["b", "number-nonblank"]), o.any(&["s", "squeeze-blank"]));
    let (ends, tabs) = (all || o.any(&["E", "show-ends", "e"]), all || o.any(&["T", "show-tabs", "t"]));
    let marks = all || o.any(&["v", "show-nonprinting", "e", "t"]);
    let plain = !(number || nonblank || squeeze || ends || tabs || marks);
    let mut out = Out::new();
    let (mut r, mut n, mut blank) = (0, 0u64, false);
    // a file may stop in the middle of a line, and the next one then goes on with it
    let mut fresh = true;
    let mut shown: Vec<u8> = Vec::new();
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, out.console, r);
        if plain {
            while let Some(c) = src.chunk() {
                out.bytes(c);
                if src.idle() {
                    out.flush();
                }
                if out.stop() {
                    return r;
                }
            }
            ended(&mut out, cmd, &src, &mut r);
            continue;
        }
        while let Some(l) = src.line() {
            let empty = fresh && l.body.is_empty();
            if squeeze && empty && blank {
                continue;
            }
            blank = empty;
            if fresh && ((number && !nonblank) || (nonblank && !empty)) {
                n += 1;
                out.text(&format!("{n:6}\t"));
            }
            if tabs || marks {
                shown.clear();
                visible(l.body, tabs, marks, &mut shown);
                out.bytes(&shown);
            } else {
                out.bytes(l.body);
            }
            // a carriage return before the line feed is something that does not show
            let returns = (ends || marks) && l.eol == b"\r\n";
            if returns {
                out.bytes(b"^M");
            }
            if ends && !l.eol.is_empty() {
                out.bytes(b"$");
            }
            out.bytes(if returns { b"\n" } else { l.eol });
            fresh = !l.eol.is_empty();
            if src.idle() {
                out.flush();
            }
            if out.stop() {
                return r;
            }
        }
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

/// What `cat -v` and `-T` make of characters that do not show: ^A, M-a, ^I.
fn visible(text: &[u8], tabs: bool, marks: bool, out: &mut Vec<u8>) {
    for &b in text {
        if b == b'\t' {
            out.extend_from_slice(if tabs { b"^I" } else { b"\t" });
            continue;
        }
        if !marks {
            out.push(b);
            continue;
        }
        if b >= 0x80 {
            out.extend_from_slice(b"M-");
        }
        match b & 0x7F {
            c @ 0..=0x1F => out.extend_from_slice(&[b'^', c + 64]),
            0x7F => out.extend_from_slice(b"^?"),
            c => out.push(c),
        }
    }
}

/// Where each line of `data` ends: just past its line feed, or at the end of the data.
fn line_ends(data: &[u8], ends: u8) -> Vec<usize> {
    let mut v: Vec<usize> = data.iter().enumerate().filter(|(_, &b)| b == ends).map(|(i, _)| i + 1).collect();
    if data.last().is_some_and(|&b| b != ends) {
        v.push(data.len());
    }
    v
}

/// `head -5c`, `tail -5f`, `tail +3`: how the first word was written before there was -n. It is turned into
/// the options of today.
fn old_count(args: &mut Vec<Arg>, tail: bool) {
    let Some(first) = args.first().map(|a| a.text.clone()) else { return };
    let plus = tail && first.starts_with('+') && args.len() <= 2;
    if !plus && !first.starts_with('-') {
        return;
    }
    let body = &first[1..];
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let mut letters = &body[digits..];
    if digits == 0 || (!plus && letters.is_empty()) {
        return;
    }
    let mut number = body[..digits].to_string();
    let mut by_bytes = false;
    // b, k and m are sizes, and so bytes
    if let Some(unit) = letters.chars().next().filter(|c| matches!(c, 'b' | 'k' | 'm') && (!tail || *c == 'b')) {
        number.push(if unit == 'b' { 'b' } else { unit.to_ascii_uppercase() });
        (by_bytes, letters) = (true, &letters[1..]);
    }
    let mut new = Vec::new();
    for c in letters.chars() {
        match c {
            'c' => by_bytes = true,
            'l' => by_bytes = false,
            'f' if tail => new.push(Arg::typed("-f")),
            'q' | 'v' | 'z' if !tail => new.push(Arg::typed(&format!("-{c}"))),
            _ => return,
        }
    }
    let sign = if plus { "+" } else { "" };
    new.push(Arg::typed(&format!("{}{sign}{number}", if by_bytes { "-c" } else { "-n" })));
    args.splice(..1, new);
}

/// `-n` and `-c` of head and tail: (counting bytes, the sign typed, the number).
fn count_option(cmd: &str, o: &Opts) -> Result<(bool, Option<char>, usize), i32> {
    let (which, value) = o.last(&["c", "bytes", "n", "lines"]).unwrap_or(("n", Some("10")));
    let by_bytes = matches!(which, "c" | "bytes");
    let spec = value.unwrap_or_default().trim();
    let sign = spec.chars().next().filter(|c| matches!(c, '+' | '-'));
    match count_usize(spec.strip_prefix(['-', '+']).unwrap_or(spec)) {
        Some(n) => Ok((by_bytes, sign, n)),
        None => Err(fail(cmd, &format!("invalid number of {}: '{spec}'", if by_bytes { "bytes" } else { "lines" }))),
    }
}

fn header(out: &mut Out, first: &mut bool, name: &str) {
    out.text(&format!("{}==> {} <==\r\n", if *first { "" } else { "\r\n" }, if name == "-" { "standard input" } else { name }));
    *first = false;
}

pub fn head(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let mut args = split(tail);
    old_count(&mut args, false);
    let known = Some("q quiet silent v verbose z zero-terminated");
    let o = match getopt(args, &["n", "c", "lines", "bytes"], Numbers::Count, known) {
        Ok(o) => o,
        Err(e) => return misused(cmd, &e),
    };
    let (by_bytes, sign, count) = match count_option(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let zero = o.any(&["z", "zero-terminated"]);
    let files = inputs(&o.args);
    let headers = (files.len() > 1 || o.any(&["v", "verbose"])) && !o.any(&["q", "quiet", "silent"]);
    let mut out = Out::new();
    let (mut r, mut first) = (0, true);
    for name in &files {
        // what is read here has an end, so it may be the file the output goes to
        let mut src = match Source::open(name, out.console) {
            Ok(s) => s.zero(zero),
            Err(e) => {
                r = out.fail(cmd, &e);
                continue;
            }
        };
        if headers {
            header(&mut out, &mut first, name);
        }
        if sign == Some('-') {
            // all but the last `count`
            let data = match src.rest() {
                Ok(d) => d,
                Err(e) => {
                    r = out.fail(cmd, &e);
                    continue;
                }
            };
            let end = if by_bytes {
                data.len().saturating_sub(count)
            } else {
                let ends = line_ends(&data, if zero { 0 } else { b'\n' });
                if count >= ends.len() {
                    0
                } else {
                    ends[ends.len() - count - 1]
                }
            };
            out.bytes(&data[..end]);
            continue;
        }
        let mut left = count;
        while left > 0 && !out.stop() {
            if by_bytes {
                let Some(c) = src.chunk() else { break };
                let take = c.len().min(left);
                out.bytes(&c[..take]);
                left -= take;
            } else {
                let Some(l) = src.line() else { break };
                out.bytes(l.body);
                out.bytes(l.eol);
                left -= 1;
            }
            if src.idle() {
                out.flush();
            }
        }
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

/// What is at a place in a file: fewer bytes than there is room for at its end.
fn read_at(h: HANDLE, pos: i64, buf: &mut [u8]) -> Result<usize, u32> {
    let mut n = 0u32;
    let ok =
        unsafe { SetFilePointerEx(h, pos, null_mut(), 0) != 0 && ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) != 0 };
    match last_error() {
        _ if ok => Ok(n as usize),
        ERROR_HANDLE_EOF => Ok(0),
        code => Err(code),
    }
}

fn size_of(h: HANDLE) -> i64 {
    let mut s = 0i64;
    unsafe { GetFileSizeEx(h, &mut s) };
    s
}

/// Where the last `lines` lines of a file begin, found from its end without reading the rest.
fn tail_start(h: HANDLE, size: i64, lines: usize, ends: u8) -> Result<i64, u32> {
    if lines == 0 {
        return Ok(size);
    }
    let mut buf = vec![0u8; 65536];
    let (mut pos, mut need) = (size, lines);
    while pos > 0 {
        let len = pos.min(buf.len() as i64);
        pos -= len;
        let got = read_at(h, pos, &mut buf[..len as usize])?;
        for i in (0..got).rev() {
            // the line feed that ends the file ends its last line: it is not a boundary
            if buf[i] == ends && pos + i as i64 != size - 1 {
                need -= 1;
                if need == 0 {
                    return Ok(pos + i as i64 + 1);
                }
            }
        }
    }
    Ok(0)
}

/// Where line `skip` + 1 begins.
fn line_start(h: HANDLE, size: i64, skip: usize, ends: u8) -> Result<i64, u32> {
    let mut buf = vec![0u8; 65536];
    let (mut pos, mut left) = (0i64, skip);
    while left > 0 && pos < size {
        let got = read_at(h, pos, &mut buf)?;
        if got == 0 {
            break;
        }
        for (i, &b) in buf[..got].iter().enumerate() {
            if b == ends {
                left -= 1;
                if left == 0 {
                    return Ok(pos + i as i64 + 1);
                }
            }
        }
        pos += got as i64;
    }
    Ok(if left == 0 { pos } else { size })
}

fn copy_range(h: HANDLE, mut pos: i64, end: i64, out: &mut Out) -> Result<(), u32> {
    let mut buf = vec![0u8; 65536];
    while pos < end && !out.stop() {
        let want = (end - pos).min(buf.len() as i64) as usize;
        let got = read_at(h, pos, &mut buf[..want])?;
        if got == 0 {
            break;
        }
        out.bytes(&buf[..got]);
        pos += got as i64;
    }
    Ok(())
}

/// A file that `tail -f` goes on reading.
struct Followed {
    name: String,
    /// INVALID_HANDLE_VALUE while there is no such file
    h: HANDLE,
    pos: i64,
}

impl Drop for Followed {
    fn drop(&mut self) {
        if self.h != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.h) };
        }
    }
}

fn open_shared(name: &str) -> HANDLE {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    unsafe { CreateFileW(w(name).as_ptr(), GENERIC_READ, share, null(), OPEN_EXISTING, 0, 0) }
}

pub fn tail(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let mut args = split(tail);
    old_count(&mut args, true);
    let valued = ["n", "c", "lines", "bytes", "s", "sleep-interval", "pid", "follow?"];
    let o = match getopt(args, &valued, Numbers::Count, Some("f F retry q quiet silent v verbose z zero-terminated")) {
        Ok(o) => o,
        Err(e) => return misused(cmd, &e),
    };
    let (by_bytes, sign, count) = match count_option(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let from_start = sign == Some('+');
    let ends = if o.any(&["z", "zero-terminated"]) { 0 } else { b'\n' };
    // -F keeps to the name: when a log is renamed and begun anew, it is the new one that counts
    let (follow, by_name) = match o.last(&["f", "F", "follow"]) {
        None => (false, false),
        Some(("F", _)) | Some((_, Some("name"))) => (true, true),
        Some((_, None | Some("descriptor"))) => (true, false),
        Some((_, Some(how))) => return fail(cmd, &format!("invalid argument '{how}' for '--follow': name or descriptor")),
    };
    let retry = o.any(&["F", "retry"]);
    let pause = match o.val(&["s", "sleep-interval"]).map(|v| (v, v.parse::<f64>())) {
        None => 250,
        Some((_, Ok(seconds))) if seconds >= 0.0 => ((seconds * 1000.0) as u64).clamp(50, 86_400_000),
        Some((v, _)) => return fail(cmd, &format!("invalid number of seconds: '{v}'")),
    };
    let until = match o.val(&["pid"]).map(|v| (v, v.parse::<u32>())) {
        None => None,
        Some((_, Ok(pid))) => Some(pid),
        Some((v, Err(_))) => return fail(cmd, &format!("invalid PID: '{v}'")),
    };
    let files = inputs(&o.args);
    let headers = (files.len() > 1 || o.any(&["v", "verbose"])) && !o.any(&["q", "quiet", "silent"]);
    let mut out = Out::new();
    let (mut r, mut first) = (0, true);
    let mut watched: Vec<Followed> = Vec::new();
    for name in &files {
        let h = if name == "-" || is_dir(name) { INVALID_HANDLE_VALUE } else { open_shared(name) };
        let code = last_error();
        let mut f = Followed { name: name.clone(), h, pos: 0 };
        // only a file on a disk can be read from its end
        if name == "-" || (h != INVALID_HANDLE_VALUE && unsafe { GetFileType(h) } != FILE_TYPE_DISK) {
            let data = match Source::open(name, out.console).and_then(Source::rest) {
                Ok(d) => d,
                Err(e) => {
                    r = out.fail(cmd, &e);
                    continue;
                }
            };
            if headers {
                header(&mut out, &mut first, name);
            }
            let start = if by_bytes {
                if from_start {
                    count.saturating_sub(1).min(data.len())
                } else {
                    data.len() - count.min(data.len())
                }
            } else {
                let ends = line_ends(&data, ends);
                if from_start {
                    if count <= 1 {
                        0
                    } else {
                        ends.get(count - 2).copied().unwrap_or(data.len())
                    }
                } else if count == 0 {
                    data.len()
                } else if count >= ends.len() {
                    0
                } else {
                    ends[ends.len() - count - 1]
                }
            };
            out.bytes(&data[start..]);
            continue;
        }
        if is_dir(name) {
            r = out.fail(cmd, &format!("error reading '{name}': Is a directory"));
            continue;
        }
        if h == INVALID_HANDLE_VALUE {
            r = out.fail(cmd, &format!("cannot open '{name}' for reading: {}", os_error(code)));
            if follow && retry {
                watched.push(f);
            }
            continue;
        }
        if follow && file_id(h).is_some() && file_id(h) == file_id(io::stdout()) {
            r = out.fail(cmd, &format!("{name}: input file is output file"));
            continue;
        }
        if headers {
            header(&mut out, &mut first, name);
        }
        f.pos = size_of(h);
        let n = i64::try_from(count).unwrap_or(i64::MAX);
        let start = match (by_bytes, from_start) {
            (true, true) => Ok((n - 1).clamp(0, f.pos)),
            (true, false) => Ok(f.pos - n.min(f.pos)),
            (false, true) => line_start(h, f.pos, count.saturating_sub(1), ends),
            (false, false) => tail_start(h, f.pos, count, ends),
        };
        if let Err(code) = start.and_then(|start| copy_range(h, start, f.pos, &mut out)) {
            r = out.fail(cmd, &format!("error reading '{name}': {}", os_error(code)));
        }
        if follow {
            watched.push(f);
        }
    }
    // -f: show what is added to the files, until Ctrl+C
    let mut last = watched.len().wrapping_sub(1);
    while !watched.is_empty() {
        // looked at first, so that what it wrote last is still shown
        let over = until.is_some_and(|pid| super::sys::signal(pid, 0).is_err());
        for (k, f) in watched.iter_mut().enumerate() {
            if by_name || f.h == INVALID_HANDLE_VALUE {
                let now = open_shared(&f.name);
                if now == INVALID_HANDLE_VALUE || is_dir(&f.name) || (f.h != INVALID_HANDLE_VALUE && file_id(now) == file_id(f.h)) {
                    unsafe { CloseHandle(now) };
                } else {
                    let what = if f.h == INVALID_HANDLE_VALUE { "has appeared" } else { "has been replaced" };
                    out.fail(cmd, &format!("'{}' {what};  following new file", f.name));
                    // what the old one got in the meantime comes first
                    if f.h != INVALID_HANDLE_VALUE {
                        let _ = copy_range(f.h, f.pos, size_of(f.h), &mut out);
                        unsafe { CloseHandle(f.h) };
                    }
                    (f.h, f.pos) = (now, 0);
                }
                if f.h == INVALID_HANDLE_VALUE {
                    continue;
                }
            }
            let size = size_of(f.h);
            if size < f.pos {
                out.fail(cmd, &format!("{}: file truncated", f.name));
                f.pos = 0;
            }
            if size > f.pos {
                if headers && k != last {
                    out.text(&format!("\r\n==> {} <==\r\n", f.name));
                    last = k;
                }
                if let Err(code) = copy_range(f.h, f.pos, size, &mut out) {
                    r = out.fail(cmd, &format!("error reading '{}': {}", f.name, os_error(code)));
                }
                f.pos = size;
            }
        }
        out.flush();
        if over || out.broken || !nap(pause) {
            break;
        }
    }
    r
}

pub fn wc(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["files0-from", "total"], Numbers::Flags, "l lines w words m chars c bytes L max-line-length");
    // lines, words, characters, bytes, longest line
    let mut show =
        [o.any(&["l", "lines"]), o.any(&["w", "words"]), o.any(&["m", "chars"]), o.any(&["c", "bytes"]), o.any(&["L", "max-line-length"])];
    if !show.contains(&true) {
        show = [true, true, false, true, false];
    }
    let total_line = o.val(&["total"]).unwrap_or("auto");
    if !matches!(total_line, "auto" | "always" | "only" | "never") {
        return fail(cmd, &format!("invalid argument '{total_line}' for '--total': auto, always, only or never"));
    }
    let mut named = operands(&o.args);
    if let Some(list) = o.val(&["files0-from"]) {
        if !named.is_empty() {
            return fail(cmd, &format!("extra operand '{}': files are named with --files0-from or one by one", named[0]));
        }
        named = match names_from(list) {
            Ok(names) => names,
            Err(e) => return fail(cmd, &e),
        };
        if named.is_empty() {
            return 0;
        }
    }
    let files = if named.is_empty() { vec!["-".to_string()] } else { named.clone() };
    let mut rows: Vec<([u64; 5], String)> = Vec::new();
    let mut total = [0u64; 5];
    let (mut regular, mut min_width, mut r) = (0u64, 1usize, 0);
    for name in &files {
        let mut src = match Source::open(name, false) {
            Ok(s) => s,
            Err(e) => {
                r = fail(cmd, &e);
                continue;
            }
        };
        let mut c = [0u64; 5];
        let (mut in_word, mut width) = (false, 0u64);
        while let Some(chunk) = src.chunk() {
            c[3] += chunk.len() as u64;
            for &b in chunk {
                match b {
                    b'\n' => {
                        c[0] += 1;
                        c[4] = c[4].max(width);
                        width = 0;
                    }
                    b'\r' => {}
                    b'\t' => width = (width / 8 + 1) * 8,
                    _ if b & 0xC0 != 0x80 => width += 1,
                    _ => {}
                }
                if b & 0xC0 != 0x80 {
                    c[2] += 1;
                }
                let space = matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C);
                if !space && !in_word {
                    c[1] += 1;
                }
                in_word = !space;
            }
            if interrupted() {
                return 1;
            }
        }
        if let Some(e) = src.error() {
            r = fail(cmd, &e);
        }
        c[4] = c[4].max(width);
        if name == "-" && unsafe { GetFileType(io::stdin()) } != FILE_TYPE_DISK {
            min_width = 7;
        } else {
            regular += c[3];
        }
        for i in 0..4 {
            total[i] += c[i];
        }
        total[4] = total[4].max(c[4]);
        rows.push((c, if named.is_empty() { String::new() } else { name.clone() }));
    }
    let columns = show.iter().filter(|&&s| s).count();
    let mut width = if files.len() == 1 && columns == 1 { 1 } else { regular.to_string().len().max(min_width) };
    match total_line {
        "only" => {
            rows = vec![(total, String::new())];
            width = 1;
        }
        "always" => rows.push((total, "total".to_string())),
        "auto" if files.len() > 1 => rows.push((total, "total".to_string())),
        _ => {}
    }
    let mut out = Out::new();
    for (c, name) in &rows {
        let nums: Vec<String> = (0..5).filter(|&i| show[i]).map(|i| format!("{:>width$}", c[i])).collect();
        out.line(&format!("{}{}{name}", nums.join(" "), if name.is_empty() { "" } else { " " }));
    }
    r
}

#[derive(Clone, Default)]
struct KeyOpts {
    numeric: bool,
    /// -g: 1e3 is a thousand
    general: bool,
    human: bool,
    month: bool,
    random: bool,
    version: bool,
    fold: bool,
    /// -d: only blanks, letters and digits count; -i: only what can be printed
    dictionary: bool,
    printing: bool,
    reverse: bool,
    blanks: bool,
    /// text is put in the order of the user's language, not of its bytes
    locale: bool,
}

impl KeyOpts {
    /// The letters of `-k 2,3nr`. False for one that is none.
    fn set(&mut self, letters: &str) -> bool {
        for c in letters.chars() {
            match c {
                'n' => self.numeric = true,
                'g' => self.general = true,
                'h' => self.human = true,
                'M' => self.month = true,
                'R' => self.random = true,
                'V' => self.version = true,
                'f' => self.fold = true,
                'd' => self.dictionary = true,
                'i' => self.printing = true,
                'r' => self.reverse = true,
                'b' => self.blanks = true,
                _ => return false,
            }
        }
        true
    }

    /// Compared by a number that is worked out once for each key.
    fn by_value(&self) -> bool {
        self.numeric || self.general || self.human || self.month || self.random
    }

    /// Orders that cannot both be followed, as the letters they were asked for with.
    fn conflict(&self) -> Option<String> {
        let all = [(self.general, 'g'), (self.human, 'h'), (self.month, 'M'), (self.numeric, 'n'), (self.random, 'R'), (self.version, 'V')];
        let on: String = all.iter().filter(|o| o.0).map(|o| o.1).collect();
        (on.len() > 1).then_some(on)
    }

    /// What is compared of a text under -d and -i, when that is not all of it.
    fn filter(&self, text: &[u8]) -> Option<Vec<u8>> {
        let keep = |b: &u8| {
            *b >= 0x80 || (!self.dictionary || blank(*b) || b.is_ascii_alphanumeric()) && (!self.printing || (0x20..0x7F).contains(b))
        };
        ((self.dictionary || self.printing) && !text.iter().all(keep)).then(|| text.iter().copied().filter(keep).collect())
    }
}

/// `-k 2,3`: from field 2 to the end of field 3. A zero end means the end of the line.
struct Key {
    f1: usize,
    c1: usize,
    f2: usize,
    c2: usize,
    /// -b of the end, which is apart from that of the start
    end_blanks: bool,
    o: KeyOpts,
}

fn parse_key(spec: &str, global: &KeyOpts) -> Option<Key> {
    let part = |s: &str| -> Option<(usize, usize, String)> {
        let e = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let f: usize = s[..e].parse().ok()?;
        let mut rest = &s[e..];
        let mut c = 0;
        if let Some(r) = rest.strip_prefix('.') {
            let e = r.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(r.len());
            c = r[..e].parse().ok()?;
            rest = &r[e..];
        }
        Some((f, c, rest.to_string()))
    };
    let (a, b) = match spec.split_once(',') {
        Some((a, b)) => (a, Some(b)),
        None => (spec, None),
    };
    let (f1, c1, l1) = part(a)?;
    let (f2, c2, l2) = match b {
        Some(b) => part(b)?,
        None => (0, 0, String::new()),
    };
    if f1 == 0 || (b.is_some() && f2 == 0) || (c1 == 0 && a.contains('.')) {
        return None;
    }
    let mut o = KeyOpts::default();
    let mut end_blanks = l2.contains('b');
    if !o.set(&l1) || !o.set(&l2) {
        return None;
    }
    if l1.is_empty() && l2.is_empty() {
        o = global.clone();
        end_blanks = global.blanks;
    } else {
        o.blanks = l1.contains('b');
    }
    o.locale = global.locale;
    Some(Key { f1, c1, f2, c2, end_blanks, o })
}

fn blank(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// Where each field of a line is. Without a separator a field is a run of blanks and the word after it.
fn fields(line: &[u8], sep: Option<&[u8]>) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    match sep {
        Some(sep) => {
            let mut start = 0;
            let mut i = 0;
            while i + sep.len() <= line.len() {
                if &line[i..i + sep.len()] == sep {
                    v.push((start, i));
                    i += sep.len();
                    start = i;
                } else {
                    i += 1;
                }
            }
            v.push((start, line.len()));
        }
        None => {
            let mut i = 0;
            while i < line.len() {
                let start = i;
                while i < line.len() && blank(line[i]) {
                    i += 1;
                }
                while i < line.len() && !blank(line[i]) {
                    i += 1;
                }
                v.push((start, i));
            }
        }
    }
    v
}

fn key_of<'a>(line: &'a [u8], k: &Key, sep: Option<&[u8]>) -> &'a [u8] {
    let f = fields(line, sep);
    let skip = |(mut s, e): (usize, usize), blanks: bool| {
        while blanks && s < e && blank(line[s]) {
            s += 1;
        }
        s
    };
    let start = f.get(k.f1 - 1).map_or(line.len(), |&r| skip(r, k.o.blanks).saturating_add(k.c1.saturating_sub(1)).min(line.len()));
    let end = if k.f2 == 0 {
        line.len()
    } else {
        f.get(k.f2 - 1).map_or(line.len(), |&r| if k.c2 == 0 { r.1 } else { skip(r, k.end_blanks).saturating_add(k.c2).min(line.len()) })
    };
    &line[start.min(end)..end]
}

/// The number a field starts with, as it is written; empty when it starts with none.
fn number_text(s: &[u8], general: bool) -> &[u8] {
    let s = &s[s.iter().position(|&b| !blank(b)).unwrap_or(s.len())..];
    let mut end = 0;
    let mut dot = false;
    for (i, &b) in s.iter().enumerate() {
        match b {
            // a plus sign is no part of a number to sort -n
            b'-' if i == 0 => {}
            b'+' if i == 0 && general => {}
            b'0'..=b'9' => {}
            b'.' if !dot => dot = true,
            _ => break,
        }
        end = i + 1;
    }
    if !s[..end].iter().any(u8::is_ascii_digit) {
        return &[];
    }
    if general && matches!(s.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(s.get(end + 1), Some(b'-' | b'+')));
        let digits = s[end + 1 + sign..].iter().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 {
            end += 1 + sign + digits;
        }
    }
    &s[..end]
}

fn number_of(text: &[u8]) -> f64 {
    std::str::from_utf8(text).ok().and_then(|t| t.parse().ok()).unwrap_or(0.0)
}

/// The number a field starts with; zero when it starts with none.
fn number(s: &[u8], general: bool) -> f64 {
    number_of(number_text(s, general))
}

/// `-g`: what is no number at all comes before every number, and a NaN is the next.
fn general_number(s: &[u8]) -> f64 {
    if !number_text(s, true).is_empty() {
        return number(s, true);
    }
    let t = String::from_utf8_lossy(s).trim_start().to_ascii_lowercase();
    match t.strip_prefix(['-', '+']).unwrap_or(&t) {
        u if u.starts_with("inf") && t.starts_with('-') => f64::NEG_INFINITY,
        u if u.starts_with("inf") => f64::INFINITY,
        // negative, they come before everything else in the order of `total_cmp`
        u if u.starts_with("nan") => -f64::NAN.abs(),
        _ => f64::from_bits(u64::MAX),
    }
}

/// Two numbers that are the same to 15 digits or so, digit by digit.
fn exact_cmp(a: &[u8], b: &[u8]) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let parts = |s| {
        let t: &[u8] = number_text(s, false);
        let (negative, t) = match t.strip_prefix(b"-") {
            Some(t) => (true, t),
            None => (false, t),
        };
        let dot = t.iter().position(|&b| b == b'.').unwrap_or(t.len());
        let (whole, part) = (&t[..dot], t.get(dot + 1..).unwrap_or(&[]));
        let whole = &whole[whole.iter().position(|&b| b != b'0').unwrap_or(whole.len())..];
        let part = &part[..part.iter().rposition(|&b| b != b'0').map_or(0, |p| p + 1)];
        (negative && !(whole.is_empty() && part.is_empty()), whole, part)
    };
    let (a, b) = (parts(a), parts(b));
    let size = a.1.len().cmp(&b.1.len()).then_with(|| a.1.cmp(b.1)).then_with(|| a.2.cmp(b.2));
    match (a.0, b.0) {
        (false, false) => size,
        (true, true) => size.reverse(),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
    }
}

/// 2K, 1.5M: first by the letter and then by the number, as `sort -h` has it (1023M before 1G).
fn human_number(s: &[u8]) -> f64 {
    let t = &s[s.iter().position(|&b| !blank(b)).unwrap_or(s.len())..];
    let digits = number_text(t, false).len();
    let v = number(t, false);
    let rank = t.get(digits).and_then(|c| b"KMGTPEZYRQ".iter().position(|u| *u == c.to_ascii_uppercase())).map_or(0, |p| p + 1);
    if v == 0.0 {
        return 0.0;
    }
    (rank as f64 + v.abs() / (v.abs() + 1.0)) * v.signum()
}

/// `-M`: jan is 1, dec is 12, and anything else comes before them.
fn month(s: &[u8]) -> f64 {
    let t = &s[s.iter().position(|&b| !blank(b)).unwrap_or(s.len())..];
    let Some(name) = t.get(..3) else { return 0.0 };
    let all = b"JANFEBMARAPRMAYJUNJULAUGSEPOCTNOVDEC";
    all.chunks(3).position(|m| m.eq_ignore_ascii_case(name)).map_or(0.0, |m| m as f64 + 1.0)
}

/// file2 before file10: runs of digits compare as numbers.
pub fn version_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let run = |s: &[u8], from: usize| from + s[from..].iter().take_while(|c| c.is_ascii_digit()).count();
            let (ei, ej) = (run(a, i), run(b, j));
            let strip = |s: &[u8]| s.iter().position(|&c| c != b'0').map_or(0, |p| s.len() - p);
            let (da, db) = (&a[i..ei], &b[j..ej]);
            let (na, nb) = (&da[da.len() - strip(da)..], &db[db.len() - strip(db)..]);
            let ord = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if ord != Ordering::Equal {
                return ord;
            }
            i = ei;
            j = ej;
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

/// LC_ALL=C (or LC_COLLATE, or LANG) asks for plain byte order, as it does on Unix.
fn c_locale() -> bool {
    ["LC_ALL", "LC_COLLATE", "LANG"]
        .iter()
        .find_map(|n| get_env(n).filter(|v| !v.is_empty()))
        .is_some_and(|v| v == "C" || v == "POSIX" || v.starts_with("C."))
}

/// How lines are ordered when nothing else is said: the order `sort` puts them in, and `comm` expects.
pub fn line_order() -> fn(&[u8], &[u8]) -> Ordering {
    if c_locale() {
        |a, b| a.cmp(b)
    } else {
        |a, b| collate(a, b, false)
    }
}

/// The order of the user's language, which is what SORT.EXE and a Unix sort in a UTF-8 locale both give:
/// apple, Banana, cherry rather than every capital before every small letter. Texts the language holds
/// equal are put in byte order, so that the order is still a complete one (and `uniq` after it works).
fn collate(a: &[u8], b: &[u8], fold: bool) -> Ordering {
    fn wide<'x>(s: &[u8], stack: &'x mut [u16; 96], heap: &'x mut Vec<u16>) -> &'x [u16] {
        if s.len() <= stack.len() && s.is_ascii() {
            for (d, &c) in stack.iter_mut().zip(s) {
                *d = c as u16;
            }
            &stack[..s.len()]
        } else {
            heap.extend(decode(s).encode_utf16());
            heap
        }
    }
    if a == b {
        return Ordering::Equal;
    }
    let (mut sa, mut sb) = ([0u16; 96], [0u16; 96]);
    let (mut ha, mut hb) = (Vec::new(), Vec::new());
    let (wa, wb) = (wide(a, &mut sa, &mut ha), wide(b, &mut sb, &mut hb));
    // 1: NORM_IGNORECASE. The answer is 1, 2 or 3 for less, equal and greater.
    let r = unsafe {
        CompareStringEx(null(), u32::from(fold), wa.as_ptr(), wa.len() as i32, wb.as_ptr(), wb.len() as i32, null_mut(), null_mut(), 0)
    };
    match r {
        1 => Ordering::Less,
        3 => Ordering::Greater,
        2 if fold => Ordering::Equal,
        _ => a.cmp(b),
    }
}

/// The bytes that stand for a text in the order of the language, added to `into`: comparing them is
/// comparing the texts as `collate` does.
fn sort_key(text: &[u8], fold: bool, wide: &mut Vec<u16>, into: &mut Vec<u8>) {
    if text.is_empty() {
        return;
    }
    wide.clear();
    if text.is_ascii() {
        wide.extend(text.iter().map(|&c| c as u16));
    } else {
        wide.extend(decode(text).encode_utf16());
    }
    // 0x400: LCMAP_SORTKEY, 1: NORM_IGNORECASE
    let flags = 0x400 | u32::from(fold);
    let start = into.len();
    let mut room = wide.len() * 6 + 32;
    loop {
        into.resize(start + room, 0);
        let n = unsafe {
            LCMapStringEx(
                null(),
                flags,
                wide.as_ptr(),
                wide.len() as i32,
                into[start..].as_mut_ptr(),
                room as i32,
                null_mut(),
                null_mut(),
                0,
            )
        };
        if n > 0 {
            // without the zero that ends it
            into.truncate(start + n as usize - 1);
            return;
        }
        let need = unsafe { LCMapStringEx(null(), flags, wide.as_ptr(), wide.len() as i32, null_mut(), 0, null_mut(), null_mut(), 0) };
        if need <= 0 || need as usize <= room {
            // no key to be had: the text itself, so that the order is at least a steady one
            into.truncate(start);
            into.extend_from_slice(text);
            return;
        }
        room = need as usize;
    }
}

fn cmp_key(a: &[u8], b: &[u8], o: &KeyOpts) -> Ordering {
    let ord = if o.version {
        version_cmp(a, b)
    } else {
        let trim = |s: &'_ [u8]| -> usize {
            if o.blanks {
                s.iter().position(|&c| !blank(c)).unwrap_or(s.len())
            } else {
                0
            }
        };
        let (a, b) = (&a[trim(a)..], &b[trim(b)..]);
        if o.locale {
            collate(a, b, o.fold)
        } else if o.fold {
            a.iter().map(u8::to_ascii_uppercase).cmp(b.iter().map(u8::to_ascii_uppercase))
        } else {
            a.cmp(b)
        }
    };
    if o.reverse {
        ord.reverse()
    } else {
        ord
    }
}

pub fn sort(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // Sizes, folders and threads are how GNU sort gets along with little memory. -m takes files that are
    // in order already, for which sorting them gives the same.
    let valued = [
        "k",
        "key",
        "t",
        "field-separator",
        "o",
        "output",
        "sort",
        "check?",
        "files0-from",
        "S",
        "buffer-size",
        "T",
        "temporary-directory",
        "parallel",
        "batch-size",
    ];
    let o = options!(
        cmd,
        tail,
        &valued,
        Numbers::Flags,
        "n numeric-sort g general-numeric-sort h human-numeric-sort V version-sort M month-sort R random-sort f ignore-case \
         d dictionary-order i ignore-nonprinting r reverse b ignore-leading-blanks u unique s stable c C m merge z zero-terminated"
    );
    const TROUBLE: i32 = 2;
    let wrong = |what: &str| fail(cmd, what).max(TROUBLE);
    let mut global = KeyOpts::default();
    for (letter, long) in [
        ("n", "numeric-sort"),
        ("g", "general-numeric-sort"),
        ("h", "human-numeric-sort"),
        ("V", "version-sort"),
        ("M", "month-sort"),
        ("R", "random-sort"),
        ("f", "ignore-case"),
        ("d", "dictionary-order"),
        ("i", "ignore-nonprinting"),
        ("r", "reverse"),
        ("b", "ignore-leading-blanks"),
    ] {
        if o.any(&[letter, long]) {
            global.set(letter);
        }
    }
    if let Some(how) = o.val(&["sort"]) {
        let letter = match how {
            "numeric" => "n",
            "general-numeric" => "g",
            "human-numeric" => "h",
            "version" => "V",
            "month" => "M",
            "random" => "R",
            _ => return wrong(&format!("invalid argument '{how}' for '--sort'")),
        };
        global.set(letter);
    }
    global.locale = !c_locale();
    let mut keys = Vec::new();
    for spec in o.vals(&["k", "key"]) {
        match parse_key(spec, &global) {
            Some(k) => keys.push(k),
            None => return wrong(&format!("invalid key: '{spec}'")),
        }
    }
    if let Some(both) = keys.iter().map(|k| &k.o).chain([&global]).find_map(KeyOpts::conflict) {
        return wrong(&format!("options '-{both}' are incompatible"));
    }
    let sep: Option<Vec<u8>> = match o.val(&["t", "field-separator"]) {
        None => None,
        Some("\\t") => Some(vec![b'\t']),
        Some("\\0") => Some(vec![0]),
        Some("") => return wrong("empty tab"),
        Some(s) if s.chars().count() > 1 => return wrong(&format!("multi-character tab '{s}'")),
        Some(s) => Some(s.as_bytes().to_vec()),
    };
    let sep = sep.as_deref();
    let (unique, stable, zero) = (o.any(&["u", "unique"]), o.any(&["s", "stable"]), o.any(&["z", "zero-terminated"]));
    // only look whether it is in order: -c says where it is not, -C says nothing
    let check = match o.last(&["c", "C", "check"]) {
        None => None,
        Some(("C", _)) | Some((_, Some("quiet" | "silent"))) => Some(false),
        Some((_, None | Some("diagnose-first"))) => Some(true),
        Some((_, Some(how))) => return wrong(&format!("invalid argument '{how}' for '--check'")),
    };
    let mut names = operands(&o.args);
    if let Some(list) = o.val(&["files0-from"]) {
        if !names.is_empty() {
            return wrong(&format!("extra operand '{}': files are named with --files0-from or one by one", names[0]));
        }
        names = match names_from(list) {
            Ok(n) if n.is_empty() => return wrong(&format!("no input from '{list}'")),
            Ok(n) => n,
            Err(e) => return wrong(&e),
        };
    } else if names.is_empty() {
        names.push("-".to_string());
    }
    if check.is_some() && names.len() > 1 {
        return wrong(&format!("extra operand '{}' not allowed with -c", names[1]));
    }
    let mut data: Vec<Vec<u8>> = Vec::new();
    for name in &names {
        match text_of(name) {
            Ok(d) => data.push(d),
            Err(e) => return wrong(&e),
        }
    }
    let eol = if zero { &b"\0"[..] } else { data.iter().find(|d| !d.is_empty()).map_or(&b"\r\n"[..], |d| eol_of(d)) };
    let recs: Vec<(&[u8], &[u8])> = data.iter().flat_map(|d| Lines::zero(d, zero)).collect();
    // What each key is in each line is worked out once, not at every comparison: where it lies, and the
    // number it stands for when it is compared as one.
    let nk = keys.len().max(1);
    let opts_of = |k: usize| if keys.is_empty() { &global } else { &keys[k].o };
    let text_of_key = |line, k: usize| if keys.is_empty() { line } else { key_of(line, &keys[k], sep) };
    // -d and -i compare less than there is, and that has to be put somewhere
    let filtered: Vec<Option<Vec<u8>>> = if (0..nk).any(|k| opts_of(k).dictionary || opts_of(k).printing) {
        recs.iter().flat_map(|(line, _)| (0..nk).map(|k| opts_of(k).filter(text_of_key(line, k)))).collect()
    } else {
        Vec::new()
    };
    let chance = std::collections::hash_map::RandomState::new();
    let mut cache: Vec<(&[u8], f64)> = Vec::with_capacity(recs.len() * nk);
    for (line, _) in &recs {
        for k in 0..nk {
            let text = match filtered.get(cache.len()) {
                Some(Some(less)) => less,
                _ => text_of_key(line, k),
            };
            let o = opts_of(k);
            let value = if o.numeric {
                number(text, false)
            } else if o.general {
                general_number(text)
            } else if o.human {
                human_number(text)
            } else if o.month {
                month(text)
            } else if o.random {
                std::hash::BuildHasher::hash_one(&chance, text) as f64
            } else {
                0.0
            };
            cache.push((text, value));
        }
    }
    // Text in the order of the language: each key is turned once into the bytes Windows would compare
    // (a sort key), and after that a comparison is a comparison of bytes. Past a size where the keys
    // would cost more memory than the time is worth, the texts are compared as they are.
    let total: usize = data.iter().map(Vec::len).sum();
    let worded = |o: &KeyOpts| o.locale && !(o.by_value() || o.version);
    let keyed = total <= (96 << 20) && (0..nk).any(|k| worded(opts_of(k)));
    let mut sort_keys: Vec<u8> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    if keyed {
        sort_keys.reserve(total * 2);
        spans.reserve(cache.len());
        let mut wide: Vec<u16> = Vec::new();
        // a key that has been seen (a column of a few words) is not turned into bytes a second time
        let mut seen: std::collections::HashMap<(&[u8], bool), (usize, usize)> = std::collections::HashMap::new();
        for (n, (text, _)) in cache.iter().enumerate() {
            let o = opts_of(n % nk);
            if !worded(o) {
                spans.push((0, 0));
                continue;
            }
            let from = if o.blanks { text.iter().position(|&c| !blank(c)).unwrap_or(text.len()) } else { 0 };
            let text = &text[from..];
            let short = text.len() <= 24;
            if short {
                if let Some(&span) = seen.get(&(text, o.fold)) {
                    spans.push(span);
                    continue;
                }
            }
            let start = sort_keys.len();
            sort_key(text, o.fold, &mut wide, &mut sort_keys);
            spans.push((start, sort_keys.len()));
            if short && seen.len() < 100_000 {
                seen.insert((text, o.fold), (start, sort_keys.len()));
            }
        }
    }
    let by_keys = |i: usize, j: usize| -> Ordering {
        for k in 0..nk {
            let o = opts_of(k);
            let (a, b) = (&cache[i * nk + k], &cache[j * nk + k]);
            let ord = if keyed && worded(o) {
                let (sa, sb) = (spans[i * nk + k], spans[j * nk + k]);
                let ord = sort_keys[sa.0..sa.1].cmp(&sort_keys[sb.0..sb.1]);
                // what the language holds equal is put in byte order, unless capitals were not to matter
                let ord = if ord == Ordering::Equal && !o.fold {
                    let trim = |s: &'_ [u8]| -> usize {
                        if o.blanks {
                            s.iter().position(|&c| !blank(c)).unwrap_or(s.len())
                        } else {
                            0
                        }
                    };
                    a.0[trim(a.0)..].cmp(&b.0[trim(b.0)..])
                } else {
                    ord
                };
                if o.reverse {
                    ord.reverse()
                } else {
                    ord
                }
            } else if o.by_value() {
                let ord = (a.1 + 0.0).total_cmp(&(b.1 + 0.0));
                // numbers of more digits than a floating-point one has room for
                let ord = if ord == Ordering::Equal && (o.numeric || o.human) { exact_cmp(a.0, b.0) } else { ord };
                if o.reverse {
                    ord.reverse()
                } else {
                    ord
                }
            } else {
                cmp_key(a.0, b.0, o)
            };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        Ordering::Equal
    };
    // lines that compare equal are put in byte order, unless told to keep the order they came in
    let full = |i: usize, j: usize| -> Ordering {
        by_keys(i, j).then_with(|| {
            if stable || unique {
                Ordering::Equal
            } else if global.reverse {
                recs[j].0.cmp(recs[i].0)
            } else {
                recs[i].0.cmp(recs[j].0)
            }
        })
    };
    if let Some(aloud) = check {
        for (n, rec) in recs.iter().enumerate().skip(1) {
            let ord = full(n - 1, n);
            if ord == Ordering::Greater || (unique && ord == Ordering::Equal) {
                if aloud {
                    fail(cmd, &format!("{}:{}: disorder: {}", names[0], n + 1, decode(rec.0)));
                }
                return 1;
            }
        }
        return 0;
    }
    let mut order: Vec<usize> = (0..recs.len()).collect();
    order.sort_by(|&i, &j| full(i, j));
    if unique {
        order.dedup_by(|b, a| by_keys(*a, *b) == Ordering::Equal);
    }
    let mut sink: Vec<u8> = Vec::new();
    let mut out = Out::new();
    let to_file = o.val(&["o", "output"]).map(to_windows);
    for (line, end) in order.into_iter().map(|i| recs[i]) {
        let end = if end.is_empty() { eol } else { end };
        if to_file.is_some() {
            sink.extend_from_slice(line);
            sink.extend_from_slice(end);
        } else {
            out.bytes(line);
            out.bytes(end);
            if out.stop() {
                break;
            }
        }
    }
    match to_file.map(|f| replace_file(&f, &sink)) {
        Some(Err(e)) => wrong(&e),
        _ => 0,
    }
}

pub fn uniq(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(
        cmd,
        tail,
        &["f", "skip-fields", "s", "skip-chars", "w", "check-chars", "all-repeated?", "group?"],
        Numbers::Flags,
        "c count d repeated u unique i ignore-case D z zero-terminated"
    );
    let (count, dups, uniques, icase) =
        (o.any(&["c", "count"]), o.any(&["d", "repeated"]), o.any(&["u", "unique"]), o.any(&["i", "ignore-case"]));
    // more than fits is as much as there is
    let number = |names: &[&str], what: &str, none: usize| match o.val(names) {
        None => Ok(none),
        Some(v) => count_usize(v).ok_or_else(|| fail(cmd, &format!("{v}: invalid number of {what}"))),
    };
    let nums = (
        number(&["f", "skip-fields"], "fields to skip", 0),
        number(&["s", "skip-chars"], "bytes to skip", 0),
        number(&["w", "check-chars"], "bytes to compare", usize::MAX),
    );
    let (Ok(skip_fields), Ok(skip_chars), Ok(width)) = nums else { return 1 };
    // all the lines of each group, with an empty line before, after or between the groups
    let every = o.last(&["D", "all-repeated", "group"]).map(|(name, how)| match (name, how) {
        ("group", None) => "separate",
        (_, how) => how.unwrap_or("none"),
    });
    let grouped = o.has("group");
    match every {
        Some("none") if !grouped => {}
        Some("append" | "both") if grouped => {}
        None | Some("prepend" | "separate") => {}
        Some(how) => return fail(cmd, &format!("invalid argument '{how}' for '--{}'", if grouped { "group" } else { "all-repeated" })),
    }
    if grouped && (count || dups || uniques || o.any(&["D", "all-repeated"])) {
        return fail(cmd, "--group is mutually exclusive with -c/-d/-D/-u");
    }
    if count && every.is_some() {
        return fail(cmd, "printing all duplicated lines and repeat counts is meaningless");
    }
    if uniques && every.is_some() {
        return fail(cmd, "all the repeated lines (-D) and only those that are not (-u) cannot both be had");
    }
    let key = |line: &[u8]| -> Vec<u8> {
        let mut i = 0;
        for _ in 0..skip_fields {
            if i == line.len() {
                break;
            }
            while i < line.len() && blank(line[i]) {
                i += 1;
            }
            while i < line.len() && !blank(line[i]) {
                i += 1;
            }
        }
        i = i.saturating_add(skip_chars).min(line.len());
        let end = i.saturating_add(width).min(line.len());
        if icase {
            line[i..end].to_ascii_lowercase()
        } else {
            line[i..end].to_vec()
        }
    };
    let files = operands(&o.args);
    if files.len() > 2 {
        return fail(cmd, &format!("extra operand '{}'", files[2]));
    }
    let mut out = Out::new();
    let mut src = match Source::open(files.first().map_or("-", |f| f.as_str()), true) {
        Ok(s) => s.zero(o.any(&["z", "zero-terminated"])),
        Err(e) => return fail(cmd, &e),
    };
    let to_file = files.get(1).filter(|f| *f != "-");
    if to_file.is_none() && src.is_output() {
        return fail(cmd, &format!("{}: input file is output file", files.first().map_or("-", |f| f.as_str())));
    }
    let mut sink: Vec<u8> = Vec::new();
    let mut put = |b: &[u8], out: &mut Out| {
        if to_file.is_some() {
            sink.extend_from_slice(b);
        } else {
            out.bytes(b);
        }
    };
    // the first line of the group there is now: (its text and ending, its key, how often it has come)
    let mut held: Option<(Vec<u8>, Vec<u8>, u64)> = None;
    let mut groups = 0u64;
    let finish = |held: &Option<(Vec<u8>, Vec<u8>, u64)>, put: &mut dyn FnMut(&[u8], &mut Out), out: &mut Out| {
        let Some((text, _, n)) = held else { return };
        if every.is_some() || (dups && *n < 2) || (uniques && *n > 1) {
            return;
        }
        if count {
            put(format!("{n:7} ").as_bytes(), out);
        }
        put(text, out);
    };
    let mut end: &[u8] = b"\r\n";
    while let Some(l) = src.line() {
        let k = key(l.body);
        end = l.end;
        let line = [l.body, l.end].concat();
        let same = matches!(&held, Some((_, hk, _)) if *hk == k);
        if !same {
            finish(&held, &mut put, &mut out);
            held = Some((line.clone(), k, 0));
        }
        let Some((first, _, n)) = &mut held else { continue };
        *n += 1;
        // -D waits for the second of a group, --group does not
        let begins = if grouped { *n == 1 } else { *n == 2 };
        if let Some(how) = every.filter(|_| begins || *n > 1) {
            if begins {
                if matches!(how, "prepend" | "both") || (groups > 0 && matches!(how, "separate" | "append")) {
                    put(l.end, &mut out);
                }
                groups += 1;
                if !grouped {
                    put(first, &mut out);
                }
            }
            put(&line, &mut out);
        }
        if src.idle() {
            out.flush();
        }
        if out.stop() {
            return 0;
        }
    }
    finish(&held, &mut put, &mut out);
    if groups > 0 && matches!(every, Some("append" | "both")) {
        put(end, &mut out);
    }
    let mut r = 0;
    ended(&mut out, cmd, &src, &mut r);
    match to_file.map(|f| replace_file(f, &sink)) {
        Some(Err(e)) => fail(cmd, &e),
        _ => r,
    }
}

/// `1,3-5,7-` as inclusive ranges counted from one, in order and without overlap.
fn ranges(list: &str) -> Option<Vec<(usize, usize)>> {
    // more than fits is the end of the line
    let at = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().unwrap_or(usize::MAX));
    let mut v = Vec::new();
    for part in list.split([',', ' ', '\t']) {
        let (a, b) = match part.split_once('-') {
            Some(("", "")) => return None,
            Some((a, b)) => (if a.is_empty() { 1 } else { at(a)? }, if b.is_empty() { usize::MAX } else { at(b)? }),
            None if part.is_empty() => return None,
            None => {
                let n = at(part)?;
                (n, n)
            }
        };
        if a == 0 || b < a {
            return None;
        }
        v.push((a, b));
    }
    v.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    Some(out)
}

/// Everything that is in none of these ranges.
fn other_than(ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 1usize;
    for &(a, b) in ranges {
        if a > from {
            out.push((from, a - 1));
        }
        if b == usize::MAX {
            return out;
        }
        from = b + 1;
    }
    out.push((from, usize::MAX));
    out
}

pub fn cut(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -n (do not split characters) is what -c does here in any case
    let o = options!(
        cmd,
        tail,
        &["f", "fields", "d", "delimiter", "c", "characters", "b", "bytes", "output-delimiter"],
        Numbers::Flags,
        "s only-delimited complement z zero-terminated n"
    );
    let lists: Vec<(&str, &str)> = [["f", "fields"], ["c", "characters"], ["b", "bytes"]]
        .iter()
        .flat_map(|names| o.vals(names).into_iter().map(|v| (names[0], v)).collect::<Vec<_>>())
        .collect();
    let &[(what, list)] = lists.as_slice() else {
        let why = if lists.is_empty() {
            "you must specify a list of bytes, characters, or fields"
        } else {
            "only one type of list may be specified"
        };
        return fail(cmd, why);
    };
    let Some(mut wanted) = ranges(list) else {
        return fail(cmd, &format!("invalid field or position list: '{list}'"));
    };
    if o.has("complement") {
        wanted = other_than(&wanted);
    }
    let delim = match o.val(&["d", "delimiter"]) {
        Some(_) if what != "f" => return fail(cmd, "an input delimiter may be specified only when operating on fields"),
        None => "\t".to_string(),
        Some(d) if d.chars().count() == 1 => d.to_string(),
        Some("\\t") => "\t".to_string(),
        Some(_) => return fail(cmd, "the delimiter must be a single character"),
    };
    let only_delimited = o.any(&["s", "only-delimited"]);
    if only_delimited && what != "f" {
        return fail(cmd, "suppressing non-delimited lines makes sense only when operating on fields");
    }
    // between fields it is the delimiter that was there; between runs of characters there is none
    let glue = o.val(&["output-delimiter"]).map_or(if what == "f" { delim.clone() } else { String::new() }, str::to_string);
    let zero = o.any(&["z", "zero-terminated"]);
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, true, r).zero(zero);
        while let Some(l) = src.line() {
            if what == "b" {
                let mut first = true;
                for &(a, b) in wanted.iter().take_while(|w| w.0 <= l.body.len()) {
                    if !first {
                        out.bytes(glue.as_bytes());
                    }
                    first = false;
                    out.bytes(&l.body[a - 1..b.min(l.body.len())]);
                }
            } else {
                let text = decode(l.body);
                if what == "f" && only_delimited && !text.contains(delim.as_str()) {
                    continue;
                }
                let kept = if what == "c" {
                    // where each character begins, and the end
                    let at: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
                    let n = at.len() - 1;
                    let runs: Vec<&str> = wanted.iter().take_while(|w| w.0 <= n).map(|&(a, b)| &text[at[a - 1]..at[b.min(n)]]).collect();
                    runs.join(&glue)
                } else if !text.contains(delim.as_str()) {
                    text.to_string()
                } else {
                    let parts: Vec<&str> = text.split(delim.as_str()).collect();
                    let runs = wanted.iter().take_while(|w| w.0 <= parts.len());
                    runs.flat_map(|&(a, b)| &parts[a - 1..b.min(parts.len())]).copied().collect::<Vec<_>>().join(&glue)
                };
                out.bytes(&recode(l.body, &kept));
            }
            out.bytes(l.end);
            if src.idle() {
                out.flush();
            }
            if out.stop() {
                return r;
            }
        }
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

/// The character after a backslash, and how many characters the escape took.
fn escape(c: &[char]) -> (char, usize) {
    match c.first() {
        None => ('\\', 0),
        Some('n') => ('\n', 1),
        Some('t') => ('\t', 1),
        Some('r') => ('\r', 1),
        Some('a') => ('\x07', 1),
        Some('b') => ('\x08', 1),
        Some('f') => ('\x0c', 1),
        Some('v') => ('\x0b', 1),
        Some('e') => ('\x1b', 1),
        Some('x') => {
            let n = c[1..].iter().take(2).take_while(|d| d.is_ascii_hexdigit()).count();
            if n == 0 {
                return ('x', 1);
            }
            let v = u32::from_str_radix(&c[1..1 + n].iter().collect::<String>(), 16).unwrap_or(0);
            (char::from_u32(v).unwrap_or('?'), 1 + n)
        }
        Some('u') | Some('U') => {
            let max = if c[0] == 'u' { 4 } else { 8 };
            let n = c[1..].iter().take(max).take_while(|d| d.is_ascii_hexdigit()).count();
            let v = u32::from_str_radix(&c[1..1 + n].iter().collect::<String>(), 16).unwrap_or(0);
            (char::from_u32(v).unwrap_or('?'), 1 + n)
        }
        Some('0'..='7') => {
            let n = c.iter().take(4).take_while(|d| ('0'..='7').contains(*d)).count().min(if c[0] == '0' { 4 } else { 3 });
            let v = u32::from_str_radix(&c[..n].iter().collect::<String>(), 8).unwrap_or(0);
            (char::from_u32(v).unwrap_or('?'), n)
        }
        Some(&other) => (other, 1),
    }
}

/// An escape that stands for a byte and not for a character, `\101` or `\x41`, and how long it is.
fn byte_escape(c: &[char]) -> Option<(u8, usize)> {
    if !matches!(c.first(), Some('0'..='7' | 'x')) {
        return None;
    }
    let (ch, used) = escape(c);
    (used > 1 || c[0] != 'x').then_some((ch as u32 as u8, used))
}

/// Text with its backslash escapes carried out.
pub fn unescape(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\\' {
            let (ch, used) = escape(&c[i + 1..]);
            out.push(ch);
            i += 1 + used;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// A set of characters as tr takes it.
#[derive(Debug, Default, PartialEq)]
struct TrSet {
    chars: Vec<char>,
    /// `[x*]`: where in `chars` this one goes, as often as it takes to make the set as long as the first
    filler: Option<(usize, char)>,
    /// something outside ASCII was typed as a character, not as the number of a byte
    wide: bool,
    /// a class other than upper and lower
    class: bool,
}

/// `a-z`, `[:digit:]`, `[=e=]`, `\n`, `\101`, and in the second set `[x*5]` and `[x*]`.
fn tr_set(spec: &str, second: bool) -> Result<TrSet, String> {
    let c: Vec<char> = spec.chars().collect();
    let mut out = TrSet::default();
    let mut i = 0;
    // one character or the escape of one
    let one = |i: &mut usize, wide: &mut bool| -> char {
        let lo = c[*i];
        *i += 1;
        if lo != '\\' || *i >= c.len() {
            *wide |= !lo.is_ascii();
            return lo;
        }
        let (ch, used) = escape(&c[*i..]);
        *wide |= !ch.is_ascii() && byte_escape(&c[*i..]).is_none();
        *i += used;
        ch
    };
    while i < c.len() {
        if c[i] == '[' && matches!(c.get(i + 1), Some(':' | '=')) {
            let mark = c[i + 1];
            if let Some(end) = (i + 2..c.len().saturating_sub(1)).find(|&k| c[k] == mark && c[k + 1] == ']') {
                let name: String = c[i + 2..end].iter().collect();
                if mark == '=' && end == i + 3 {
                    out.wide |= !c[i + 2].is_ascii();
                    out.chars.push(c[i + 2]);
                    i = end + 2;
                    continue;
                }
                let test: fn(&char) -> bool = match name.as_str() {
                    "alpha" => char::is_ascii_alphabetic,
                    "digit" => char::is_ascii_digit,
                    "alnum" => char::is_ascii_alphanumeric,
                    "upper" => char::is_ascii_uppercase,
                    "lower" => char::is_ascii_lowercase,
                    "space" => |c| matches!(c, ' ' | '\t'..='\r'),
                    "blank" => |c| matches!(c, ' ' | '\t'),
                    "punct" => char::is_ascii_punctuation,
                    "xdigit" => char::is_ascii_hexdigit,
                    "cntrl" => char::is_ascii_control,
                    "print" => |c| matches!(c, ' '..='~'),
                    "graph" => char::is_ascii_graphic,
                    _ if mark == '=' => return Err(format!("{name}: equivalence class operand must be a single character")),
                    _ => return Err(format!("invalid character class '{name}'")),
                };
                out.class |= !matches!(name.as_str(), "upper" | "lower");
                out.chars.extend((0u8..128).map(char::from).filter(test));
                i = end + 2;
                continue;
            }
        }
        if c[i] == '[' && second && i + 2 < c.len() {
            // [x*n]: n is octal when it begins with a zero, and none or zero is as many as needed
            let mut k = i + 1;
            let mut wide = false;
            let ch = one(&mut k, &mut wide);
            if c.get(k) == Some(&'*') {
                if let Some(end) = (k + 1..c.len()).find(|&e| c[e] == ']') {
                    let n: String = c[k + 1..end].iter().collect();
                    let times =
                        if n.is_empty() { Some(0) } else { usize::from_str_radix(&n, if n.starts_with('0') { 8 } else { 10 }).ok() };
                    match times {
                        Some(0) if out.filler.is_some() => return Err("only one [c*] repeat construct may appear in string2".to_string()),
                        Some(0) => out.filler = Some((out.chars.len(), ch)),
                        // there are no more characters than this to be translated
                        Some(n) => out.chars.resize(out.chars.len() + n.min(0x11_0000), ch),
                        None => return Err(format!("invalid repeat count '{n}' in [c*n] construct")),
                    }
                    out.wide |= wide;
                    i = end + 1;
                    continue;
                }
            }
        }
        let from = i;
        let lo = one(&mut i, &mut out.wide);
        if i + 1 < c.len() && c[i] == '-' {
            i += 1;
            let hi = one(&mut i, &mut out.wide);
            if hi < lo {
                let range: String = c[from..i].iter().collect();
                return Err(format!("range-endpoints of '{range}' are in reverse collating sequence order"));
            }
            out.chars.extend(lo..=hi);
            continue;
        }
        out.chars.push(lo);
    }
    Ok(out)
}

pub fn tr(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags, "d delete s squeeze-repeats c C complement t truncate-set1");
    let (delete, squeeze, complement) = (o.any(&["d", "delete"]), o.any(&["s", "squeeze-repeats"]), o.any(&["c", "C", "complement"]));
    if o.args.is_empty() {
        return fail(cmd, "missing operand");
    }
    // deleting takes one set, deleting and squeezing one for each; squeezing alone may translate first
    let (least, most) = match (delete, squeeze) {
        (true, false) => (1, 1),
        (false, true) => (1, 2),
        _ => (2, 2),
    };
    if o.args.len() < least {
        return fail(cmd, &format!("missing operand after '{}'", o.args[0].text));
    }
    if let Some(extra) = o.args.get(most) {
        return fail(cmd, &format!("extra operand '{}'", extra.text));
    }
    let mut sets = Vec::new();
    for (k, a) in o.args.iter().enumerate() {
        match tr_set(&a.text, k == 1) {
            Ok(s) => sets.push(s),
            Err(e) => return fail(cmd, &e),
        }
    }
    let wide = sets.iter().any(|s| s.wide);
    let translate = !delete && sets.len() == 2;
    if translate {
        if sets[1].class {
            return fail(cmd, "when translating, the only character classes that may appear in string2 are 'upper' and 'lower'");
        }
        if let Some((at, ch)) = sets[1].filler {
            // the complement of a set is every other byte
            let all = if complement { 256 - sets[0].chars.len().min(256) } else { sets[0].chars.len() };
            let more = all.saturating_sub(sets[1].chars.len());
            sets[1].chars.splice(at..at, std::iter::repeat_n(ch, more));
        }
        if o.any(&["t", "truncate-set1"]) && !complement {
            let n = sets[1].chars.len();
            sets[0].chars.truncate(n);
        } else if sets[1].chars.is_empty() && !sets[0].chars.is_empty() {
            return fail(cmd, "when not truncating set1, string2 must be non-empty");
        }
    }
    let sets: Vec<Vec<char>> = sets.into_iter().map(|s| s.chars).collect();
    let set1 = &sets[0];
    let set2: &[char] = sets.get(1).map_or(&[], |s| s.as_slice());
    let in1 = |c: char| set1.contains(&c) != complement;
    // what becomes of a character (`None`: deleted) and whether repeats of the result are squeezed
    let act = |c: char| -> (Option<char>, bool) {
        if delete {
            if in1(c) {
                return (None, false);
            }
            return (Some(c), squeeze && set2.contains(&c));
        }
        if !translate || set2.is_empty() {
            return (Some(c), squeeze && in1(c));
        }
        let to = if complement {
            if in1(c) {
                *set2.last().unwrap_or(&c)
            } else {
                c
            }
        } else {
            match set1.iter().rposition(|&x| x == c) {
                Some(p) => set2[p.min(set2.len() - 1)],
                None => c,
            }
        };
        (Some(to), squeeze && set2.contains(&to))
    };
    // Windows text ends its lines with two characters. Where the first set speaks of the line feed and
    // nobody mentions the carriage return, the pair is the newline: `tr '\n' ' '` leaves no stray
    // returns behind, and `tr -cd 'a-z\n'` keeps the line endings whole.
    let crlf = set1.contains(&'\n') && !sets.iter().flatten().any(|&c| c == '\r');
    let mut out = Out::new();
    let mut last: Option<char> = None;
    if !wide {
        // exactly as GNU tr works: a byte at a time
        let table: Vec<(Option<char>, bool)> = (0u8..=255).map(|b| act(char::from(b))).collect();
        let mut src = match Source::open("-", false) {
            Ok(s) if s.is_output() => return fail(cmd, "standard input is the output file"),
            Ok(s) => s,
            Err(e) => return fail(cmd, &e),
        };
        let mut buf = Vec::new();
        let mut put = |b: u8, buf: &mut Vec<u8>| {
            let (to, sq) = table[b as usize];
            let Some(to) = to else { return };
            if sq && last == Some(to) {
                return;
            }
            last = Some(to);
            buf.push(to as u8);
        };
        // a carriage return seen and not yet dealt with: what follows says what it was
        let mut held = false;
        while let Some(chunk) = src.chunk() {
            buf.clear();
            for &b in chunk {
                if held {
                    held = false;
                    if b != b'\n' {
                        put(b'\r', &mut buf);
                    } else if complement {
                        buf.push(b'\r');
                    }
                }
                if crlf && b == b'\r' {
                    held = true;
                } else {
                    put(b, &mut buf);
                }
            }
            out.bytes(&buf);
            if src.idle() {
                out.flush();
            }
            if out.stop() {
                break;
            }
        }
        if held {
            buf.clear();
            put(b'\r', &mut buf);
            out.bytes(&buf);
        }
        let mut r = 0;
        ended(&mut out, cmd, &src, &mut r);
        return r;
    }
    let data = match text_of("-") {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let mut result = String::new();
    let text = decode(&data);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if crlf && c == '\r' && chars.peek() == Some(&'\n') {
            if complement {
                result.push(c);
            }
            continue;
        }
        let (to, sq) = act(c);
        let Some(to) = to else { continue };
        if sq && last == Some(to) {
            continue;
        }
        last = Some(to);
        result.push(to);
    }
    out.bytes(&recode(&data, &result));
    0
}

pub fn tee(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -p: a file that cannot be written to does not stop the others, which is so in any case
    let o = options!(cmd, tail, &[], Numbers::Flags, "a append i ignore-interrupts p");
    let (append, stubborn) = (o.any(&["a", "append"]), o.any(&["i", "ignore-interrupts"]));
    let mut r = 0;
    let mut files = Vec::new();
    for name in operands(&o.args) {
        match create(&name, append) {
            // what is added to the file would be read again, and added again
            Ok(h) if file_id(h).is_some() && file_id(h) == file_id(io::stdin()) => {
                r = fail(cmd, &format!("{name}: input file is output file"));
                unsafe { CloseHandle(h) };
            }
            Ok(h) => files.push((name, h)),
            Err(e) => r = fail(cmd, &e),
        }
    }
    let mut out = Out::new();
    match Source::open("-", false) {
        Ok(src) if src.is_output() => r = out.fail(cmd, "standard input is the output file"),
        Ok(mut src) => {
            while let Some(chunk) = src.chunk() {
                out.bytes(chunk);
                files.retain(|(name, h)| {
                    let written = io::write_bytes(*h, chunk);
                    if !written {
                        let code = last_error();
                        r = out.fail(cmd, &format!("{name}: {}", os_error(code)));
                        unsafe { CloseHandle(*h) };
                    }
                    written
                });
                out.flush();
                if interrupted() && !stubborn {
                    break;
                }
            }
            ended(&mut out, cmd, &src, &mut r);
        }
        Err(e) => r = out.fail(cmd, &e),
    }
    for (_, h) in files {
        unsafe { CloseHandle(h) };
    }
    r
}

/// Which lines `nl` numbers.
enum Style {
    All,
    Filled,
    None,
    Like(Box<super::regex::Regex>),
}

fn style(text: &str) -> Result<Style, String> {
    match text {
        "a" => Ok(Style::All),
        "t" => Ok(Style::Filled),
        "n" => Ok(Style::None),
        _ => match text.strip_prefix('p') {
            Some(p) => super::regex::Regex::new(p, false, false).map(|re| Style::Like(Box::new(re))),
            None => Err(format!("invalid numbering style: '{text}'")),
        },
    }
}

pub fn nl(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let valued = [
        "b",
        "body-numbering",
        "h",
        "header-numbering",
        "f",
        "footer-numbering",
        "n",
        "number-format",
        "w",
        "number-width",
        "s",
        "number-separator",
        "v",
        "starting-line-number",
        "i",
        "line-increment",
        "l",
        "join-blank-lines",
        "d",
        "section-delimiter",
    ];
    let o = options!(cmd, tail, &valued, Numbers::Flags, "p no-renumber");
    let mut styles = Vec::new();
    for (names, usual) in [(["h", "header-numbering"], "n"), (["b", "body-numbering"], "t"), (["f", "footer-numbering"], "n")] {
        match style(o.val(&names).unwrap_or(usual)) {
            Ok(s) => styles.push(s),
            Err(e) => return fail(cmd, &e),
        }
    }
    let number = |names: &[&str], what: &str, usual: i64| match o.val(names).map(|v| (v, v.trim().parse::<i64>())) {
        None => Ok(usual),
        Some((_, Ok(n))) => Ok(n),
        Some((v, Err(_))) => Err(fail(cmd, &format!("invalid {what}: '{v}'"))),
    };
    let numbers = (
        number(&["v", "starting-line-number"], "starting line number", 1),
        number(&["i", "line-increment"], "line number increment", 1),
        number(&["w", "number-width"], "line number field width", 6),
        number(&["l", "join-blank-lines"], "line number of blank lines", 1),
    );
    let (Ok(start), Ok(step), Ok(width), Ok(joined)) = numbers else { return 1 };
    let Some(width) = i32::try_from(width).ok().filter(|w| *w > 0).map(|w| w as usize) else {
        return fail(cmd, &format!("invalid line number field width: '{width}'"));
    };
    if joined < 1 {
        return fail(cmd, &format!("invalid line number of blank lines: '{joined}'"));
    }
    let format = o.val(&["n", "number-format"]).unwrap_or("rn");
    if !matches!(format, "ln" | "rn" | "rz") {
        return fail(cmd, &format!("invalid line numbering format: '{format}'"));
    }
    let sep = unescape(o.val(&["s", "number-separator"]).unwrap_or("\t"));
    // one mark in a line is the start of a footer, two of the body, three of a header
    let mut mark = o.val(&["d", "section-delimiter"]).unwrap_or("\\:").to_string();
    if mark.chars().count() == 1 {
        mark.push(':');
    }
    let section = |line: &[u8]| (1..=3).find(|&n| !mark.is_empty() && line == mark.repeat(n).as_bytes()).map(|n| 3 - n);
    let mut now = 1;
    let mut n = Some(start);
    let mut blanks = 0;
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, true, r);
        while let Some(l) = src.line() {
            if let Some(which) = section(l.body) {
                now = which;
                if !o.any(&["p", "no-renumber"]) {
                    n = Some(start);
                }
                out.bytes(l.end);
                continue;
            }
            let counted = match &styles[now] {
                Style::All if joined > 1 && l.body.is_empty() => {
                    blanks += 1;
                    blanks == joined
                }
                Style::All => true,
                Style::Filled => !l.body.is_empty(),
                Style::None => false,
                Style::Like(re) => re.is_match(&decode(l.body)),
            };
            if counted {
                blanks = 0;
                let Some(number) = n else { return out.fail(cmd, "line number overflow") };
                let digits = number.unsigned_abs().to_string();
                let sign = if number < 0 { "-" } else { "" };
                let pad = width.saturating_sub(digits.len() + sign.len());
                if format == "rn" {
                    out.fill(b' ', pad);
                }
                out.text(sign);
                if format == "rz" {
                    out.fill(b'0', pad);
                }
                out.text(&digits);
                if format == "ln" {
                    out.fill(b' ', pad);
                }
                out.text(&sep);
                n = number.checked_add(step);
            } else {
                out.fill(b' ', width + sep.chars().count());
            }
            out.bytes(l.body);
            out.bytes(l.end);
            if src.idle() {
                out.flush();
            }
            if out.stop() {
                return r;
            }
        }
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

pub fn tac(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "separator"], Numbers::Flags, "b before");
    let sep = o.val(&["s", "separator"]).map(unescape);
    if sep.as_deref() == Some("") {
        return fail(cmd, "separator cannot be empty");
    }
    let before = o.any(&["b", "before"]);
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let data = match text_of(&name) {
            Ok(d) => d,
            Err(e) => {
                r = out.fail(cmd, &e);
                continue;
            }
        };
        // where a piece ends: after each separator, or in front of it
        let mark = sep.as_deref().unwrap_or("\n").as_bytes();
        let mut cuts = vec![0];
        let mut i = 0;
        while i + mark.len() <= data.len() {
            if data[i..].starts_with(mark) {
                cuts.push(if before { i } else { i + mark.len() });
                i += mark.len();
            } else {
                i += 1;
            }
        }
        cuts.push(data.len());
        for piece in cuts.windows(2).rev() {
            out.bytes(&data[piece[0]..piece[1]]);
            if out.stop() {
                return r;
            }
        }
    }
    r
}

pub fn rev(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags, "");
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, true, r);
        while let Some(l) = src.line() {
            let turned: String = decode(l.body).chars().rev().collect();
            out.bytes(&recode(l.body, &turned));
            out.bytes(l.eol);
            if src.idle() {
                out.flush();
            }
            if out.stop() {
                return r;
            }
        }
        ended(&mut out, cmd, &src, &mut r);
    }
    r
}

pub fn seq(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "separator", "f", "format"], Numbers::Operands, "w equal-width");
    let words = o.texts();
    if !(1..=3).contains(&words.len()) {
        return fail(cmd, "usage: seq [-w] [-s separator] [-f format] [first [step]] last");
    }
    let mut nums = Vec::new();
    for t in &words {
        let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).and_then(|h| u64::from_str_radix(h, 16).ok());
        match hex.map(|n| n as f64).or_else(|| t.trim().parse().ok()).filter(|v: &f64| !v.is_nan()) {
            Some(v) => nums.push(v),
            None => return fail(cmd, &format!("invalid floating point argument: '{t}'")),
        }
    }
    let (first, step, last) = match nums.as_slice() {
        [f, s, l] => (*f, *s, *l),
        [f, l] => (*f, 1.0, *l),
        _ => (1.0, 1.0, nums[0]),
    };
    if step == 0.0 {
        return fail(cmd, &format!("invalid Zero increment value: '{}'", words[1]));
    }
    let sep = o.val(&["s", "separator"]).map_or("\r\n".to_string(), unescape);
    let equal = o.any(&["w", "equal-width"]);
    let format: Option<Vec<char>> = o.val(&["f", "format"]).map(|f| f.chars().collect());
    if let Some(f) = &format {
        if equal {
            return fail(cmd, "format string may not be specified when printing equal width strings");
        }
        if let Err(why) = one_number(f) {
            return fail(cmd, &format!("format '{}' {why}", f.iter().collect::<String>()));
        }
    }
    let mut out = Out::new();
    let mut k = 0u64;
    // whole numbers are counted as such, of any length
    let whole: Option<Vec<i128>> = words.iter().map(|t| t.parse().ok()).collect();
    if let (Some(n), None) = (whole, &format) {
        let (mut v, step, last) = match n.as_slice() {
            [f, s, l] => (*f, *s, *l),
            [f, l] => (*f, 1, *l),
            _ => (1, 1, n[0]),
        };
        let width = if equal { v.to_string().len().max(last.to_string().len()) } else { 0 };
        while if step > 0 { v <= last } else { v >= last } {
            if k > 0 {
                out.text(&sep);
            }
            // zeros go after the sign
            let (sign, digits) = (if v < 0 { "-" } else { "" }, v.unsigned_abs().to_string());
            out.text(sign);
            out.fill(b'0', width.saturating_sub(sign.len() + digits.len()));
            out.text(&digits);
            k += 1;
            let Some(next) = v.checked_add(step) else { break };
            v = next;
            if out.stop() {
                return 0;
            }
        }
    } else {
        // 1.50 has two decimals and 1.5e1 none
        let decimals = |t: &String| {
            let (digits, power) = t.split_once(['e', 'E']).unwrap_or((t, "0"));
            let written = digits.split_once('.').map_or(0, |(_, d)| d.len() as i64);
            (written - power.parse::<i64>().unwrap_or(0)).clamp(0, 1100) as usize
        };
        let prec = words[..words.len() - 1].iter().map(decimals).max().unwrap_or(0);
        let show = |v: f64| format!("{v:.prec$}");
        let width = if equal { show(first).len().max(show(last).len()) } else { 0 };
        loop {
            let v = first + k as f64 * step;
            let slack = step.abs() * 1e-9;
            if (step > 0.0 && v > last + slack) || (step < 0.0 && v < last - slack) {
                break;
            }
            if k > 0 {
                out.text(&sep);
            }
            match &format {
                Some(f) => {
                    let _ = format_once(f, &[Arg::given(v.to_string())], &mut 0, &mut out, &mut false);
                }
                None => {
                    let mut text = show(v);
                    if text.len() < width {
                        // zeros go after the sign
                        let at = usize::from(text.starts_with('-'));
                        text.insert_str(at, &"0".repeat(width - text.len()));
                    }
                    out.text(&text);
                }
            }
            k += 1;
            if out.stop() {
                return 0;
            }
        }
    }
    if k > 0 {
        out.text("\r\n");
    }
    0
}

/// `seq -f` takes a format with one floating-point number in it.
fn one_number(f: &[char]) -> Result<(), String> {
    let mut found = false;
    let mut i = 0;
    while i < f.len() {
        if f[i] != '%' {
            i += 1;
            continue;
        }
        if f.get(i + 1) == Some(&'%') {
            i += 2;
            continue;
        }
        if found {
            return Err("has too many % directives".to_string());
        }
        found = true;
        i += 1;
        i += f[i..].iter().take_while(|c| "-+ 0#123456789.".contains(**c)).count();
        match f.get(i) {
            Some('e' | 'E' | 'f' | 'F' | 'g' | 'G') => i += 1,
            Some(c) => return Err(format!("has unknown %{c} directive")),
            None => return Err("ends in %".to_string()),
        }
    }
    if found {
        Ok(())
    } else {
        Err("has no % directive".to_string())
    }
}

pub fn yes(_sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    let words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    let line = format!("{}\r\n", if words.is_empty() { "y".to_string() } else { words.join(" ") });
    let block = line.repeat((4096 / line.len()).max(1));
    let mut out = Out::new();
    while !out.stop() {
        out.text(&block);
    }
    0
}

/// The decimals of a number that are worked out; a floating-point one has no more than 1074, and the rest
/// that are asked for are zeros.
const DECIMALS: usize = 1100;

/// `%e` as C prints it: 1.500000 and e+03.
fn c_exp(v: f64, prec: usize, upper: bool) -> (String, String) {
    let s = format!("{v:.prec$e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    (m.to_string(), format!("{}{}{:02}", if upper { 'E' } else { 'e' }, if e < 0 { '-' } else { '+' }, e.abs()))
}

/// `%g`: the shorter of %f and %e, without trailing zeros (`%#g` keeps them).
fn c_general(v: f64, prec: usize, upper: bool, zeros: bool) -> String {
    let p = prec.clamp(1, DECIMALS);
    let probe = format!("{:.*e}", p - 1, v);
    let exp: i32 = probe.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0);
    let strip = |s: &str| -> String {
        if s.contains('.') && !zeros {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if exp < -4 || exp >= p as i32 {
        let (m, e) = c_exp(v, p - 1, upper);
        format!("{}{e}", strip(&m))
    } else {
        strip(&format!("{:.*}", (p as i32 - 1 - exp).max(0) as usize, v))
    }
}

/// Say what is wrong with an argument of printf, and go on.
fn doubtful(text: &str, what: &str, bad: &mut bool) {
    io::errln(&format!("printf: '{text}': {what}"));
    *bad = true;
}

/// A printf argument as a whole number: decimal, 0x hex, 0 octal, or 'c for a character's code. A number
/// with something after it counts as far as it goes.
fn int_arg(s: Option<&str>, bad: &mut bool) -> i128 {
    let Some(s) = s else { return 0 };
    let t = s.trim_start();
    if let Some(c) = t.strip_prefix(['\'', '"']) {
        return c.chars().next().map_or(0, |c| i128::from(c as u32));
    }
    let (negative, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let (radix, digits) = match body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        Some(h) if h.starts_with(|c: char| c.is_ascii_hexdigit()) => (16, h),
        _ if body.starts_with('0') => (8, body),
        _ => (10, body),
    };
    let used = digits.chars().take_while(|c| c.is_digit(radix)).count();
    if used == 0 {
        doubtful(s, "expected a numeric value", bad);
        return 0;
    }
    if used < digits.len() {
        doubtful(s, "value not completely converted", bad);
    }
    let v = i128::from_str_radix(&digits[..used], radix).unwrap_or(i128::MAX);
    if negative {
        -v
    } else {
        v
    }
}

/// The nearest number there is room for, with a word about it when that is another one.
fn limited(v: i128, low: i128, high: i128, bad: &mut bool) -> i128 {
    if v < low || v > high {
        doubtful(&v.to_string(), "Numerical result out of range", bad);
    }
    v.clamp(low, high)
}

/// A printf argument as a floating-point number.
fn float_arg(s: Option<&str>, bad: &mut bool) -> f64 {
    let Some(s) = s else { return 0.0 };
    let t = s.trim_start();
    if let Ok(v) = t.parse() {
        return v;
    }
    if t.starts_with(['\'', '"']) || t.trim_start_matches(['-', '+']).to_ascii_lowercase().starts_with("0x") {
        return int_arg(Some(s), bad) as f64;
    }
    let number = number_text(t.as_bytes(), true);
    if number.is_empty() {
        doubtful(s, "expected a numeric value", bad);
    } else {
        doubtful(s, "value not completely converted", bad);
    }
    number_of(number)
}

/// Where printf writes: standard output, or what a test looks at.
trait Print {
    fn text(&mut self, s: &str);
    /// a byte that was asked for as such, whatever the code page
    fn byte(&mut self, b: u8);
    fn fill(&mut self, b: u8, n: usize);
}

impl Print for Out {
    fn text(&mut self, s: &str) {
        Out::text(self, s);
    }
    fn byte(&mut self, b: u8) {
        self.bytes(&[b]);
    }
    fn fill(&mut self, b: u8, n: usize) {
        Out::fill(self, b, n);
    }
}

/// The escape at the start of `c` (which is after the backslash), printed; how long it was.
fn print_escape(c: &[char], out: &mut dyn Print) -> usize {
    if let Some((b, used)) = byte_escape(c) {
        out.byte(b);
        return used;
    }
    match c.first() {
        Some('\\' | '"' | 'a' | 'b' | 'e' | 'f' | 'n' | 'r' | 't' | 'v' | 'u' | 'U') => {
            let (ch, used) = escape(c);
            out.text(ch.encode_utf8(&mut [0; 4]));
            used
        }
        // not an escape: a backslash like those in a path
        _ => {
            out.text("\\");
            0
        }
    }
}

/// What `%b` prints: text with its escapes carried out. True when `\c` said to stop.
fn print_escaped(s: &str, out: &mut dyn Print) -> bool {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let plain = c[i..].iter().take_while(|ch| **ch != '\\').count();
        out.text(&c[i..i + plain].iter().collect::<String>());
        i += plain;
        if i < c.len() {
            if c.get(i + 1) == Some(&'c') {
                return true;
            }
            i += 1 + print_escape(&c[i + 1..], out);
        }
    }
    false
}

/// `%q`: a word as a Unix shell would have to be given it.
fn shell_quoted(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "%+,-./:=@_".contains(c)) {
        s.to_string()
    } else if s.contains('\'') && !s.contains(['"', '$', '`', '\\', '!']) {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Counts what `%b` prints, for a width.
struct Length(usize);

impl Print for Length {
    fn text(&mut self, s: &str) {
        self.0 += s.chars().count();
    }
    fn byte(&mut self, _: u8) {
        self.0 += 1;
    }
    fn fill(&mut self, _: u8, n: usize) {
        self.0 += n;
    }
}

/// One pass over a printf format. True when `\c` said to stop, an error when the format makes no sense.
fn format_once(fmt: &[char], args: &[Arg], idx: &mut usize, out: &mut dyn Print, bad: &mut bool) -> Result<bool, String> {
    let mut i = 0;
    while i < fmt.len() {
        match fmt[i] {
            '\\' => {
                if fmt.get(i + 1) == Some(&'c') {
                    return Ok(true);
                }
                i += 1 + print_escape(&fmt[i + 1..], out);
            }
            '%' if fmt.get(i + 1) == Some(&'%') => {
                out.text("%");
                i += 2;
            }
            '%' => {
                let start = i;
                i += 1;
                let mut flags = String::new();
                while let Some(&f) = fmt.get(i).filter(|f| "-+ 0#".contains(**f)) {
                    flags.push(f);
                    i += 1;
                }
                // digits, or * for an argument; what no program could mean is refused
                let mut take = |i: &mut usize, what: &str| -> Result<Option<i64>, String> {
                    let value = if fmt.get(*i) == Some(&'*') {
                        *i += 1;
                        *idx += 1;
                        args.get(*idx - 1).map(|a| int_arg(Some(&a.text), bad))
                    } else {
                        let n = fmt[*i..].iter().take_while(|c| c.is_ascii_digit()).count();
                        let digits: String = fmt[*i..*i + n].iter().collect();
                        *i += n;
                        (n > 0).then(|| digits.parse().unwrap_or(i128::MAX))
                    };
                    match value {
                        None => Ok(None),
                        Some(v) => i32::try_from(v).map(|v| Some(i64::from(v))).map_err(|_| format!("invalid {what}: '{v}'")),
                    }
                };
                let width = take(&mut i, "field width")?.unwrap_or(0);
                let mut prec = None;
                if fmt.get(i) == Some(&'.') {
                    i += 1;
                    // a negative one is none
                    prec = usize::try_from(take(&mut i, "precision")?.unwrap_or(0)).ok();
                }
                let left = flags.contains('-') || width < 0;
                let width = width.unsigned_abs() as usize;
                // length letters mean nothing here
                let lengths = fmt[i..].iter().take_while(|c| matches!(c, 'l' | 'h' | 'z' | 'j' | 't' | 'L')).count();
                let Some(&conv) = fmt.get(i + lengths) else {
                    return Err(format!("{}: invalid conversion specification", fmt[start..].iter().collect::<String>()));
                };
                i += lengths + 1;
                let mut arg = || -> Option<&str> {
                    let a = args.get(*idx).map(|a| a.text.as_str());
                    *idx += 1;
                    a
                };
                let sign_of = |negative: bool| {
                    if negative {
                        "-"
                    } else if flags.contains('+') {
                        "+"
                    } else if flags.contains(' ') {
                        " "
                    } else {
                        ""
                    }
                };
                // a number: its sign or prefix, zeros, digits, zeros again, the exponent, and whether the
                // width may be made up with zeros
                type Number = (String, usize, String, usize, String, bool);
                let whole = |lead: &str, digits: String| -> Number {
                    let digits = if prec == Some(0) && digits == "0" { String::new() } else { digits };
                    let zeros = prec.unwrap_or(1).saturating_sub(digits.len());
                    (lead.to_string(), zeros, digits, 0, String::new(), prec.is_none())
                };
                let (lead, before, body, after, exponent, numeric): Number = match conv {
                    's' | 'q' => {
                        let s = arg().unwrap_or("");
                        let s = if conv == 'q' { shell_quoted(s) } else { s.to_string() };
                        (String::new(), 0, prec.map_or(s.clone(), |p| s.chars().take(p).collect()), 0, String::new(), false)
                    }
                    'b' => {
                        let s = arg().unwrap_or("");
                        let s: String = prec.map_or(s.to_string(), |p| s.chars().take(p).collect());
                        let mut length = Length(0);
                        print_escaped(&s, &mut length);
                        let pad = width.saturating_sub(length.0);
                        out.fill(b' ', if left { 0 } else { pad });
                        if print_escaped(&s, out) {
                            return Ok(true);
                        }
                        out.fill(b' ', if left { pad } else { 0 });
                        continue;
                    }
                    'c' => (
                        String::new(),
                        0,
                        arg().and_then(|s| s.chars().next()).map_or(String::new(), String::from),
                        0,
                        String::new(),
                        false,
                    ),
                    'd' | 'i' => {
                        let v = int_arg(arg(), bad);
                        let v = limited(v, i128::from(i64::MIN), i128::from(i64::MAX), bad);
                        whole(sign_of(v < 0), v.unsigned_abs().to_string())
                    }
                    'u' | 'x' | 'X' | 'o' => {
                        let v = int_arg(arg(), bad);
                        let v = limited(v, -i128::from(u64::MAX), i128::from(u64::MAX), bad) as u64;
                        let digits = match conv {
                            'x' => format!("{v:x}"),
                            'X' => format!("{v:X}"),
                            'o' => format!("{v:o}"),
                            _ => v.to_string(),
                        };
                        let lead = match conv {
                            'x' if flags.contains('#') && v != 0 => "0x",
                            'X' if flags.contains('#') && v != 0 => "0X",
                            'o' if flags.contains('#') && v != 0 => "0",
                            _ => "",
                        };
                        whole(lead, digits)
                    }
                    'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
                        let v = float_arg(arg(), bad);
                        let lead = sign_of(v.is_sign_negative() && !v.is_nan()).to_string();
                        let (p, a) = (prec.unwrap_or(6), v.abs());
                        let more = p.saturating_sub(DECIMALS);
                        if !a.is_finite() {
                            let text = if a.is_nan() { "nan" } else { "inf" };
                            let text = if conv.is_uppercase() { text.to_uppercase() } else { text.to_string() };
                            (lead, 0, text, 0, String::new(), false)
                        } else if matches!(conv, 'f' | 'F') {
                            (lead, 0, format!("{a:.*}", p - more), more, String::new(), true)
                        } else if matches!(conv, 'e' | 'E') {
                            let (digits, exponent) = c_exp(a, p - more, conv == 'E');
                            (lead, 0, digits, more, exponent, true)
                        } else {
                            (lead, 0, c_general(a, p, conv == 'G', flags.contains('#')), 0, String::new(), true)
                        }
                    }
                    _ => return Err(format!("{}: invalid conversion specification", fmt[start..i].iter().collect::<String>())),
                };
                let len = lead.chars().count() + before + body.chars().count() + after + exponent.len();
                let pad = width.saturating_sub(len);
                let zero = flags.contains('0') && numeric && !left;
                out.fill(b' ', if left || zero { 0 } else { pad });
                out.text(&lead);
                out.fill(b'0', before + if zero { pad } else { 0 });
                out.text(&body);
                out.fill(b'0', after);
                out.text(&exponent);
                out.fill(b' ', if left { pad } else { 0 });
            }
            _ => {
                let plain = fmt[i..].iter().take_while(|c| !matches!(c, '\\' | '%')).count();
                out.text(&fmt[i..i + plain].iter().collect::<String>());
                i += plain;
            }
        }
    }
    Ok(false)
}

pub fn printf(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let mut args = split(tail);
    if args.first().is_some_and(|a| a.text == "--") {
        args.remove(0);
    }
    let Some((fmt, rest)) = args.split_first() else {
        return fail(cmd, "missing operand");
    };
    let fmt: Vec<char> = fmt.text.chars().collect();
    let mut out = Out::new();
    let (mut idx, mut bad) = (0, false);
    loop {
        let before = idx;
        // the format is used again for as long as there are arguments left for it
        match format_once(&fmt, rest, &mut idx, &mut out, &mut bad) {
            Err(e) => return out.fail(cmd, &e),
            Ok(true) => break,
            Ok(false) if idx == before && idx < rest.len() => {
                out.flush();
                io::errln(&format!("{cmd}: warning: ignoring excess arguments, starting with '{}'", rest[idx].text));
                break;
            }
            Ok(false) if idx >= rest.len() || out.stop() => break,
            Ok(false) => {}
        }
    }
    i32::from(bad)
}

/// Words from standard input as xargs splits them, each with the number of its line: blanks and line ends
/// separate, quotes group. A backslash is an ordinary character here: paths are full of them. With `whole` a
/// line is one word (`-I`). A line that ends in a blank goes on with the next one.
fn xargs_words(text: &str, whole: bool) -> Result<Vec<(String, usize)>, String> {
    let mut out: Vec<(String, usize)> = Vec::new();
    let mut line = 0;
    let mut goes_on = false;
    for l in text.split_terminator('\n') {
        let l = l.strip_suffix('\r').unwrap_or(l);
        let blank = |c: char| matches!(c, ' ' | '\t' | '\x0b' | '\x0c');
        let before = out.len();
        let mut cur = String::new();
        let mut started = false;
        let mut quote: Option<char> = None;
        for c in l.chars() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => cur.push(c),
                None if c == '"' || c == '\'' => {
                    quote = Some(c);
                    started = true;
                }
                None if blank(c) && !(whole && started) => {
                    if started {
                        out.push((std::mem::take(&mut cur), line));
                        started = false;
                    }
                }
                None => {
                    cur.push(c);
                    started = true;
                }
            }
        }
        if let Some(q) = quote {
            let which = if q == '"' { "double" } else { "single" };
            return Err(format!(
                "unmatched {which} quote in '{l}'; quotes are special to xargs: use -0, or -d \"\\n\" for one name a line"
            ));
        }
        if started {
            out.push((cur, line));
        }
        // a line with nothing on it does not count
        goes_on = !whole && l.ends_with(blank) && (goes_on || out.len() > before);
        if out.len() > before && !goes_on {
            line += 1;
        }
    }
    Ok(out)
}

pub fn xargs(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let (o, mut command) = match leading(
        cmd,
        tail,
        &[
            "n",
            "I",
            "i?",
            "d",
            "L",
            "l?",
            "P",
            "s",
            "E",
            "a",
            "max-args",
            "delimiter",
            "max-lines?",
            "max-procs",
            "max-chars",
            "replace?",
            "arg-file",
        ],
        // -P is taken as it is: the commands run one after another whatever it says
        Some("0 null r no-run-if-empty t verbose p interactive x exit"),
    ) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let number = |names: &[&str], usual: usize| -> Result<Option<usize>, String> {
        match o.last(names) {
            None => Ok(None),
            Some((_, None | Some(""))) => Ok(Some(usual)),
            Some((n, Some(v))) => match v.trim().parse() {
                Ok(k) if k > 0 => Ok(Some(k)),
                _ => Err(format!("invalid number \"{v}\" for -{} option", n[..1].replace('m', "n"))),
            },
        }
    };
    // how the arguments are dealt out: of these the last one given counts
    let way = o.last(&["n", "max-args", "L", "l", "max-lines", "I", "i", "replace"]).map(|(n, v)| (n.to_string(), v.map(str::to_string)));
    let (mut per_run, mut lines, mut replace) = (None, None, None);
    let checked = (|| -> Result<(), String> {
        let (n, l, _) = (
            number(&["n", "max-args"], 1)?,
            number(&["L", "l", "max-lines"], 1)?,
            number(&["P", "max-procs"], 1).or_else(|e| {
                // 0 is as many at once as possible
                if o.val(&["P", "max-procs"]) == Some("0") {
                    Ok(None)
                } else {
                    Err(e)
                }
            })?,
        );
        match &way {
            Some((w, _)) if matches!(w.as_str(), "n" | "max-args") => per_run = n,
            Some((w, _)) if matches!(w.as_str(), "L" | "l" | "max-lines") => lines = l,
            Some((_, v)) => replace = Some(v.clone().filter(|v| !v.is_empty()).unwrap_or("{}".to_string())),
            None => {}
        }
        Ok(())
    })();
    let size = match checked.and_then(|()| number(&["s", "max-chars"], 1)) {
        Ok(s) => s,
        Err(e) => return fail(cmd, &e),
    };
    let data = match text_of(o.val(&["a", "arg-file"]).map(to_windows).as_deref().unwrap_or("-")) {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let text = decode(&data);
    let delimiter = match o.last(&["0", "null", "d", "delimiter"]) {
        Some(("d" | "delimiter", Some(d))) => {
            let d = unescape(d);
            if d.chars().count() != 1 {
                return fail(cmd, "the delimiter must be a single character");
            }
            Some(d)
        }
        Some(_) => Some("\0".to_string()),
        None => None,
    };
    let mut items: Vec<(String, usize)> = match &delimiter {
        Some(d) => {
            let text = if d == "\n" { text.replace("\r\n", "\n") } else { text.into_owned() };
            text.split_terminator(d.as_str()).enumerate().map(|(i, s)| (s.to_string(), i)).collect()
        }
        None => match xargs_words(&text, replace.is_some()) {
            Ok(v) => v,
            Err(e) => return fail(cmd, &e),
        },
    };
    if let Some(end) = o.val(&["E"]).filter(|_| delimiter.is_none()) {
        items.truncate(items.iter().position(|(t, _)| t == end).unwrap_or(items.len()));
    }
    if command.is_empty() {
        command.push(Arg::typed("echo"));
    }
    let ask = o.any(&["p", "interactive"]);
    let verbose = ask || o.any(&["t", "verbose"]);
    let mut worst = 0;
    // false: no more. A command that cannot be run at all will not be the next time either.
    let mut run = |sh: &mut Shell, words: Vec<Arg>| -> bool {
        if verbose {
            let line = words.iter().map(|a| quote(&a.text)).collect::<Vec<_>>().join(" ");
            if !ask {
                io::errln(&line);
            } else if !confirm_at_keyboard(&format!("{line} ?...")) {
                return !interrupted();
            }
        }
        match run_exactly(sh, cmd, &words) {
            Err(code) => {
                worst = code;
                return false;
            }
            Ok(255) => {
                worst = 124;
                fail(cmd, &format!("{}: exited with status 255; aborting", words[0].text));
                return false;
            }
            Ok(0) => {}
            Ok(_) => worst = 123,
        }
        !interrupted() && sh.unwind.is_none()
    };
    if let Some(rep) = &replace {
        for (item, _) in &items {
            if !run(sh, command.iter().map(|a| a.filled(rep, item)).collect()) {
                break;
            }
        }
        return worst;
    }
    if items.is_empty() {
        if !o.any(&["r", "no-run-if-empty"]) {
            run(sh, command);
        }
        return worst;
    }
    // as many arguments at a time as asked for, or as a command line can hold
    let room = room_for(sh, &command).min(size.unwrap_or(usize::MAX));
    // (-s counts each word and what ends it; a command line has quotes around it besides)
    let each = if size.is_some() { 1 } else { 3 };
    let fixed: usize = command.iter().map(|a| a.text.len() + each).sum();
    let mut batch: Vec<Arg> = Vec::new();
    let (mut length, mut first_line) = (fixed, 0);
    for (item, line) in items {
        let full = length + item.len() + each > room;
        if full && (batch.is_empty() || o.any(&["x", "exit"])) {
            return fail(cmd, "argument line too long");
        }
        if !batch.is_empty() && (full || per_run.is_some_and(|n| batch.len() >= n) || lines.is_some_and(|n| line >= first_line + n)) {
            let words = command.iter().cloned().chain(std::mem::take(&mut batch)).collect();
            length = fixed;
            if !run(sh, words) {
                return worst;
            }
        }
        if batch.is_empty() {
            first_line = line;
        }
        length += item.len() + each;
        batch.push(Arg::given(item));
    }
    if !batch.is_empty() {
        run(sh, command.into_iter().chain(batch).collect());
    }
    worst
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The bytes that base64 text stands for, and whether all of it was right. Groups of four, the last of
/// which ends in = when it is short of bytes; another text may follow after that, as in joined files.
fn from_base64(data: &[u8], lenient: bool) -> (Vec<u8>, bool) {
    let mut bytes = Vec::with_capacity(data.len() / 4 * 3);
    let (mut bits, mut have, mut padding, mut good) = (0u32, 0, 0, true);
    for &b in data {
        let v = match b {
            b'\r' | b'\n' => continue,
            b'=' if have + padding >= 2 && have + padding < 4 => {
                padding += 1;
                if have + padding == 4 {
                    // 12 bits of which 8 count, or 18 of which 16 do
                    bits <<= 6 * padding;
                    bytes.extend_from_slice(&bits.to_be_bytes()[1..4 - padding]);
                    (bits, have, padding) = (0, 0, 0);
                }
                continue;
            }
            _ => B64.iter().position(|c| *c == b),
        };
        match v {
            Some(v) if padding == 0 => {
                bits = bits << 6 | v as u32;
                have += 1;
                if have == 4 {
                    bytes.extend_from_slice(&bits.to_be_bytes()[1..]);
                    (bits, have) = (0, 0);
                }
            }
            None if lenient && b != b'=' => {}
            _ => {
                good = false;
                break;
            }
        }
    }
    // a group that stops short still has whole bytes in it
    if have > 1 {
        bits <<= 6 * (4 - have);
        bytes.extend_from_slice(&bits.to_be_bytes()[1..have]);
    }
    (bytes, good && have == 0)
}

pub fn base64(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["w", "wrap"], Numbers::Flags, "d D decode i ignore-garbage");
    let names = inputs(&o.args);
    if let Some(extra) = names.get(1) {
        return fail(cmd, &format!("extra operand '{extra}'"));
    }
    let wrap = match o.val(&["w", "wrap"]).map(|v| (v, v.trim().parse::<usize>())) {
        None => 76,
        Some((_, Ok(n))) => n,
        Some((v, Err(_))) => return fail(cmd, &format!("invalid wrap size: '{v}'")),
    };
    let data = match slurp(&names[0]) {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let mut out = Out::new();
    if o.any(&["d", "D", "decode"]) {
        let (bytes, good) = from_base64(&data, o.any(&["i", "ignore-garbage"]));
        out.bytes(&bytes);
        return if good { 0 } else { out.fail(cmd, "invalid input") };
    }
    let mut text = Vec::with_capacity(data.len() / 3 * 4 + 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            text.push(if k <= chunk.len() { B64[(n >> (18 - 6 * k) & 63) as usize] } else { b'=' });
        }
    }
    if wrap == 0 {
        out.bytes(&text);
    } else {
        for row in text.chunks(wrap) {
            out.bytes(row);
            out.bytes(b"\r\n");
        }
    }
    0
}

/// A number as xxd and hexdump take it: 16, 0x10, 020, or with a k or m after it.
fn offset(s: &str) -> Option<u64> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).ok();
    }
    if s.len() > 1 && s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()) {
        return u64::from_str_radix(&s[1..], 8).ok();
    }
    size(s)
}

/// What of a file -s and -l leave: the bytes, and where in the file they begin.
fn section(data: &[u8], skip: u64, len: u64) -> (&[u8], usize) {
    let from = usize::try_from(skip).unwrap_or(usize::MAX).min(data.len());
    let end = from.saturating_add(usize::try_from(len).unwrap_or(usize::MAX)).min(data.len());
    (&data[from..end], from)
}

fn as_ascii(row: &[u8]) -> String {
    row.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }).collect()
}

pub fn hexdump(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["n", "s"], Numbers::Flags, "C v");
    let mut numbers = [u64::MAX, 0];
    for (k, name) in ["n", "s"].iter().enumerate() {
        if let Some(v) = o.val(&[name]) {
            numbers[k] = match offset(v) {
                Some(n) => n,
                None => return fail(cmd, &format!("invalid number: '{v}'")),
            };
        }
    }
    // the files one after another, as if they were one
    let mut data = Vec::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        match slurp(&name) {
            Ok(d) => data.extend(d),
            Err(e) => r = fail(cmd, &e),
        }
    }
    let (data, skip) = section(&data, numbers[1], numbers[0]);
    let canonical = o.has("C");
    let mut out = Out::new();
    let mut prev: Option<&[u8]> = None;
    let mut starred = false;
    for (k, row) in data.chunks(16).enumerate() {
        if row.len() == 16 && prev == Some(row) && !o.has("v") {
            if !starred {
                out.line("*");
                starred = true;
            }
            continue;
        }
        starred = false;
        prev = Some(row);
        let at = skip + k * 16;
        if canonical {
            let mut hexes = String::new();
            for i in 0..16 {
                hexes.push_str(&row.get(i).map_or("   ".to_string(), |&b| format!("{b:02x} ")));
                if i == 7 {
                    hexes.push(' ');
                }
            }
            out.line(&format!("{at:08x}  {hexes} |{}|", as_ascii(row)));
        } else {
            let words: Vec<String> =
                row.chunks(2).map(|p| format!("{:04x}", p[0] as u16 | (*p.get(1).unwrap_or(&0) as u16) << 8)).collect();
            out.line(&format!("{at:07x} {}", words.join(" ")));
        }
        if out.stop() {
            return r;
        }
    }
    let end = skip + data.len();
    if end > 0 {
        out.line(&if canonical { format!("{end:08x}") } else { format!("{end:07x}") });
    }
    r
}

/// Hexadecimal back to bytes. Each piece with the place it is for, which a plain run of digits has not.
fn from_hex(text: &[u8], plain: bool) -> Vec<(u64, Vec<u8>)> {
    let mut out = Vec::new();
    let mut run = Vec::new();
    for (line, _) in Lines::new(text) {
        let text = decode(line);
        let (place, digits) = if plain {
            (0, text.as_ref())
        } else {
            // the place, the digits, and after two blanks the characters they stand for
            let Some((place, rest)) = text.split_once(':') else { continue };
            let Ok(place) = u64::from_str_radix(place.trim(), 16) else { continue };
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            (place, rest.split_once("  ").map_or(rest, |(h, _)| h))
        };
        let d: Vec<u32> = digits.chars().filter(|c| !c.is_whitespace()).map_while(|c| c.to_digit(16)).collect();
        let bytes = d.as_chunks::<2>().0.iter().map(|p| (p[0] << 4 | p[1]) as u8);
        if plain {
            run.extend(bytes);
        } else {
            out.push((place, bytes.collect()));
        }
    }
    if plain {
        out.push((0, run));
    }
    out
}

pub fn xxd(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // xxd writes its long names with one dash, and takes as little of them as -ps
    let args = split(tail).into_iter().map(|a| {
        let short = match a.text.as_str() {
            "-autoskip" => "-a",
            "-bits" => "-b",
            "-cols" => "-c",
            "-capitalize" => "-C",
            "-groupsize" => "-g",
            "-include" => "-i",
            "-len" => "-l",
            "-name" => "-n",
            "-ps" | "-postscript" | "-plain" => "-p",
            "-revert" => "-r",
            "-seek" | "-skip" => "-s",
            "-upper" | "-uppercase" => "-u",
            _ => return a,
        };
        Arg::typed(short)
    });
    let o = match getopt(args.collect(), &["c", "g", "l", "n", "o", "s"], Numbers::Flags, Some("a b C d e i p r u")) {
        Ok(o) => o,
        Err(e) => return misused(cmd, &e),
    };
    let number = |name: &str, what: &str| match o.val(&[name]) {
        None => Ok(None),
        Some(v) => offset(v).map(Some).ok_or_else(|| fail(cmd, &format!("invalid {what}: '{v}'"))),
    };
    let names = operands(&o.args);
    if let Some(extra) = names.get(2) {
        return fail(cmd, &format!("extra operand '{extra}'"));
    }
    let name = names.first().map_or("-", String::as_str);
    let to_file = names.get(1).filter(|n| *n != "-");
    let (plain, bits, little, include) = (o.has("p"), o.has("b"), o.has("e"), o.has("i"));
    if o.has("r") && (bits || little || include) {
        return fail(cmd, "sorry, cannot revert this type of hexdump");
    }
    // a place before the end of the file, or from its start
    let seek = o.val(&["s"]).unwrap_or("0");
    let from_end = seek.starts_with('-');
    let (Ok(cols), Ok(group), Ok(len), Ok(add)) =
        (number("c", "number of columns"), number("g", "group size"), number("l", "length"), number("o", "offset"))
    else {
        return 1;
    };
    let Some(seek) = offset(seek.trim_start_matches(['-', '+'])) else {
        return fail(cmd, &format!("invalid place to start: '{seek}'"));
    };
    let data = match slurp(name) {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e).max(2),
    };
    let mut out = Out::new();
    if o.has("r") {
        let pieces = from_hex(&data, plain);
        return match to_file {
            None => {
                let mut at = 0u64;
                for (place, bytes) in pieces {
                    let place = place.saturating_add(seek);
                    if place < at {
                        return out.fail(cmd, "sorry, cannot seek backwards").max(5);
                    }
                    // what is between two places is nothing but zeros; there may be more than memory holds
                    while at < place && !out.stop() {
                        let n = (place - at).min(1 << 20);
                        out.fill(0, n as usize);
                        at += n;
                    }
                    out.bytes(&bytes);
                    at += bytes.len() as u64;
                }
                0
            }
            // a file that is there is changed at those places, and only there
            Some(file) => {
                use std::io::{Seek, SeekFrom, Write};
                let written = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(file).and_then(|mut f| {
                    for (place, bytes) in pieces {
                        f.seek(SeekFrom::Start(place.saturating_add(seek)))?;
                        f.write_all(&bytes)?;
                    }
                    Ok(())
                });
                match written {
                    Ok(()) => 0,
                    Err(e) => fail(cmd, &format!("{file}: {}", os_error(e.raw_os_error().unwrap_or(0) as u32))).max(3),
                }
            }
        };
    }
    if from_end && seek > data.len() as u64 {
        return fail(cmd, "sorry, cannot seek that far back").max(4);
    }
    let (data, skip) = section(&data, if from_end { data.len() as u64 - seek } else { seek }, len.unwrap_or(u64::MAX));
    let upper = o.has("u");
    let byte = |b: u8| if upper { format!("{b:02X}") } else { format!("{b:02x}") };
    // more columns than this make no readable line, except of digits only
    let widest = if plain { u64::MAX } else { 256 };
    let usual = if plain {
        30
    } else if include {
        12
    } else if bits {
        6
    } else {
        16
    };
    let cols = match cols {
        Some(0) if plain => data.len().max(1),
        None | Some(0) => usual,
        Some(n) if n <= widest => usize::try_from(n).unwrap_or(usize::MAX),
        Some(_) => return fail(cmd, "invalid number of columns (max. 256)."),
    };
    let mut page = String::new();
    let mut show = |line: &str, out: &mut Out| {
        if to_file.is_some() {
            page.push_str(line);
            page.push_str("\r\n");
        } else {
            out.line(line);
        }
    };
    if plain {
        for row in data.chunks(cols) {
            show(&row.iter().map(|&b| byte(b)).collect::<String>(), &mut out);
        }
    } else if include {
        // the bytes as a C program takes them, with a name for them when there is one
        let titled = o.val(&["n"]).or(Some(name).filter(|n| *n != "-")).map(|n| {
            let t: String = n.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
            let t = if t.starts_with(|c: char| c.is_ascii_digit()) { format!("__{t}") } else { t };
            if o.has("C") {
                t.to_ascii_uppercase()
            } else {
                t
            }
        });
        if let Some(t) = &titled {
            show(&format!("unsigned char {t}[] = {{"), &mut out);
        }
        let rows = data.chunks(cols).count();
        for (k, row) in data.chunks(cols).enumerate() {
            let cells: Vec<String> = row.iter().map(|&b| format!("0{}{}", if upper { 'X' } else { 'x' }, byte(b))).collect();
            show(&format!("  {}{}", cells.join(", "), if k + 1 < rows { "," } else { "" }), &mut out);
        }
        if let Some(t) = &titled {
            show("};", &mut out);
            let length = if o.has("C") { "LEN" } else { "len" };
            show(&format!("unsigned int {t}_{length} = {};", data.len()), &mut out);
        }
    } else {
        let usual = match (little, bits) {
            (true, _) => 4,
            (_, true) => 1,
            _ => 2,
        };
        let group = match group {
            None => usual,
            Some(0) => cols,
            Some(n) => usize::try_from(n).unwrap_or(usize::MAX).min(cols),
        };
        if little && !group.is_power_of_two() {
            return fail(cmd, "number of octets per group must be a power of 2 with -e.");
        }
        let blank = if bits { " ".repeat(8) } else { "  ".to_string() };
        let one = |b: Option<&u8>| b.map_or(blank.clone(), |&b| if bits { format!("{b:08b}") } else { byte(b) });
        let rows = data.chunks(cols).count();
        let mut zeros = 0;
        for (k, row) in data.chunks(cols).enumerate() {
            // -a: lines of nothing but zeros, except the first of them and the last line
            if o.has("a") && row.iter().all(|&b| b == 0) && k + 1 < rows {
                zeros += 1;
                if zeros > 1 {
                    if zeros == 2 {
                        show("*", &mut out);
                    }
                    continue;
                }
            } else {
                zeros = 0;
            }
            let mut line = String::new();
            for start in (0..cols).step_by(group) {
                line.push(' ');
                let cells = (start..(start + group).min(cols)).map(|i| one(row.get(i)));
                if little {
                    // the bytes of a group from the last to the first, as a number of that size reads
                    let mut cells: Vec<String> = (start..start + group).map(|i| one(row.get(i))).collect();
                    cells.reverse();
                    line.extend(cells);
                } else {
                    line.extend(cells);
                }
            }
            let at = ((skip + k * cols) as u64).wrapping_add(add.unwrap_or(0));
            let at = if o.has("d") { format!("{at:08}") } else { format!("{at:08x}") };
            show(&format!("{at}:{line}  {}", as_ascii(row)), &mut out);
            if out.stop() {
                break;
            }
        }
    }
    match to_file.map(|f| replace_file(f, page.as_bytes())) {
        Some(Err(e)) => fail(cmd, &e).max(3),
        _ => 0,
    }
}

/// A file's checksum through the Windows crypto library, as lower-case hexadecimal.
fn checksum(algorithm: &str, name: &str) -> Result<String, String> {
    type Open = unsafe extern "system" fn(*mut HANDLE, *const u16, *const u16, u32) -> i32;
    type Create = unsafe extern "system" fn(HANDLE, *mut HANDLE, *mut u8, u32, *const u8, u32, u32) -> i32;
    type Data = unsafe extern "system" fn(HANDLE, *const u8, u32, u32) -> i32;
    type Finish = unsafe extern "system" fn(HANDLE, *mut u8, u32, u32) -> i32;
    type Destroy = unsafe extern "system" fn(HANDLE) -> i32;
    type Close = unsafe extern "system" fn(HANDLE, u32) -> i32;
    let f = |n: &[u8]| lazy_fn("bcrypt.dll", n);
    let ptrs = [
        f(b"BCryptOpenAlgorithmProvider\0"),
        f(b"BCryptCreateHash\0"),
        f(b"BCryptHashData\0"),
        f(b"BCryptFinishHash\0"),
        f(b"BCryptDestroyHash\0"),
        f(b"BCryptCloseAlgorithmProvider\0"),
    ];
    if ptrs.iter().any(|p| p.is_null()) {
        return Err("the Windows crypto library is not available".to_string());
    }
    let mut src = Source::open(name, false)?;
    unsafe {
        let open = std::mem::transmute::<*const std::ffi::c_void, Open>(ptrs[0]);
        let create = std::mem::transmute::<*const std::ffi::c_void, Create>(ptrs[1]);
        let feed = std::mem::transmute::<*const std::ffi::c_void, Data>(ptrs[2]);
        let finish = std::mem::transmute::<*const std::ffi::c_void, Finish>(ptrs[3]);
        let destroy = std::mem::transmute::<*const std::ffi::c_void, Destroy>(ptrs[4]);
        let close = std::mem::transmute::<*const std::ffi::c_void, Close>(ptrs[5]);
        let (mut alg, mut hash) = (0isize, 0isize);
        if open(&mut alg, w(algorithm).as_ptr(), null(), 0) != 0 {
            return Err(format!("{algorithm} is not available"));
        }
        if create(alg, &mut hash, null_mut(), 0, null(), 0, 0) != 0 {
            close(alg, 0);
            return Err(format!("{algorithm} is not available"));
        }
        let mut status = 0;
        while let Some(chunk) = src.chunk().filter(|_| status == 0) {
            status = feed(hash, chunk.as_ptr(), chunk.len() as u32, 0);
        }
        let len = digest_size(algorithm);
        let mut digest = [0u8; 64];
        if status == 0 {
            status = finish(hash, digest.as_mut_ptr(), len as u32, 0);
        }
        destroy(hash);
        close(alg, 0);
        // a file that could be read only in part has no checksum
        if let Some(e) = src.error() {
            return Err(e);
        }
        if status != 0 || interrupted() {
            return Err(format!("{name}: could not be hashed"));
        }
        Ok(digest[..len].iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// How many bytes a checksum has.
fn digest_size(algorithm: &str) -> usize {
    match algorithm {
        "MD5" => 16,
        "SHA1" => 20,
        "SHA256" => 32,
        _ => 64,
    }
}

/// A line of a list of checksums: `hash  name`, `hash *name`, `\hash  na\\me` where the name was written
/// with escapes, or `MD5 (name) = hash`. None for a line that is none of these for this algorithm.
fn checksum_line(algorithm: &str, line: &str) -> Option<(String, String)> {
    let hash = |h: &str| h.len() == 2 * digest_size(algorithm) && h.bytes().all(|b| b.is_ascii_hexdigit());
    let t = line.trim_start_matches([' ', '\t']);
    if let Some((name, h)) = t.strip_prefix(algorithm).and_then(|r| r.trim_start().strip_prefix('(')).and_then(|r| r.rsplit_once(") = ")) {
        return hash(h).then(|| (h.to_string(), name.to_string()));
    }
    let (escaped, t) = match t.strip_prefix('\\') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (h, name) = t.split_once(' ').filter(|(h, _)| hash(h))?;
    let name = name.strip_prefix([' ', '*']).unwrap_or(name);
    if name.is_empty() {
        return None;
    }
    let name = if escaped { name.replace("\\\\", "\0").replace("\\n", "\n").replace('\0', "\\") } else { name.to_string() };
    Some((h.to_string(), name))
}

pub fn hashsum(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -t: files are read as they are in any case, and so is -b but for the star in front of the name
    let o = options!(cmd, tail, &[], Numbers::Flags, "c check b binary t text q quiet s status w warn strict ignore-missing tag z zero");
    let algorithm = match cmd {
        "md5sum" => "MD5",
        "sha1sum" => "SHA1",
        "sha256sum" => "SHA256",
        _ => "SHA512",
    };
    let check = o.any(&["c", "check"]);
    for (names, for_check) in [
        (&["q", "quiet"][..], true),
        (&["s", "status"], true),
        (&["w", "warn"], true),
        (&["strict"], true),
        (&["ignore-missing"], true),
        (&["tag"], false),
        (&["b", "binary"], false),
        (&["t", "text"], false),
        (&["z", "zero"], false),
    ] {
        if check != for_check && o.any(names) {
            let long = names[names.len() - 1];
            return fail(
                cmd,
                &format!("the --{long} option is meaningful only when {} checksums", if check { "computing" } else { "verifying" }),
            );
        }
    }
    let mut out = Out::new();
    let mut r = 0;
    if check {
        let status = o.any(&["s", "status"]);
        let quiet = status || o.any(&["q", "quiet"]);
        let plural = |n: usize, one: &str, more: &str| format!("WARNING: {n} {}", if n == 1 { one } else { more });
        for list in inputs(&o.args) {
            let data = match text_of(&list) {
                Ok(d) => d,
                Err(e) => {
                    r = out.fail(cmd, &e);
                    continue;
                }
            };
            let (mut good, mut malformed, mut unread, mut wrong, mut matched) = (0, 0, 0, 0, 0);
            for (k, (line, _)) in Lines::new(&data).enumerate() {
                if line.is_empty() || line.starts_with(b"#") {
                    continue;
                }
                let Some((want, name)) = checksum_line(algorithm, &decode(line)) else {
                    malformed += 1;
                    if o.any(&["w", "warn"]) {
                        out.fail(cmd, &format!("{list}: {}: improperly formatted {algorithm} checksum line", k + 1));
                    }
                    continue;
                };
                good += 1;
                let file = to_windows(&name);
                if o.has("ignore-missing") && name != "-" && !exists(&file) {
                    continue;
                }
                match checksum(algorithm, &file) {
                    Ok(got) if got.eq_ignore_ascii_case(&want) => {
                        matched += 1;
                        if !quiet {
                            out.line(&format!("{name}: OK"));
                        }
                    }
                    Ok(_) => {
                        wrong += 1;
                        if !status {
                            out.line(&format!("{name}: FAILED"));
                        }
                    }
                    Err(e) => {
                        unread += 1;
                        out.fail(cmd, &e);
                        if !status {
                            out.line(&format!("{name}: FAILED open or read"));
                        }
                    }
                }
                if out.stop() {
                    return 1;
                }
            }
            if good == 0 {
                r = out.fail(cmd, &format!("{list}: no properly formatted {algorithm} checksum lines found"));
                continue;
            }
            if !status {
                let lines = [
                    (malformed, "line is improperly formatted", "lines are improperly formatted"),
                    (unread, "listed file could not be read", "listed files could not be read"),
                    (wrong, "computed checksum did NOT match", "computed checksums did NOT match"),
                ];
                for (n, one, more) in lines.into_iter().filter(|l| l.0 > 0) {
                    out.fail(cmd, &plural(n, one, more));
                }
            }
            if o.has("ignore-missing") && matched + wrong + unread == 0 {
                r = out.fail(cmd, &format!("{list}: no file was verified"));
            }
            if wrong + unread > 0 || (malformed > 0 && o.has("strict")) {
                r = 1;
            }
        }
        return r;
    }
    let star = if o.last(&["b", "binary", "t", "text"]).is_some_and(|(n, _)| n.starts_with('b')) { '*' } else { ' ' };
    for name in inputs(&o.args) {
        match checksum(algorithm, &name) {
            Ok(hex) => {
                out.text(&if o.has("tag") { format!("{algorithm} ({name}) = {hex}") } else { format!("{hex} {star}{name}") });
                out.bytes(if o.any(&["z", "zero"]) { b"\0" } else { b"\r\n" });
            }
            Err(e) => r = out.fail(cmd, &e),
        }
        if out.stop() {
            break;
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printf_formats() {
        struct Page(Vec<u8>);
        impl Print for Page {
            fn text(&mut self, s: &str) {
                self.0.extend_from_slice(s.as_bytes());
            }
            fn byte(&mut self, b: u8) {
                self.0.push(b);
            }
            fn fill(&mut self, b: u8, n: usize) {
                // more than a test wants to hold is only counted
                let shown = if n > 1000 { format!("<{n}>").into_bytes() } else { vec![b; n] };
                self.0.extend(shown);
            }
        }
        let run_bytes = |fmt: &str, args: &[&str]| -> Vec<u8> {
            let fmt: Vec<char> = fmt.chars().collect();
            let args: Vec<Arg> = args.iter().map(|a| Arg::typed(a)).collect();
            let (mut out, mut idx, mut bad) = (Page(Vec::new()), 0, false);
            loop {
                let before = idx;
                match format_once(&fmt, &args, &mut idx, &mut out, &mut bad) {
                    Err(e) => out.0.extend(e.bytes()),
                    Ok(false) if idx < args.len() && idx > before => continue,
                    Ok(_) => {}
                }
                return out.0;
            }
        };
        let run = |fmt: &str, args: &[&str]| String::from_utf8(run_bytes(fmt, args)).unwrap();
        assert_eq!(run("%s-%d\\n", &["a", "5"]), "a-5\n");
        // a doubled backslash is one backslash, and what follows it is plain text
        assert_eq!(run("a\\tb\\\\n", &[]), "a\tb\\n");
        assert_eq!(run("%5d|%-5d|%05d", &["42", "42", "42"]), "   42|42   |00042");
        assert_eq!(run("%x %X %o %#x", &["255", "255", "8", "255"]), "ff FF 10 0xff");
        assert_eq!(run("%.2f %8.3f %e", &["3.14159", "2.5", "1500"]), "3.14    2.500 1.500000e+03");
        assert_eq!(run("%g %g %g", &["0.0001", "100000", "1e10"]), "0.0001 100000 1e+10");
        assert_eq!(run("%s\\n", &["a", "b"]), "a\nb\n");
        assert_eq!(run("%5s|%-5s|%.2s", &["ab", "ab", "abcdef"]), "   ab|ab   |ab");
        assert_eq!(run("%c%c 100%%", &["xyz", "q"]), "xq 100%");
        assert_eq!(run("%+d % d %d", &["5", "5", "-5"]), "+5  5 -5");
        assert_eq!(run("%b", &["a\\tb"]), "a\tb");
        assert_eq!(run("%d", &["0x10"]), "16");
        assert_eq!(run("\\x41\\101\\u00e9", &[]), "AA\u{e9}");
        // widths and precisions that are past what Rust formats
        assert_eq!(run("%70000d|%-70000s|%070000d", &["1", "a", "-1"]), "<69999>1|a<69999>|-<69998>1");
        assert_eq!(run("%.70000d", &["5"]), "<69999>5");
        let digits = run("%.70000f", &["0.5"]);
        assert!(digits.starts_with("0.5000") && digits.ends_with("<68900>"), "{}", digits.len());
        assert!(run("%.70000e", &["1500"]).ends_with("<68900>e+03"));
        assert_eq!(run("%.70000g", &["0.5"]), "0.5");
        assert_eq!(run("%99999999999999s", &["a"]), "invalid field width: '99999999999999'");
        assert_eq!(run("%.99999999999999f", &["1"]), "invalid precision: '99999999999999'");
        assert_eq!(run("%*d|%*d|%.*f", &["5", "1", "-5", "1", "2", "1.005"]), "    1|1    |1.00");
        // bytes are bytes, and text is text
        assert_eq!(run_bytes("\\xff\\200%b", &["\\0303\\0251"]), b"\xff\x80\xc3\xa9");
        assert_eq!(run("%b|%b", &["a\\cb", "c"]), "a");
        assert_eq!(run("C:\\dir\\w", &[]), "C:\\dir\\w");
        assert_eq!(
            run("%d %u %x", &["99999999999999999999", "18446744073709551615", "-1"]),
            "9223372036854775807 18446744073709551615 ffffffffffffffff"
        );
        assert_eq!(run("%d|%d|%.1f|%d", &["12abc", "x", "1.5z", "'A"]), "12|0|1.5|65");
        assert_eq!(run("%f %E %05.1f %g", &["inf", "nan", "-inf", "-0"]), "inf NAN  -inf -0");
        assert_eq!(run("%.0d|%#o|%#g|%+.3d", &["0", "8", "1", "7"]), "|010|1.00000|+007");
        assert_eq!(run("a%y", &["1"]), "a%y: invalid conversion specification");
        assert_eq!(run("a%", &[]), "a%: invalid conversion specification");
        assert_eq!(run("%q %q %q %q", &["ab", "a b", "", "it's"]), "ab 'a b' '' \"it's\"");
    }

    #[test]
    fn base64_is_strict() {
        let good = |s: &str| from_base64(s.as_bytes(), false);
        assert_eq!(good("YWJj\r\nZA=="), (b"abcd".to_vec(), true));
        assert_eq!(good("YWI="), (b"ab".to_vec(), true));
        // texts one after another
        assert_eq!(good("YQ==\nYg=="), (b"ab".to_vec(), true));
        // cut short, wrong characters, something after the end
        assert_eq!(good("YWJjZA"), (b"abcd".to_vec(), false));
        assert_eq!(good("YWJjZ"), (b"abc".to_vec(), false));
        assert_eq!(good("YWJj*"), (b"abc".to_vec(), false));
        assert_eq!(good("YQ=b"), (b"a".to_vec(), false));
        assert!(!good("=").1);
        assert!(!good("YQ=").1);
        assert_eq!(from_base64(b"Y W*Jj", true), (b"abc".to_vec(), true));
    }

    #[test]
    fn hexadecimal_back() {
        let lines = b"00000003: 6162 63  abc\n00000010: 0a 0b  ..\nnot a line\n";
        assert_eq!(from_hex(lines, false), [(3, b"abc".to_vec()), (16, b"\x0a\x0b".to_vec())]);
        assert_eq!(from_hex(b"61 62\n6\n63", true), [(0, b"abc".to_vec())]);
        assert_eq!(
            [offset("0x10"), offset("020"), offset("1k"), offset("0"), offset("x")],
            [Some(16), Some(16), Some(1024), Some(0), None]
        );
        assert_eq!(section(b"abcdef", 2, 3), (&b"cde"[..], 2));
        assert_eq!(section(b"abc", u64::MAX, u64::MAX), (&b""[..], 3));
    }

    #[test]
    fn lists_of_checksums() {
        let h = "900150983cd24fb0d6963f7d28e17f72";
        let line = |s: &str| checksum_line("MD5", s).map(|x| x.1);
        assert_eq!(line(&format!("{h}  a b")).as_deref(), Some("a b"));
        assert_eq!(line(&format!("{h} *x")).as_deref(), Some("x"));
        assert_eq!(line(&format!("\\{h}  a\\\\b")).as_deref(), Some("a\\b"));
        assert_eq!(line(&format!("MD5 (a (1)) = {h}")).as_deref(), Some("a (1)"));
        for bad in [format!("{h}0  a"), h.to_string(), format!("{h}  "), format!("SHA1 (a) = {h}"), "text".to_string()] {
            assert_eq!(line(&bad), None, "{bad}");
        }
    }

    #[test]
    fn seq_formats() {
        let one = |f: &str| one_number(&f.chars().collect::<Vec<_>>());
        assert!(one("%05.2f%%").is_ok() && one("a%gb").is_ok());
        assert!(one("%d").is_err() && one("a").is_err() && one("%f%f").is_err() && one("%5").is_err());
    }

    #[test]
    fn sort_keys() {
        assert_eq!(number(b"  -12.5abc", false), -12.5);
        assert_eq!(number(b"x", false), 0.0);
        assert_eq!(number(b"1e3", false), 1.0);
        assert_eq!(number(b"1e3", true), 1000.0);
        assert_eq!(number(b"2.5E-1x", true), 0.25);
        assert_eq!(number(b"7e", true), 7.0);
        assert_eq!(number(b"+5", false), 0.0);
        assert!(human_number(b"1023M") < human_number(b"1G") && human_number(b"-2K") < human_number(b"-1K"));
        assert!(human_number(b"0K") < human_number(b"0.5") && human_number(b"900") < human_number(b"1K"));
        assert_eq!((month(b" march 3"), month(b"DEC"), month(b"x"), month(b"maybe")), (3.0, 12.0, 0.0, 5.0));
        // numbers that are one and the same to a floating-point number
        assert_eq!(exact_cmp(b"9007199254740993", b"9007199254740992"), Ordering::Greater);
        assert_eq!(exact_cmp(b"-9007199254740993", b"-9007199254740992"), Ordering::Less);
        assert_eq!(exact_cmp(b" 007.50", b"7.5x"), Ordering::Equal);
        assert_eq!(exact_cmp(b"-0", b"0.0"), Ordering::Equal);
        let general = [&b"abc"[..], b"nan", b"-inf", b"-1e300", b"7e", b"1e3", b"+inf"].map(general_number);
        assert!(general.windows(2).all(|w| w[0].total_cmp(&w[1]) == Ordering::Less));
        assert_eq!(version_cmp(b"file2", b"file10"), Ordering::Less);
        assert_eq!(version_cmp(b"a1.02", b"a1.2"), Ordering::Equal);
        assert_eq!(version_cmp(b"a", b"ab"), Ordering::Less);
        let k = parse_key("2,2n", &KeyOpts::default()).unwrap();
        assert!(k.o.numeric && k.f1 == 2 && k.f2 == 2);
        assert_eq!(key_of(b"a b c", &k, None), b" b");
        assert_eq!(key_of(b"a:b:c", &k, Some(b":")), b"b");
        let k = parse_key("2", &KeyOpts::default()).unwrap();
        assert_eq!(key_of(b"a:b:c", &k, Some(b":")), b"b:c");
        for bad in ["0", "1,0", "1.0", "1x", "a", "1,2q", ""] {
            assert!(parse_key(bad, &KeyOpts::default()).is_none(), "{bad}");
        }
        // blanks count as characters of a field, unless -b says they do not
        let k = parse_key("2.2", &KeyOpts::default()).unwrap();
        assert_eq!(key_of(b"a  bc", &k, None), b" bc");
        let k = parse_key("2.2b", &KeyOpts::default()).unwrap();
        assert_eq!(key_of(b"a  bc", &k, None), b"c");
        let k = parse_key("1.18446744073709551615,2.18446744073709551615", &KeyOpts::default()).unwrap();
        assert_eq!(key_of(b"a b", &k, None), b"");
        let d = KeyOpts { dictionary: true, ..Default::default() };
        assert_eq!((d.filter(b"a-b c"), d.filter(b"ab c")), (Some(b"ab c".to_vec()), None));
    }

    #[test]
    fn sets_and_ranges() {
        let set = |s: &str| tr_set(s, false).unwrap().chars;
        assert_eq!(set("a-e"), ['a', 'b', 'c', 'd', 'e']);
        assert_eq!(set("\\n\\t"), ['\n', '\t']);
        assert_eq!(set("[:digit:]").len(), 10);
        assert_eq!(set("a-"), ['a', '-']);
        assert_eq!(set("[=a=]b"), ['a', 'b']);
        let bytes = tr_set("\\200-\\377", false).unwrap();
        assert!(bytes.chars.len() == 128 && !bytes.wide && tr_set("\u{e9}", false).unwrap().wide);
        assert_eq!(tr_set("x[a*3][b*]y", true).unwrap().chars, ['x', 'a', 'a', 'a', 'y']);
        assert_eq!(tr_set("x[b*]y", true).unwrap().filler, Some((1, 'b')));
        assert_eq!(set("[a*3]"), ['[', 'a', '*', '3', ']']);
        assert!(tr_set("z-a", false).is_err() && tr_set("[:no:]", false).is_err() && tr_set("[a*x]", true).is_err());
        assert_eq!(ranges("1,3-5,7-"), Some(vec![(1, 1), (3, 5), (7, usize::MAX)]));
        assert_eq!(ranges("-3"), Some(vec![(1, 3)]));
        assert_eq!(ranges("5,1-2,2-3,4"), Some(vec![(1, 3), (4, 4), (5, 5)]));
        for bad in ["0", "", "-", "3-1", "1,,2", "x", "1-+2"] {
            assert_eq!(ranges(bad), None, "{bad}");
        }
        assert_eq!(other_than(&[(2, 3), (5, usize::MAX)]), [(1, 1), (4, 4)]);
        assert_eq!(other_than(&[(1, 1), (3, 3)]), [(2, 2), (4, usize::MAX)]);
        let words = |text: &str, whole: bool| -> Vec<(String, usize)> { xargs_words(text, whole).unwrap() };
        let at = |list: &[(&str, usize)]| -> Vec<(String, usize)> { list.iter().map(|(t, n)| (t.to_string(), *n)).collect() };
        assert_eq!(words("a \"b c\" 'd e'\r\nC:\\x\\y", false), at(&[("a", 0), ("b c", 0), ("d e", 0), ("C:\\x\\y", 1)]));
        // a blank at the end of a line joins the next to it; empty lines do not count
        assert_eq!(words("a \nb\n\n\nc", false), at(&[("a", 0), ("b", 0), ("c", 1)]));
        assert_eq!(words("  a b \n\nc d", true), at(&[("a b ", 0), ("c d", 1)]));
        // a no-break space is part of a name
        assert_eq!(words("a\u{a0}b \"\"", false), at(&[("a\u{a0}b", 0), ("", 0)]));
        assert!(xargs_words("it's", false).is_err());
        assert_eq!(line_ends(b"a\nbc\nd", b'\n'), [2, 5, 6]);
    }
}
