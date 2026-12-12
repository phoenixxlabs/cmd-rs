//! cmp, comm and paste: files side by side.

use super::{cut_eol, eol_of, fail, inputs, operands, opts, slurp, text_of, Lines, Numbers, Out};
use crate::shell::Shell;
use std::cmp::Ordering;

pub fn cmp(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["n", "bytes", "i", "ignore-initial"], Numbers::Flags);
    let files = operands(&o.args);
    let (a_name, b_name) = match files.as_slice() {
        [a] => (a.clone(), "-".to_string()),
        [a, b] => (a.clone(), b.clone()),
        _ => return fail(cmd, "usage: cmp [-s] [-l] [-n bytes] file1 file2") + 1,
    };
    let (quiet, list) = (o.any(&["s", "quiet", "silent"]), o.any(&["l", "verbose"]));
    let read = |name: &str| slurp(name).map_err(|e| fail(cmd, &e) + 1);
    let (mut a, mut b) = match (read(&a_name), read(&b_name)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(code), _) | (_, Err(code)) => return code,
    };
    let number = |names: &[&str]| -> Result<Option<usize>, i32> {
        o.val(names).map(|v| super::size(v).map(|n| n as usize).ok_or_else(|| fail(cmd, &format!("invalid number '{v}'")) + 1)).transpose()
    };
    match number(&["i", "ignore-initial"]) {
        Ok(Some(skip)) => {
            a.drain(..skip.min(a.len()));
            b.drain(..skip.min(b.len()));
        }
        Ok(None) => {}
        Err(code) => return code,
    }
    match number(&["n", "bytes"]) {
        Ok(Some(limit)) => {
            a.truncate(limit);
            b.truncate(limit);
        }
        Ok(None) => {}
        Err(code) => return code,
    }
    let shown = |name: &str| if name == "-" { "-".to_string() } else { name.to_string() };
    let common = a.len().min(b.len());
    let mut out = Out::new();
    let mut differ = false;
    if list {
        // every byte that differs: where, and the two values in octal
        let width = common.to_string().len().max(1);
        for k in 0..common {
            if a[k] != b[k] {
                differ = true;
                if !quiet {
                    out.line(&format!("{:>width$} {:>3o} {:>3o}", k + 1, a[k], b[k]));
                }
            }
        }
    } else if let Some(k) = (0..common).find(|&k| a[k] != b[k]) {
        if !quiet {
            let line = a[..k].iter().filter(|&&c| c == b'\n').count() + 1;
            out.line(&format!("{} {} differ: byte {}, line {line}", shown(&a_name), shown(&b_name), k + 1));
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
            out.fail(cmd, &format!("EOF on {}{after}", shown(short)));
        }
        return 1;
    }
    i32::from(differ)
}

pub fn comm(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["output-delimiter"], Numbers::Flags);
    let files = operands(&o.args);
    let [a_name, b_name] = files.as_slice() else {
        return fail(cmd, "usage: comm [-1] [-2] [-3] file1 file2 (both sorted)");
    };
    let read = |name: &str| text_of(name).map_err(|e| fail(cmd, &e));
    let (a, b) = match (read(a_name), read(b_name)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(code), _) | (_, Err(code)) => return code,
    };
    let show = [!o.has("1"), !o.has("2"), !o.has("3")];
    let tab = o.val(&["output-delimiter"]).unwrap_or("\t").as_bytes().to_vec();
    let eol = eol_of(if a.is_empty() { &b } else { &a });
    let (mut la, mut lb) = (Lines::new(&a).peekable(), Lines::new(&b).peekable());
    let mut out = Out::new();
    let put = |column: usize, line: &[u8], out: &mut Out| {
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
    // a file that is not sorted still goes through, and is complained about at the end
    let (mut last_a, mut last_b): (Option<&[u8]>, Option<&[u8]>) = (None, None);
    let mut unsorted = [false, false];
    loop {
        if out.stop() {
            break;
        }
        if let (Some(prev), Some(now)) = (last_a, la.peek()) {
            unsorted[0] |= now.0 < prev;
        }
        if let (Some(prev), Some(now)) = (last_b, lb.peek()) {
            unsorted[1] |= now.0 < prev;
        }
        last_a = la.peek().map(|l| l.0);
        last_b = lb.peek().map(|l| l.0);
        let order = match (la.peek(), lb.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(x), Some(y)) => x.0.cmp(y.0),
        };
        match order {
            Ordering::Less => put(0, la.next().unwrap().0, &mut out),
            Ordering::Greater => put(1, lb.next().unwrap().0, &mut out),
            Ordering::Equal => {
                put(2, la.next().unwrap().0, &mut out);
                lb.next();
            }
        }
    }
    if unsorted != [false, false] && !o.has("nocheck-order") {
        out.flush();
        for (k, bad) in unsorted.iter().enumerate() {
            if *bad {
                fail(cmd, &format!("file {} is not in sorted order", k + 1));
            }
        }
        return fail(cmd, "input is not in sorted order");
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
            Some('0') => Vec::new(),
            Some(other) => other.to_string().into_bytes(),
            None => b"\\".to_vec(),
        });
    }
    if out.is_empty() {
        out.push(b"\t".to_vec());
    }
    out
}

pub fn paste(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "delimiters"], Numbers::Flags);
    let names = inputs(&o.args);
    let delims = delimiters(o.val(&["d", "delimiters"]).unwrap_or("\t"));
    // each file once; standard input named several times is one stream, a line to each in turn
    let mut data: Vec<(String, Vec<u8>)> = Vec::new();
    let r = 0;
    for name in &names {
        if name != "-" || !data.iter().any(|d| d.0 == "-") {
            match text_of(name) {
                Ok(d) => data.push((name.clone(), d)),
                Err(e) => return fail(cmd, &e),
            }
        }
    }
    let eol = eol_of(data.iter().map(|d| &d.1[..]).find(|d| !d.is_empty()).unwrap_or(b""));
    let mut streams: Vec<Lines> = data.iter().map(|d| Lines::new(&d.1)).collect();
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
            let mut n = 0;
            while let Some((line, _)) = streams[k].next() {
                if n > 0 {
                    out.bytes(&delims[(n - 1) % delims.len()]);
                }
                out.bytes(line);
                n += 1;
            }
            out.bytes(eol);
        }
        return r;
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
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators() {
        assert_eq!(delimiters(","), vec![b",".to_vec()]);
        assert_eq!(delimiters("\\t:\\n\\0"), vec![b"\t".to_vec(), b":".to_vec(), b"\n".to_vec(), Vec::new()]);
        assert_eq!(delimiters(""), vec![b"\t".to_vec()]);
    }
}
