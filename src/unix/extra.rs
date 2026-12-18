//! cmp, comm and paste: files side by side.

use super::{count_usize, cut_eol, eol_of, fail, inputs, operands, opts, slurp, text, text_of, Lines, Numbers, Out};
use crate::shell::Shell;
use std::cmp::Ordering;

/// A byte as `cmp -b` shows it.
fn shown_byte(b: u8) -> String {
    let (meta, c) = if b >= 0x80 { ("M-", b - 0x80) } else { ("", b) };
    match c {
        0..=0x1F => format!("{meta}^{}", char::from(c + 64)),
        0x7F => format!("{meta}^?"),
        _ => format!("{meta}{}", char::from(c)),
    }
}

pub fn cmp(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["n", "bytes", "i", "ignore-initial"], Numbers::Flags, "s quiet silent l verbose b print-bytes");
    const TROUBLE: i32 = 2;
    let words = o.texts();
    if !(1..=4).contains(&words.len()) {
        return fail(cmd, "usage: cmp [-s] [-l] [-b] [-n bytes] [-i skip[:skip2]] file1 [file2 [skip1 [skip2]]]").max(TROUBLE);
    }
    // the last two are no files but how much of each is to be left out
    let files = operands(&o.args[..o.args.len().min(2)]);
    let (a_name, b_name) = match files.as_slice() {
        [a] => (a.clone(), "-".to_string()),
        [a, b] => (a.clone(), b.clone()),
        _ => return fail(cmd, "two files can be compared, not more").max(TROUBLE),
    };
    let number = |v: &str| count_usize(v).ok_or_else(|| fail(cmd, &format!("invalid number '{v}'")).max(TROUBLE));
    let skips = match o.val(&["i", "ignore-initial"]) {
        Some(v) => v.split_once(':').unwrap_or((v, v)),
        None => ("0", "0"),
    };
    let skips = (number(words.get(2).map_or(skips.0, String::as_str)), number(words.get(3).map_or(skips.1, String::as_str)));
    let limit = o.val(&["n", "bytes"]).map_or(Ok(usize::MAX), number);
    let (Ok(skip_a), Ok(skip_b), Ok(limit)) = (skips.0, skips.1, limit) else { return TROUBLE };
    let (quiet, list, bytes) = (o.any(&["s", "quiet", "silent"]), o.any(&["l", "verbose"]), o.any(&["b", "print-bytes"]));
    let read = |name: &str| slurp(name).map_err(|e| fail(cmd, &e).max(TROUBLE));
    let (mut a, mut b) = match (read(&a_name), read(&b_name)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(code), _) | (_, Err(code)) => return code,
    };
    a.drain(..skip_a.min(a.len()));
    b.drain(..skip_b.min(b.len()));
    a.truncate(limit);
    b.truncate(limit);
    let common = a.len().min(b.len());
    let mut out = Out::new();
    let mut differ = false;
    if list {
        // every byte that differs: where, and the two values in octal
        let width = common.to_string().len().max(1);
        for k in (0..common).filter(|&k| a[k] != b[k]) {
            differ = true;
            if quiet || out.stop() {
                break;
            }
            let (x, y) = (a[k], b[k]);
            if bytes {
                out.line(&format!("{:>width$} {x:>3o} {:<4} {y:>3o} {}", k + 1, shown_byte(x), shown_byte(y)));
            } else {
                out.line(&format!("{:>width$} {x:>3o} {y:>3o}", k + 1));
            }
        }
    } else if let Some(k) = (0..common).find(|&k| a[k] != b[k]) {
        if !quiet {
            let line = a[..k].iter().filter(|&&c| c == b'\n').count() + 1;
            let what =
                if bytes { format!(" is {:>3o} {} {:>3o} {}", a[k], shown_byte(a[k]), b[k], shown_byte(b[k])) } else { String::new() };
            out.line(&format!("{a_name} {b_name} differ: byte {}, line {line}{what}", k + 1));
        }
        return 1;
    }
    if a.len() != b.len() {
        if !quiet {
            let (short, data) = if a.len() < b.len() { (&a_name, &a) } else { (&b_name, &b) };
            let lines = data.iter().filter(|&&c| c == b'\n').count();
            let whole = data.is_empty() || data.ends_with(b"\n");
            let place = if whole { format!("line {lines}") } else { format!("in line {}", lines + 1) };
            let after = if data.is_empty() { String::new() } else { format!(" after byte {}, {place}", data.len()) };
            out.fail(cmd, &format!("EOF on {short}{after}"));
        }
        return 1;
    }
    i32::from(differ)
}

pub fn comm(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["output-delimiter"], Numbers::Flags, "1 2 3 total z zero-terminated check-order nocheck-order");
    let files = operands(&o.args);
    let [a_name, b_name] = files.as_slice() else {
        return fail(cmd, "usage: comm [-1] [-2] [-3] [--total] file1 file2 (both sorted)");
    };
    let read = |name: &str| text_of(name).map_err(|e| fail(cmd, &e));
    let (a, b) = match (read(a_name), read(b_name)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(code), _) | (_, Err(code)) => return code,
    };
    let show = [!o.has("1"), !o.has("2"), !o.has("3")];
    let tab = match o.val(&["output-delimiter"]) {
        None => b"\t".to_vec(),
        Some("") => b"\0".to_vec(),
        Some(t) => t.as_bytes().to_vec(),
    };
    let zero = o.any(&["z", "zero-terminated"]);
    let eol = if zero { b"\0" } else { eol_of(if a.is_empty() { &b } else { &a }) };
    let (mut la, mut lb) = (Lines::zero(&a, zero).peekable(), Lines::zero(&b, zero).peekable());
    let mut out = Out::new();
    let mut totals = [0u64; 3];
    let mut put = |column: usize, line: &[u8], out: &mut Out| {
        totals[column] += 1;
        if !show[column] {
            return;
        }
        // one separator for each column to the left that is being shown
        for _ in 0..show[..column].iter().filter(|s| **s).count() {
            out.bytes(&tab);
        }
        out.bytes(line);
        out.bytes(eol);
    };
    // the order that sort puts lines in
    let order = text::line_order();
    // Files that are not sorted still go through, and are complained about at the end; unless every line was
    // in both, where it made no difference.
    let (mut last_a, mut last_b): (Option<&[u8]>, Option<&[u8]>) = (None, None);
    let mut unsorted = [false, false];
    let mut unpaired = o.has("check-order");
    loop {
        if out.stop() {
            break;
        }
        if let (Some(prev), Some(now)) = (last_a, la.peek()) {
            unsorted[0] |= order(now.0, prev) == Ordering::Less;
        }
        if let (Some(prev), Some(now)) = (last_b, lb.peek()) {
            unsorted[1] |= order(now.0, prev) == Ordering::Less;
        }
        if o.has("check-order") && unsorted != [false, false] {
            break;
        }
        last_a = la.peek().map(|l| l.0);
        last_b = lb.peek().map(|l| l.0);
        let next = match (la.peek(), lb.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(x), Some(y)) => order(x.0, y.0),
        };
        unpaired |= next != Ordering::Equal;
        match next {
            Ordering::Less => put(0, la.next().unwrap().0, &mut out),
            Ordering::Greater => put(1, lb.next().unwrap().0, &mut out),
            Ordering::Equal => {
                put(2, la.next().unwrap().0, &mut out);
                lb.next();
            }
        }
    }
    let bad = unsorted != [false, false] && unpaired && !o.has("nocheck-order");
    if bad {
        for k in (0..2).filter(|&k| unsorted[k]) {
            out.fail(cmd, &format!("file {} is not in sorted order", k + 1));
        }
        if o.has("check-order") {
            return 1;
        }
    }
    if o.has("total") {
        let tab = tab.as_slice();
        let cells = totals.map(|n| n.to_string().into_bytes());
        out.bytes(&[&cells[0][..], &cells[1], &cells[2], b"total"].join(tab));
        out.bytes(eol);
    }
    if bad {
        return out.fail(cmd, "input is not in sorted order");
    }
    0
}

/// The separators paste goes round: `\t`, `\n`, `\\`, and `\0` for none.
fn delimiters(list: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut c = list.chars();
    while let Some(ch) = c.next() {
        if ch != '\\' {
            out.push(ch.to_string().into_bytes());
            continue;
        }
        out.push(match c.next() {
            Some('t') => b"\t".to_vec(),
            Some('n') => b"\n".to_vec(),
            Some('r') => b"\r".to_vec(),
            Some('0') => Vec::new(),
            Some(other) => other.to_string().into_bytes(),
            None => b"\\".to_vec(),
        });
    }
    if out.is_empty() {
        out.push(Vec::new());
    }
    out
}

pub fn paste(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "delimiters"], Numbers::Flags, "s serial z zero-terminated");
    let zero = o.any(&["z", "zero-terminated"]);
    let names = inputs(&o.args);
    let delims = delimiters(o.val(&["d", "delimiters"]).unwrap_or("\t"));
    // each file once; standard input named several times is one stream, a line to each in turn
    let mut data: Vec<(String, Vec<u8>)> = Vec::new();
    for name in &names {
        if name != "-" || !data.iter().any(|d| d.0 == "-") {
            match text_of(name) {
                Ok(d) => data.push((name.clone(), d)),
                Err(e) => return fail(cmd, &e),
            }
        }
    }
    let eol = if zero { b"\0" } else { eol_of(data.iter().map(|d| &d.1[..]).find(|d| !d.is_empty()).unwrap_or(b"")) };
    let mut streams: Vec<Lines> = data.iter().map(|d| Lines::zero(&d.1, zero)).collect();
    // which stream each column reads: its own, except that every "-" reads the one standard input
    let mut which: Vec<usize> = Vec::with_capacity(names.len());
    let (mut next, mut input) = (0, None);
    for name in &names {
        if name == "-" {
            if let Some(k) = input {
                which.push(k);
                continue;
            }
            input = Some(next);
        }
        which.push(next);
        next += 1;
    }
    let mut out = Out::new();
    if o.any(&["s", "serial"]) {
        for &k in &which {
            for (n, (line, _)) in streams[k].by_ref().enumerate() {
                if n > 0 {
                    out.bytes(&delims[(n - 1) % delims.len()]);
                }
                out.bytes(line);
            }
            out.bytes(eol);
        }
        return 0;
    }
    loop {
        if out.stop() {
            break;
        }
        let row: Vec<Option<&[u8]>> = which.iter().map(|&k| streams[k].next().map(|l| l.0)).collect();
        if row.iter().all(Option::is_none) {
            break;
        }
        for (n, cell) in row.iter().enumerate() {
            if n > 0 {
                out.bytes(&delims[(n - 1) % delims.len()]);
            }
            out.bytes(cut_eol(cell.unwrap_or(b"")).0);
        }
        out.bytes(eol);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators() {
        assert_eq!(delimiters(","), vec![b",".to_vec()]);
        assert_eq!(delimiters("\\t:\\n\\0"), vec![b"\t".to_vec(), b":".to_vec(), b"\n".to_vec(), Vec::new()]);
        // an empty list is no separator at all
        assert_eq!(delimiters(""), vec![Vec::new()]);
        assert_eq!([shown_byte(b'a'), shown_byte(10), shown_byte(0xFF)], ["a", "^J", "M-^?"]);
    }
}
