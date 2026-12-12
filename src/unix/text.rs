//! The text filters: cat, head, tail, wc, sort, uniq, cut, tr, tee, nl, tac, rev, seq, yes, printf, xargs,
//! base64, xxd and the checksums.

use super::*;
use std::cmp::Ordering;

pub fn cat(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let all = o.any(&["A", "show-all"]);
    let (number, nonblank, squeeze) = (o.any(&["n", "number"]), o.any(&["b", "number-nonblank"]), o.any(&["s", "squeeze-blank"]));
    let (ends, tabs) = (all || o.any(&["E", "show-ends"]), all || o.any(&["T", "show-tabs"]));
    let plain = !(number || nonblank || squeeze || ends || tabs);
    let mut out = Out::new();
    let (mut r, mut n, mut blank) = (0, 0u64, false);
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
            continue;
        }
        while let Some(l) = src.line() {
            let empty = l.body.is_empty();
            if squeeze && empty && blank {
                continue;
            }
            blank = empty;
            if (number && !nonblank) || (nonblank && !empty) {
                n += 1;
                out.text(&format!("{n:6}\t"));
            }
            if tabs {
                for piece in l.body.split_inclusive(|&b| b == b'\t') {
                    match piece.strip_suffix(b"\t") {
                        Some(p) => {
                            out.bytes(p);
                            out.bytes(b"^I");
                        }
                        None => out.bytes(piece),
                    }
                }
            } else {
                out.bytes(l.body);
            }
            if ends {
                out.bytes(b"$");
            }
            out.bytes(l.eol);
            if src.idle() {
                out.flush();
            }
            if out.stop() {
                return r;
            }
        }
    }
    r
}

/// Where each line of `data` ends: just past its line feed, or at the end of the data.
fn line_ends(data: &[u8]) -> Vec<usize> {
    let mut v: Vec<usize> = data.iter().enumerate().filter(|(_, &b)| b == b'\n').map(|(i, _)| i + 1).collect();
    if data.last().is_some_and(|&b| b != b'\n') {
        v.push(data.len());
    }
    v
}

/// `-n` and `-c` of head and tail: (counting bytes, the sign typed, the number).
fn count_option(cmd: &str, o: &Opts) -> Result<(bool, Option<char>, usize), i32> {
    let by_bytes = o.val(&["c", "bytes"]);
    let spec = by_bytes.or(o.val(&["n", "lines"])).unwrap_or("10").trim();
    let sign = spec.chars().next().filter(|c| matches!(c, '+' | '-'));
    match size(spec.trim_start_matches(['-', '+'])) {
        Some(n) => Ok((by_bytes.is_some(), sign, n as usize)),
        None => Err(fail(cmd, &format!("invalid number of {}: '{spec}'", if by_bytes.is_some() { "bytes" } else { "lines" }))),
    }
}

fn header(out: &mut Out, first: &mut bool, name: &str) {
    out.text(&format!("{}==> {} <==\r\n", if *first { "" } else { "\r\n" }, if name == "-" { "standard input" } else { name }));
    *first = false;
}

pub fn head(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["n", "c", "lines", "bytes"], Numbers::Count);
    let (by_bytes, sign, count) = match count_option(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let files = inputs(&o.args);
    let headers = (files.len() > 1 || o.any(&["v", "verbose"])) && !o.any(&["q", "quiet", "silent"]);
    let mut out = Out::new();
    let (mut r, mut first) = (0, true);
    for name in &files {
        let mut src = source!(out, cmd, name, out.console, r);
        if headers {
            header(&mut out, &mut first, name);
        }
        if sign == Some('-') {
            // all but the last `count`
            let data = src.rest();
            let end = if by_bytes {
                data.len().saturating_sub(count)
            } else {
                let ends = line_ends(&data);
                if count >= ends.len() {
                    0
                } else {
                    ends[ends.len() - count - 1]
                }
            };
            out.bytes(&data[..end]);
        } else if by_bytes {
            let mut left = count;
            while left > 0 {
                let Some(c) = src.chunk() else { break };
                let take = c.len().min(left);
                out.bytes(&c[..take]);
                left -= take;
            }
        } else {
            for _ in 0..count {
                let Some(l) = src.line() else { break };
                out.bytes(l.body);
                out.bytes(l.eol);
                if src.idle() {
                    out.flush();
                }
                if out.stop() {
                    break;
                }
            }
        }
    }
    r
}

fn read_at(h: HANDLE, pos: i64, buf: &mut [u8]) -> usize {
    let mut n = 0u32;
    unsafe {
        SetFilePointerEx(h, pos, null_mut(), 0);
        ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut());
    }
    n as usize
}

fn size_of(h: HANDLE) -> i64 {
    let mut s = 0i64;
    unsafe { GetFileSizeEx(h, &mut s) };
    s
}

/// Where the last `lines` lines of a file begin, found from its end without reading the rest.
fn tail_start(h: HANDLE, size: i64, lines: usize) -> i64 {
    if lines == 0 {
        return size;
    }
    let mut buf = vec![0u8; 65536];
    let (mut pos, mut need) = (size, lines);
    while pos > 0 {
        let len = pos.min(buf.len() as i64);
        pos -= len;
        let got = read_at(h, pos, &mut buf[..len as usize]);
        for i in (0..got).rev() {
            // the line feed that ends the file ends its last line: it is not a boundary
            if buf[i] == b'\n' && pos + i as i64 != size - 1 {
                need -= 1;
                if need == 0 {
                    return pos + i as i64 + 1;
                }
            }
        }
    }
    0
}

/// Where line `skip` + 1 begins.
fn line_start(h: HANDLE, size: i64, skip: usize) -> i64 {
    let mut buf = vec![0u8; 65536];
    let (mut pos, mut left) = (0i64, skip);
    while left > 0 && pos < size {
        let got = read_at(h, pos, &mut buf);
        if got == 0 {
            break;
        }
        for (i, &b) in buf[..got].iter().enumerate() {
            if b == b'\n' {
                left -= 1;
                if left == 0 {
                    return pos + i as i64 + 1;
                }
            }
        }
        pos += got as i64;
    }
    if left == 0 {
        pos
    } else {
        size
    }
}

fn copy_range(h: HANDLE, mut pos: i64, end: i64, out: &mut Out) {
    let mut buf = vec![0u8; 65536];
    while pos < end && !out.stop() {
        let want = (end - pos).min(buf.len() as i64) as usize;
        let got = read_at(h, pos, &mut buf[..want]);
        if got == 0 {
            break;
        }
        out.bytes(&buf[..got]);
        pos += got as i64;
    }
}

pub fn tail(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["n", "c", "lines", "bytes", "s", "sleep-interval", "pid"], Numbers::Count);
    let (by_bytes, sign, count) = match count_option(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let from_start = sign == Some('+');
    let follow = o.any(&["f", "F", "follow"]);
    let files = inputs(&o.args);
    let headers = (files.len() > 1 || o.any(&["v", "verbose"])) && !o.any(&["q", "quiet", "silent"]);
    let mut out = Out::new();
    let (mut r, mut first) = (0, true);
    let mut watched: Vec<(String, HANDLE, i64)> = Vec::new();
    for name in &files {
        if name == "-" {
            let data = match Source::open("-", out.console) {
                Ok(s) => s.rest(),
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
                let ends = line_ends(&data);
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
        let h = unsafe {
            CreateFileW(w(name).as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), OPEN_EXISTING, 0, 0)
        };
        if h == INVALID_HANDLE_VALUE {
            r = out.fail(cmd, &format!("cannot open '{name}' for reading: {}", os_error(last_error())));
            continue;
        }
        if headers {
            header(&mut out, &mut first, name);
        }
        let size = size_of(h);
        let n = count as i64;
        let start = match (by_bytes, from_start) {
            (true, true) => (n - 1).clamp(0, size),
            (true, false) => size - n.min(size),
            (false, true) => line_start(h, size, count.saturating_sub(1)),
            (false, false) => tail_start(h, size, count),
        };
        copy_range(h, start, size, &mut out);
        if follow {
            watched.push((name.clone(), h, size));
        } else {
            unsafe { CloseHandle(h) };
        }
    }
    if watched.is_empty() {
        return r;
    }
    // -f: show what is added to the files, until Ctrl+C
    let mut last = watched.len() - 1;
    loop {
        for (k, (name, h, pos)) in watched.iter_mut().enumerate() {
            let size = size_of(*h);
            if size < *pos {
                out.fail(cmd, &format!("{name}: file truncated"));
                *pos = 0;
            }
            if size > *pos {
                if headers && k != last {
                    out.text(&format!("\r\n==> {name} <==\r\n"));
                    last = k;
                }
                copy_range(*h, *pos, size, &mut out);
                *pos = size;
            }
        }
        out.flush();
        if out.broken || !nap(250) {
            break;
        }
    }
    for (_, h, _) in watched {
        unsafe { CloseHandle(h) };
    }
    r
}

pub fn wc(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    // lines, words, characters, bytes, longest line
    let mut show =
        [o.any(&["l", "lines"]), o.any(&["w", "words"]), o.any(&["m", "chars"]), o.any(&["c", "bytes"]), o.any(&["L", "max-line-length"])];
    if !show.contains(&true) {
        show = [true, true, false, true, false];
    }
    let named = operands(&o.args);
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
    if files.len() > 1 {
        rows.push((total, "total".to_string()));
    }
    let columns = show.iter().filter(|&&s| s).count();
    let width = if files.len() == 1 && columns == 1 { 1 } else { regular.to_string().len().max(min_width) };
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
    version: bool,
    fold: bool,
    reverse: bool,
    blanks: bool,
    /// text is put in the order of the user's language, not of its bytes
    locale: bool,
}

impl KeyOpts {
    fn set(&mut self, letters: &str) {
        for c in letters.chars() {
            match c {
                'n' => self.numeric = true,
                'g' => (self.numeric, self.general) = (true, true),
                'h' => self.human = true,
                'V' => self.version = true,
                'f' => self.fold = true,
                'r' => self.reverse = true,
                'b' => self.blanks = true,
                _ => {}
            }
        }
    }
}

/// `-k 2,3`: from field 2 to the end of field 3. A zero end means the end of the line.
struct Key {
    f1: usize,
    c1: usize,
    f2: usize,
    c2: usize,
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
    if f1 == 0 {
        return None;
    }
    let letters = l1 + &l2;
    let mut o = KeyOpts::default();
    if letters.is_empty() {
        o = global.clone();
    } else {
        o.set(&letters);
    }
    o.locale = global.locale;
    Some(Key { f1, c1, f2, c2, o })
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
    let skip = |(mut s, e): (usize, usize)| {
        if k.o.blanks || sep.is_none() && k.c1 > 0 {
            while s < e && blank(line[s]) {
                s += 1;
            }
        }
        s
    };
    let start = f.get(k.f1 - 1).map_or(line.len(), |&r| (skip(r) + k.c1.saturating_sub(1)).min(line.len()));
    let end = if k.f2 == 0 {
        line.len()
    } else {
        f.get(k.f2 - 1).map_or(line.len(), |&r| if k.c2 == 0 { r.1 } else { (skip(r) + k.c2).min(line.len()) })
    };
    &line[start.min(end)..end]
}

/// The number a field starts with; zero when it starts with none.
fn number(s: &[u8], exponent: bool) -> f64 {
    let s = &s[s.iter().position(|&b| !blank(b)).unwrap_or(s.len())..];
    let mut end = 0;
    let mut dot = false;
    for (i, &b) in s.iter().enumerate() {
        match b {
            b'-' | b'+' if i == 0 => {}
            b'0'..=b'9' => {}
            b'.' if !dot => dot = true,
            _ => break,
        }
        end = i + 1;
    }
    if exponent && end > 0 && matches!(s.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(s.get(end + 1), Some(b'-' | b'+')));
        let digits = s[end + 1 + sign..].iter().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 {
            end += 1 + sign + digits;
        }
    }
    std::str::from_utf8(&s[..end]).ok().and_then(|t| t.parse().ok()).unwrap_or(0.0)
}

/// 2K, 1.5M: a number and its size letter.
fn human_number(s: &[u8]) -> f64 {
    let t = &s[s.iter().position(|&b| !blank(b)).unwrap_or(s.len())..];
    let digits = t.iter().take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+')).count();
    let rank = match t.get(digits).map(u8::to_ascii_uppercase) {
        Some(b'K') => 1,
        Some(b'M') => 2,
        Some(b'G') => 3,
        Some(b'T') => 4,
        Some(b'P') => 5,
        _ => 0,
    };
    number(t, false) * 1024f64.powi(rank)
}

/// file2 before file10: runs of digits compare as numbers.
fn version_cmp(a: &[u8], b: &[u8]) -> Ordering {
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
    let ord = if o.numeric {
        number(a, o.general).partial_cmp(&number(b, o.general)).unwrap_or(Ordering::Equal)
    } else if o.human {
        human_number(a).partial_cmp(&human_number(b)).unwrap_or(Ordering::Equal)
    } else if o.version {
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
    let o = options!(cmd, tail, &["k", "t", "o", "key", "field-separator", "output", "S", "T", "parallel"], Numbers::Flags);
    let mut global = KeyOpts::default();
    for (letter, long) in [
        ("n", "numeric-sort"),
        ("g", "general-numeric-sort"),
        ("h", "human-numeric-sort"),
        ("V", "version-sort"),
        ("f", "ignore-case"),
        ("r", "reverse"),
        ("b", "ignore-leading-blanks"),
    ] {
        if o.any(&[letter, long]) {
            global.set(letter);
        }
    }
    global.locale = !c_locale();
    let mut keys = Vec::new();
    for spec in o.vals(&["k", "key"]) {
        match parse_key(spec, &global) {
            Some(k) => keys.push(k),
            None => return fail(cmd, &format!("invalid key: '{spec}'")) + 1,
        }
    }
    let sep: Option<Vec<u8>> = o.val(&["t", "field-separator"]).map(|s| if s == "\\t" { vec![b'\t'] } else { s.as_bytes().to_vec() });
    if sep.as_ref().is_some_and(|s| s.is_empty()) {
        return fail(cmd, "empty tab") + 1;
    }
    let sep = sep.as_deref();
    let (unique, stable) = (o.any(&["u", "unique"]), o.any(&["s", "stable"]));
    let mut data: Vec<Vec<u8>> = Vec::new();
    for name in inputs(&o.args) {
        match text_of(&name) {
            Ok(d) => data.push(d),
            Err(e) => return fail(cmd, &e) + 1,
        }
    }
    let eol = data.iter().find(|d| !d.is_empty()).map_or(&b"\r\n"[..], |d| eol_of(d));
    let recs: Vec<(&[u8], &[u8])> = data.iter().flat_map(|d| Lines::new(d)).collect();
    // What each key is in each line is worked out once, not at every comparison: where it lies, and the
    // number it stands for when it is compared as one.
    let nk = keys.len().max(1);
    let opts_of = |k: usize| if keys.is_empty() { &global } else { &keys[k].o };
    let mut cache: Vec<(&[u8], f64)> = Vec::with_capacity(recs.len() * nk);
    for (line, _) in &recs {
        for k in 0..nk {
            let text = if keys.is_empty() { *line } else { key_of(line, &keys[k], sep) };
            let o = opts_of(k);
            let value = if o.numeric {
                number(text, o.general)
            } else if o.human {
                human_number(text)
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
    let worded = |o: &KeyOpts| o.locale && !(o.numeric || o.human || o.version);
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
            } else if o.numeric || o.human {
                let ord = a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal);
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
    if o.any(&["c", "check"]) {
        for n in 1..recs.len() {
            let ord = full(n - 1, n);
            if ord == Ordering::Greater || (unique && ord == Ordering::Equal) {
                return fail(cmd, &format!("-:{}: disorder: {}", n + 1, decode(recs[n].0)));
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
    match to_file.map(|f| write_file(&f, &sink)) {
        Some(Err(e)) => fail(cmd, &e) + 1,
        _ => 0,
    }
}

pub fn uniq(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["f", "s", "w", "skip-fields", "skip-chars", "check-chars"], Numbers::Flags);
    let (count, dups, uniques, icase) =
        (o.any(&["c", "count"]), o.any(&["d", "repeated"]), o.any(&["u", "unique"]), o.any(&["i", "ignore-case"]));
    let nums = (o.num(&["f", "skip-fields"]), o.num(&["s", "skip-chars"]), o.num(&["w", "check-chars"]));
    let (Ok(skip_fields), Ok(skip_chars), Ok(width)) = nums else {
        return fail(cmd, "invalid number");
    };
    let key = |line: &[u8]| -> Vec<u8> {
        let mut i = 0;
        for _ in 0..skip_fields.unwrap_or(0) {
            while i < line.len() && blank(line[i]) {
                i += 1;
            }
            while i < line.len() && !blank(line[i]) {
                i += 1;
            }
        }
        i = (i + skip_chars.unwrap_or(0)).min(line.len());
        let end = width.map_or(line.len(), |w| (i + w).min(line.len()));
        if icase {
            line[i..end].to_ascii_lowercase()
        } else {
            line[i..end].to_vec()
        }
    };
    let files = operands(&o.args);
    let mut out = Out::new();
    let mut src = match Source::open(files.first().map_or("-", |f| f.as_str()), true) {
        Ok(s) => s,
        Err(e) => return fail(cmd, &e),
    };
    let to_file = files.get(1);
    let mut sink: Vec<u8> = Vec::new();
    // the line being counted: (its text and ending, its key, how often it has come)
    let mut held: Option<(Vec<u8>, Vec<u8>, u64)> = None;
    let mut emit = |held: &Option<(Vec<u8>, Vec<u8>, u64)>, out: &mut Out| {
        let Some((text, _, n)) = held else { return };
        if (dups && *n < 2) || (uniques && *n > 1) {
            return;
        }
        let prefix = if count { format!("{n:7} ") } else { String::new() };
        if to_file.is_some() {
            sink.extend_from_slice(prefix.as_bytes());
            sink.extend_from_slice(text);
        } else {
            out.text(&prefix);
            out.bytes(text);
        }
    };
    while let Some(l) = src.line() {
        let k = key(l.body);
        match &mut held {
            Some((_, hk, n)) if *hk == k => *n += 1,
            _ => {
                emit(&held, &mut out);
                held = Some(([l.body, l.end].concat(), k, 1));
            }
        }
        if src.idle() {
            out.flush();
        }
        if out.stop() {
            return 0;
        }
    }
    emit(&held, &mut out);
    match to_file.map(|f| write_file(f, &sink)) {
        Some(Err(e)) => fail(cmd, &e),
        _ => 0,
    }
}

/// `1,3-5,7-` as inclusive ranges counted from one.
fn ranges(list: &str) -> Option<Vec<(usize, usize)>> {
    let mut v = Vec::new();
    for part in list.split(',') {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => {
                (if a.is_empty() { 1 } else { a.trim().parse().ok()? }, if b.is_empty() { usize::MAX } else { b.trim().parse().ok()? })
            }
            None => {
                let n = part.trim().parse().ok()?;
                (n, n)
            }
        };
        if a == 0 || b < a {
            return None;
        }
        v.push((a, b));
    }
    Some(v)
}

pub fn cut(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["f", "d", "c", "b", "fields", "delimiter", "characters", "bytes", "output-delimiter"], Numbers::Flags);
    let (by_fields, by_chars, by_bytes) = (o.val(&["f", "fields"]), o.val(&["c", "characters"]), o.val(&["b", "bytes"]));
    let Some(list) = by_fields.or(by_chars).or(by_bytes) else {
        return fail(cmd, "you must specify a list of bytes, characters, or fields");
    };
    let Some(wanted) = ranges(list) else {
        return fail(cmd, &format!("invalid field or position list: '{list}'"));
    };
    let complement = o.has("complement");
    let picked = |n: usize| wanted.iter().any(|&(a, b)| a <= n && n <= b) != complement;
    let delim = match o.val(&["d", "delimiter"]) {
        None => "\t".to_string(),
        Some(d) if d.chars().count() == 1 => d.to_string(),
        Some("\\t") => "\t".to_string(),
        Some(_) => return fail(cmd, "the delimiter must be a single character"),
    };
    let glue = o.val(&["output-delimiter"]).map(str::to_string);
    let only_delimited = o.any(&["s", "only-delimited"]);
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, true, r);
        while let Some(l) = src.line() {
            if by_bytes.is_some() {
                let kept: Vec<u8> = l.body.iter().enumerate().filter(|(i, _)| picked(i + 1)).map(|(_, &b)| b).collect();
                out.bytes(&kept);
            } else {
                let text = decode(l.body);
                let kept: String = if by_chars.is_some() {
                    text.chars().enumerate().filter(|(i, _)| picked(i + 1)).map(|(_, c)| c).collect()
                } else if !text.contains(delim.as_str()) {
                    if only_delimited {
                        continue;
                    }
                    text.to_string()
                } else {
                    let parts: Vec<&str> = text.split(delim.as_str()).enumerate().filter(|(i, _)| picked(i + 1)).map(|(_, f)| f).collect();
                    parts.join(glue.as_deref().unwrap_or(&delim))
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

/// A set of characters as tr takes it: `a-z`, `[:digit:]`, `\n`.
fn tr_set(spec: &str) -> Vec<char> {
    let c: Vec<char> = spec.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '[' && c.get(i + 1) == Some(&':') {
            if let Some(end) = (i + 2..c.len().saturating_sub(1)).find(|&k| c[k] == ':' && c[k + 1] == ']') {
                let name: String = c[i + 2..end].iter().collect();
                let test: Option<fn(&char) -> bool> = match name.as_str() {
                    "alpha" => Some(char::is_ascii_alphabetic),
                    "digit" => Some(char::is_ascii_digit),
                    "alnum" => Some(char::is_ascii_alphanumeric),
                    "upper" => Some(char::is_ascii_uppercase),
                    "lower" => Some(char::is_ascii_lowercase),
                    "space" => Some(|c| matches!(c, ' ' | '\t'..='\r')),
                    "blank" => Some(|c| matches!(c, ' ' | '\t')),
                    "punct" => Some(char::is_ascii_punctuation),
                    "xdigit" => Some(char::is_ascii_hexdigit),
                    "cntrl" => Some(char::is_ascii_control),
                    "print" => Some(|c| matches!(c, ' '..='~')),
                    "graph" => Some(char::is_ascii_graphic),
                    _ => None,
                };
                if let Some(test) = test {
                    out.extend((0u8..128).map(char::from).filter(test));
                    i = end + 2;
                    continue;
                }
            }
        }
        let mut lo = c[i];
        i += 1;
        if lo == '\\' && i < c.len() {
            let (ch, used) = escape(&c[i..]);
            lo = ch;
            i += used;
        }
        if i + 1 < c.len() && c[i] == '-' {
            let mut hi = c[i + 1];
            let mut next = i + 2;
            if hi == '\\' && next < c.len() {
                let (ch, used) = escape(&c[next..]);
                hi = ch;
                next += used;
            }
            if hi >= lo {
                out.extend(lo..=hi);
                i = next;
                continue;
            }
        }
        out.push(lo);
    }
    out
}

pub fn tr(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let (delete, squeeze, complement) = (o.any(&["d", "delete"]), o.any(&["s", "squeeze-repeats"]), o.any(&["c", "C", "complement"]));
    let sets: Vec<Vec<char>> = o.args.iter().map(|a| tr_set(&a.text)).collect();
    let needed = if delete == squeeze { 2 } else { 1 };
    if sets.is_empty() {
        return fail(cmd, "missing operand");
    }
    if sets.len() < needed {
        return fail(cmd, &format!("missing operand after '{}'", o.args[0].text));
    }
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
        if set2.is_empty() {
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
    let bytewise = sets.iter().flatten().all(char::is_ascii);
    if bytewise {
        // exactly as GNU tr works: a byte at a time
        let table: Vec<(Option<char>, bool)> = (0u8..=255).map(|b| act(char::from(b))).collect();
        let mut src = match Source::open("-", false) {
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
        return 0;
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
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let append = o.any(&["a", "append"]);
    let mut r = 0;
    let mut files = Vec::new();
    for name in operands(&o.args) {
        match create(&name, append) {
            Ok(h) => files.push(h),
            Err(e) => r = fail(cmd, &e),
        }
    }
    let mut out = Out::new();
    if let Ok(mut src) = Source::open("-", false) {
        while let Some(chunk) = src.chunk() {
            out.bytes(chunk);
            for &h in &files {
                io::write_bytes(h, chunk);
            }
            out.flush();
            if interrupted() {
                break;
            }
        }
    }
    for h in files {
        unsafe { CloseHandle(h) };
    }
    r
}

pub fn nl(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(
        cmd,
        tail,
        &["b", "w", "s", "v", "body-numbering", "number-width", "number-separator", "starting-line-number", "n", "i"],
        Numbers::Flags
    );
    let all = o.val(&["b", "body-numbering"]) == Some("a");
    let (Ok(width), Ok(start)) = (o.num(&["w", "number-width"]), o.num(&["v", "starting-line-number"])) else {
        return fail(cmd, "invalid number");
    };
    let width = width.unwrap_or(6);
    let sep = unescape(o.val(&["s", "number-separator"]).unwrap_or("\t"));
    let step = o.val(&["i"]).and_then(|v| v.parse::<u64>().ok()).unwrap_or(1);
    let mut n = start.unwrap_or(1) as u64;
    let mut out = Out::new();
    let mut r = 0;
    for name in inputs(&o.args) {
        let mut src = source!(out, cmd, &name, true, r);
        while let Some(l) = src.line() {
            if all || !l.body.is_empty() {
                out.text(&format!("{n:>width$}{sep}"));
                n += step;
            } else {
                out.text(&" ".repeat(width + sep.chars().count()));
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
    }
    r
}

pub fn tac(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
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
        let lines: Vec<(&[u8], &[u8])> = Lines::new(&data).collect();
        for (line, eol) in lines.into_iter().rev() {
            out.bytes(line);
            out.bytes(eol);
            if out.stop() {
                return r;
            }
        }
    }
    r
}

pub fn rev(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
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
    }
    r
}

pub fn seq(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "separator", "f", "format"], Numbers::Operands);
    let words = o.texts();
    let nums: Option<Vec<f64>> = words.iter().map(|t| t.parse::<f64>().ok().filter(|v| v.is_finite())).collect();
    let (first, step, last) = match nums.as_deref() {
        Some([l]) => (1.0, 1.0, *l),
        Some([f, l]) => (*f, 1.0, *l),
        Some([f, s, l]) => (*f, *s, *l),
        _ => return fail(cmd, "usage: seq [first [step]] last"),
    };
    if step == 0.0 {
        return fail(cmd, &format!("invalid Zero increment value: '{}'", words[1]));
    }
    let decimals = |t: &String| t.split_once('.').map_or(0, |(_, d)| d.len());
    let prec = words[..words.len() - 1].iter().map(decimals).max().unwrap_or(0);
    let show = |v: f64| format!("{v:.prec$}");
    let width = if o.any(&["w", "equal-width"]) { show(first).len().max(show(last).len()) } else { 0 };
    let sep = o.val(&["s", "separator"]).map_or("\r\n".to_string(), unescape);
    let mut out = Out::new();
    let mut k = 0u64;
    loop {
        let v = first + k as f64 * step;
        let slack = step.abs() * 1e-9;
        if (step > 0.0 && v > last + slack) || (step < 0.0 && v < last - slack) {
            break;
        }
        let mut text = show(v);
        if text.len() < width {
            // zeros go after the sign
            let at = usize::from(text.starts_with('-'));
            text.insert_str(at, &"0".repeat(width - text.len()));
        }
        if k > 0 {
            out.text(&sep);
        }
        out.text(&text);
        k += 1;
        if out.stop() {
            return 0;
        }
    }
    if k > 0 {
        out.text("\r\n");
    }
    0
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

/// `%e` as C prints it: 1.500000e+03.
fn c_exp(v: f64, prec: usize, upper: bool) -> String {
    let s = format!("{v:.prec$e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    format!("{m}{}{}{:02}", if upper { 'E' } else { 'e' }, if e < 0 { '-' } else { '+' }, e.abs())
}

/// `%g`: the shorter of %f and %e, without trailing zeros.
fn c_general(v: f64, prec: usize, upper: bool) -> String {
    let p = prec.max(1);
    if v == 0.0 {
        return "0".to_string();
    }
    let probe = format!("{:.*e}", p - 1, v);
    let exp: i32 = probe.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0);
    let strip = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if exp < -4 || exp >= p as i32 {
        let s = c_exp(v, p - 1, upper);
        let at = s.find(['e', 'E']).unwrap_or(s.len());
        format!("{}{}", strip(&s[..at]), &s[at..])
    } else {
        strip(&format!("{:.*}", (p as i32 - 1 - exp).max(0) as usize, v))
    }
}

/// A printf argument as a whole number: decimal, 0x hex, 0 octal, or 'c for a character's code.
fn int_arg(s: Option<&str>, bad: &mut bool) -> i64 {
    let Some(s) = s else { return 0 };
    let t = s.trim();
    if let Some(c) = t.strip_prefix(['\'', '"']) {
        return c.chars().next().map_or(0, |c| c as i64);
    }
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let v = if let Some(h) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()
    } else if body.len() > 1 && body.starts_with('0') {
        i64::from_str_radix(&body[1..], 8).ok()
    } else {
        body.parse::<i64>().ok()
    };
    match v {
        Some(v) => {
            if neg {
                -v
            } else {
                v
            }
        }
        None => {
            io::errln(&format!("printf: '{s}': expected a numeric value"));
            *bad = true;
            0
        }
    }
}

/// One pass over a printf format. Returns true when `\c` said to stop.
fn format_once(fmt: &[char], args: &[Arg], idx: &mut usize, out: &mut String, bad: &mut bool) -> bool {
    let mut i = 0;
    while i < fmt.len() {
        match fmt[i] {
            '\\' => {
                if fmt.get(i + 1) == Some(&'c') {
                    return true;
                }
                let (ch, used) = escape(&fmt[i + 1..]);
                out.push(ch);
                i += 1 + used;
            }
            '%' if fmt.get(i + 1) == Some(&'%') => {
                out.push('%');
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
                let take = |i: &mut usize, idx: &mut usize| -> Option<usize> {
                    if fmt.get(*i) == Some(&'*') {
                        *i += 1;
                        let v = args.get(*idx).and_then(|a| a.text.trim().parse().ok());
                        *idx += 1;
                        return v;
                    }
                    let n = fmt[*i..].iter().take_while(|c| c.is_ascii_digit()).count();
                    let v = fmt[*i..*i + n].iter().collect::<String>().parse().ok();
                    *i += n;
                    v
                };
                let width = take(&mut i, idx).unwrap_or(0);
                let mut prec = None;
                if fmt.get(i) == Some(&'.') {
                    i += 1;
                    prec = Some(take(&mut i, idx).unwrap_or(0));
                }
                // length letters mean nothing here
                while matches!(fmt.get(i), Some('l' | 'h' | 'z' | 'j' | 'q')) {
                    i += 1;
                }
                let Some(&conv) = fmt.get(i) else {
                    out.extend(&fmt[start..]);
                    break;
                };
                i += 1;
                let mut arg = || -> Option<&str> {
                    let a = args.get(*idx).map(|a| a.text.as_str());
                    *idx += 1;
                    a
                };
                let (left, zero) = (flags.contains('-'), flags.contains('0'));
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
                // (sign or prefix, the rest, whether zeros may pad it)
                let (lead, body, numeric): (String, String, bool) = match conv {
                    's' | 'b' => {
                        let s = arg().unwrap_or("");
                        let s = if conv == 'b' { unescape(s) } else { s.to_string() };
                        (String::new(), prec.map_or(s.clone(), |p| s.chars().take(p).collect()), false)
                    }
                    'c' => (String::new(), arg().and_then(|s| s.chars().next()).map_or(String::new(), |c| c.to_string()), false),
                    'd' | 'i' => {
                        let v = int_arg(arg(), bad);
                        let digits = v.unsigned_abs().to_string();
                        (sign_of(v < 0).to_string(), format!("{digits:0>w$}", w = prec.unwrap_or(1)), prec.is_none())
                    }
                    'u' | 'x' | 'X' | 'o' => {
                        let v = int_arg(arg(), bad) as u64;
                        let digits = match conv {
                            'x' => format!("{v:x}"),
                            'X' => format!("{v:X}"),
                            'o' => format!("{v:o}"),
                            _ => v.to_string(),
                        };
                        let lead = match conv {
                            'x' if flags.contains('#') && v != 0 => "0x",
                            'X' if flags.contains('#') && v != 0 => "0X",
                            'o' if flags.contains('#') => "0",
                            _ => "",
                        };
                        (lead.to_string(), format!("{digits:0>w$}", w = prec.unwrap_or(1)), prec.is_none())
                    }
                    'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
                        let text = arg().unwrap_or("0");
                        let v: f64 = text.trim().parse().unwrap_or_else(|_| {
                            io::errln(&format!("printf: '{text}': expected a numeric value"));
                            *bad = true;
                            0.0
                        });
                        let p = prec.unwrap_or(6);
                        let a = v.abs();
                        let body = match conv {
                            'f' | 'F' => format!("{a:.p$}"),
                            'e' | 'E' => c_exp(a, p, conv == 'E'),
                            _ => c_general(a, p, conv == 'G'),
                        };
                        (sign_of(v.is_sign_negative() && v != 0.0).to_string(), body, true)
                    }
                    other => {
                        out.extend(&fmt[start..i - 1]);
                        out.push(other);
                        continue;
                    }
                };
                let len = lead.chars().count() + body.chars().count();
                let pad = width.saturating_sub(len);
                if left {
                    out.push_str(&lead);
                    out.push_str(&body);
                    out.push_str(&" ".repeat(pad));
                } else if zero && numeric {
                    out.push_str(&lead);
                    out.push_str(&"0".repeat(pad));
                    out.push_str(&body);
                } else {
                    out.push_str(&" ".repeat(pad));
                    out.push_str(&lead);
                    out.push_str(&body);
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    false
}

pub fn printf(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let args = split(tail);
    let Some((fmt, rest)) = args.split_first() else {
        return fail(cmd, "missing operand");
    };
    let fmt: Vec<char> = fmt.text.chars().collect();
    let mut text = String::new();
    let (mut idx, mut bad) = (0, false);
    loop {
        let before = idx;
        // the format is used again for as long as there are arguments left for it
        if format_once(&fmt, rest, &mut idx, &mut text, &mut bad) || idx >= rest.len() || idx == before {
            break;
        }
    }
    Out::new().text(&text);
    i32::from(bad)
}

/// Words from standard input as xargs splits them: blanks and line ends separate, quotes group. A
/// backslash is an ordinary character here: paths are full of them.
fn xargs_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            None => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

pub fn xargs(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let (o, mut command) =
        match leading(cmd, tail, &["n", "I", "d", "L", "P", "s", "E", "max-args", "delimiter", "max-lines", "max-procs", "replace"]) {
            Ok(v) => v,
            Err(code) => return code,
        };
    let data = match text_of("-") {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let text = decode(&data);
    let replace = o.val(&["I", "replace"]).map(str::to_string);
    let per_line = replace.is_some() || o.val(&["L", "max-lines"]).is_some();
    let items: Vec<String> = if o.any(&["0", "null"]) {
        text.split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
    } else if let Some(d) = o.val(&["d", "delimiter"]) {
        let d = unescape(d);
        let mut v: Vec<String> = text.split(d.as_str()).map(|s| s.trim_end_matches('\r').to_string()).collect();
        if v.last().is_some_and(|s| s.is_empty()) {
            v.pop();
        }
        v
    } else if per_line {
        text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
    } else {
        xargs_words(&text)
    };
    if command.is_empty() {
        command.push(Arg { text: "echo".to_string(), quoted: false });
    }
    let Ok(per) = o.num(&["n", "max-args"]) else {
        return fail(cmd, "invalid number for -n");
    };
    let verbose = o.any(&["t", "verbose"]);
    let mut worst = 0;
    let mut run = |sh: &mut Shell, words: Vec<Arg>| -> bool {
        if verbose {
            io::errln(&words.iter().map(|a| quote(&a.text)).collect::<Vec<_>>().join(" "));
        }
        if run_words(sh, &words) != 0 {
            worst = 123;
        }
        !interrupted()
    };
    if let Some(rep) = &replace {
        for item in &items {
            let words = command.iter().map(|a| Arg { text: a.text.replace(rep.as_str(), item), quoted: a.quoted }).collect();
            if !run(sh, words) {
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
    let fixed: usize = command.iter().map(|a| a.text.len() + 3).sum();
    let mut batch: Vec<Arg> = Vec::new();
    let mut length = fixed;
    for item in items {
        if !batch.is_empty() && (per.is_some_and(|n| batch.len() >= n.max(1)) || length + item.len() + 3 > 7800) {
            let words = command.iter().cloned().chain(std::mem::take(&mut batch)).collect();
            length = fixed;
            if !run(sh, words) {
                return worst;
            }
        }
        length += item.len() + 3;
        batch.push(Arg { text: item, quoted: false });
    }
    if !batch.is_empty() {
        run(sh, command.into_iter().chain(batch).collect());
    }
    worst
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["w", "wrap"], Numbers::Flags);
    let name = inputs(&o.args).remove(0);
    let data = match slurp(&name) {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let mut out = Out::new();
    if o.any(&["d", "D", "decode"]) {
        let lenient = o.any(&["i", "ignore-garbage"]);
        let mut bits = 0u32;
        let mut have = 0;
        let mut bytes = Vec::with_capacity(data.len() / 4 * 3);
        for &b in &data {
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
                _ if lenient => continue,
                _ => {
                    out.bytes(&bytes);
                    return out.fail(cmd, "invalid input");
                }
            };
            bits = bits << 6 | v as u32;
            have += 6;
            if have >= 8 {
                have -= 8;
                bytes.push((bits >> have) as u8);
            }
        }
        out.bytes(&bytes);
        return 0;
    }
    let Ok(wrap) = o.num(&["w", "wrap"]) else {
        return fail(cmd, "invalid wrap size");
    };
    let wrap = wrap.unwrap_or(76);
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

pub fn xxd(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["l", "len", "s", "seek", "c", "cols", "g", "groupsize", "n"], Numbers::Flags);
    let name = inputs(&o.args).remove(0);
    let mut data = match slurp(&name) {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let mut out = Out::new();
    let hex = |s: &str| -> Option<usize> {
        match s.strip_prefix("0x") {
            Some(h) => usize::from_str_radix(h, 16).ok(),
            None => size(s).map(|v| v as usize),
        }
    };
    if o.any(&["r", "revert"]) {
        // hexadecimal back to bytes: a plain run of digits, or the lines this command prints
        let plain = o.any(&["p", "ps", "plain"]);
        let mut bytes = Vec::new();
        for (line, _) in Lines::new(&data) {
            let text = decode(line);
            let digits = if plain {
                text.as_ref()
            } else {
                let after = text.split_once(':').map_or("", |(_, r)| r);
                after.split_once("  ").map_or(after, |(h, _)| h)
            };
            let d: Vec<u8> = digits.bytes().filter(u8::is_ascii_hexdigit).collect();
            for pair in d.chunks_exact(2) {
                bytes.push(u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("0"), 16).unwrap_or(0));
            }
        }
        out.bytes(&bytes);
        return 0;
    }
    let skip = o.val(&["s", "seek"]).and_then(hex).unwrap_or(0).min(data.len());
    let len = o.val(&["l", "len", "n"]).and_then(hex).unwrap_or(usize::MAX);
    data.drain(..skip);
    data.truncate(len);
    let upper = o.has("u");
    let byte = |b: u8| if upper { format!("{b:02X}") } else { format!("{b:02x}") };
    let ascii = |row: &[u8]| -> String { row.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }).collect() };
    if cmd == "hexdump" {
        let canonical = o.has("C");
        let mut prev: Option<&[u8]> = None;
        let mut starred = false;
        for (k, row) in data.chunks(16).enumerate() {
            if row.len() == 16 && prev == Some(row) {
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
                out.line(&format!("{at:08x}  {hexes} |{}|", ascii(row)));
            } else {
                let words: Vec<String> =
                    row.chunks(2).map(|p| format!("{:04x}", p[0] as u16 | (*p.get(1).unwrap_or(&0) as u16) << 8)).collect();
                out.line(&format!("{at:07x} {}", words.join(" ")));
            }
            if out.stop() {
                return 0;
            }
        }
        let end = skip + data.len();
        out.line(&if canonical { format!("{end:08x}") } else { format!("{end:07x}") });
        return 0;
    }
    if o.any(&["p", "ps", "plain"]) {
        let cols = o.val(&["c", "cols"]).and_then(hex).unwrap_or(30).max(1);
        for row in data.chunks(cols) {
            out.line(&row.iter().map(|&b| byte(b)).collect::<String>());
        }
        return 0;
    }
    let cols = o.val(&["c", "cols"]).and_then(hex).unwrap_or(16).max(1);
    let group = o.val(&["g", "groupsize"]).and_then(hex).unwrap_or(2);
    for (k, row) in data.chunks(cols).enumerate() {
        let mut hexes = String::new();
        for i in 0..cols {
            if group > 0 && i % group == 0 {
                hexes.push(' ');
            }
            hexes.push_str(&row.get(i).map_or("  ".to_string(), |&b| byte(b)));
        }
        out.line(&format!("{:08x}:{hexes}  {}", skip + k * cols, ascii(row)));
        if out.stop() {
            break;
        }
    }
    0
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
        let (open, create, feed, finish, destroy, close): (Open, Create, Data, Finish, Destroy, Close) = (
            std::mem::transmute(ptrs[0]),
            std::mem::transmute(ptrs[1]),
            std::mem::transmute(ptrs[2]),
            std::mem::transmute(ptrs[3]),
            std::mem::transmute(ptrs[4]),
            std::mem::transmute(ptrs[5]),
        );
        let (mut alg, mut hash) = (0isize, 0isize);
        if open(&mut alg, w(algorithm).as_ptr(), null(), 0) != 0 {
            return Err(format!("{algorithm} is not available"));
        }
        if create(alg, &mut hash, null_mut(), 0, null(), 0, 0) != 0 {
            close(alg, 0);
            return Err(format!("{algorithm} is not available"));
        }
        while let Some(chunk) = src.chunk() {
            feed(hash, chunk.as_ptr(), chunk.len() as u32, 0);
        }
        let len = match algorithm {
            "MD5" => 16,
            "SHA1" => 20,
            "SHA256" => 32,
            _ => 64,
        };
        let mut digest = [0u8; 64];
        let status = finish(hash, digest.as_mut_ptr(), len as u32, 0);
        destroy(hash);
        close(alg, 0);
        if status != 0 {
            return Err(format!("{name}: could not be hashed"));
        }
        Ok(digest[..len].iter().map(|b| format!("{b:02x}")).collect())
    }
}

pub fn hashsum(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let algorithm = match cmd {
        "md5sum" => "MD5",
        "sha1sum" => "SHA1",
        "sha256sum" => "SHA256",
        _ => "SHA512",
    };
    let mut out = Out::new();
    let mut r = 0;
    if o.any(&["c", "check"]) {
        let mut wrong = 0;
        for list in inputs(&o.args) {
            let data = match text_of(&list) {
                Ok(d) => d,
                Err(e) => {
                    r = out.fail(cmd, &e);
                    continue;
                }
            };
            for (line, _) in Lines::new(&data) {
                let text = decode(line);
                let Some((want, name)) = text.split_once(' ') else { continue };
                let name = name.trim_start_matches([' ', '*']);
                match checksum(algorithm, &to_windows(name)) {
                    Ok(got) if got.eq_ignore_ascii_case(want.trim()) => out.line(&format!("{name}: OK")),
                    Ok(_) => {
                        out.line(&format!("{name}: FAILED"));
                        wrong += 1;
                    }
                    Err(e) => {
                        out.fail(cmd, &e);
                        out.line(&format!("{name}: FAILED open or read"));
                        wrong += 1;
                    }
                }
            }
        }
        if wrong > 0 {
            r = out.fail(cmd, &format!("WARNING: {wrong} computed checksum{} did NOT match", if wrong == 1 { "" } else { "s" }));
        }
        return r;
    }
    for name in inputs(&o.args) {
        match checksum(algorithm, &name) {
            Ok(hex) => out.line(&format!("{hex}  {name}")),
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
        let run = |fmt: &str, args: &[&str]| -> String {
            let fmt: Vec<char> = fmt.chars().collect();
            let args: Vec<Arg> = args.iter().map(|a| Arg { text: a.to_string(), quoted: false }).collect();
            let (mut out, mut idx, mut bad) = (String::new(), 0, false);
            loop {
                let before = idx;
                if format_once(&fmt, &args, &mut idx, &mut out, &mut bad) || idx >= args.len() || idx == before {
                    break;
                }
            }
            out
        };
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
    }

    #[test]
    fn sort_keys() {
        assert_eq!(number(b"  -12.5abc", false), -12.5);
        assert_eq!(number(b"x", false), 0.0);
        assert_eq!(number(b"1e3", false), 1.0);
        assert_eq!(number(b"1e3", true), 1000.0);
        assert_eq!(number(b"2.5E-1x", true), 0.25);
        assert_eq!(number(b"7e", true), 7.0);
        assert_eq!(human_number(b"2K"), 2048.0);
        assert_eq!(version_cmp(b"file2", b"file10"), Ordering::Less);
        assert_eq!(version_cmp(b"a1.02", b"a1.2"), Ordering::Equal);
        assert_eq!(version_cmp(b"a", b"ab"), Ordering::Less);
        let k = parse_key("2,2n", &KeyOpts::default()).unwrap();
        assert!(k.o.numeric && k.f1 == 2 && k.f2 == 2);
        assert_eq!(key_of(b"a b c", &k, None), b" b");
        assert_eq!(key_of(b"a:b:c", &k, Some(b":")), b"b");
        let k = parse_key("2", &KeyOpts::default()).unwrap();
        assert_eq!(key_of(b"a:b:c", &k, Some(b":")), b"b:c");
        assert!(parse_key("0", &KeyOpts::default()).is_none());
    }

    #[test]
    fn sets_and_ranges() {
        assert_eq!(tr_set("a-e"), ['a', 'b', 'c', 'd', 'e']);
        assert_eq!(tr_set("\\n\\t"), ['\n', '\t']);
        assert_eq!(tr_set("[:digit:]").len(), 10);
        assert_eq!(tr_set("a-"), ['a', '-']);
        assert_eq!(ranges("1,3-5,7-"), Some(vec![(1, 1), (3, 5), (7, usize::MAX)]));
        assert_eq!(ranges("-3"), Some(vec![(1, 3)]));
        assert_eq!(ranges("0"), None);
        assert_eq!(xargs_words("a \"b c\" 'd e'\r\nC:\\x\\y"), ["a", "b c", "d e", "C:\\x\\y"]);
        assert_eq!(line_ends(b"a\nbc\nd"), [2, 5, 6]);
    }
}
