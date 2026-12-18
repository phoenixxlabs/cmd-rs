//! Variable expansion: `%VAR%` when a line is read, `%i` FOR variables and `!VAR!` when a command runs,
//! the `:~start,len` / `:old=new` operators, and the `%~dpnx1` path modifiers.

use crate::shell::Shell;
use crate::win::*;
use std::borrow::Cow;
use std::sync::OnceLock;

pub fn strip_quotes(s: &str) -> String {
    s.replace('"', "")
}

fn eq_ci(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// C-style integer as IF and SET /A read it: decimal, 0x hex or leading-0 octal, optional sign.
pub fn parse_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, body) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if body.is_empty() {
        return None;
    }
    let v = if let Some(h) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()?
    } else if body.len() > 1 && body.starts_with('0') {
        i64::from_str_radix(body, 8).ok()?
    } else {
        if !body.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        body.parse::<i64>().ok()?
    };
    Some(if neg { -v } else { v })
}

/// `~start[,len]` and `[*]old=new` applied to a variable's value. `None` when `op` is neither.
pub fn var_op(value: &str, op: &str) -> Option<String> {
    if let Some(spec) = op.strip_prefix('~') {
        // counted in UTF-16 units, as cmd does
        let units: Vec<u16> = value.encode_utf16().collect();
        let len = units.len() as i64;
        let (a, b) = match spec.split_once(',') {
            Some((a, b)) => (a, Some(b)),
            None => (spec, None),
        };
        let num = |s: &str| if s.is_empty() { Some(0) } else { parse_int(s) };
        let mut start = num(a)?;
        if start < 0 {
            start = (len + start).max(0);
        }
        let start = start.min(len);
        let end = match b {
            None => len,
            Some(b) => {
                let n = num(b)?;
                if n < 0 {
                    (len + n).max(start)
                } else {
                    start.saturating_add(n).min(len)
                }
            }
        };
        return Some(String::from_utf16_lossy(&units[start as usize..end as usize]));
    }
    let eq = op.find('=')?;
    let (from, to) = (&op[..eq], &op[eq + 1..]);
    if from.is_empty() {
        return None;
    }
    let v: Vec<char> = value.chars().collect();
    if let Some(needle) = from.strip_prefix('*').filter(|n| !n.is_empty()) {
        // everything up to and including the first match is replaced
        let n: Vec<char> = needle.chars().collect();
        for i in 0..v.len() {
            if i + n.len() <= v.len() && (0..n.len()).all(|k| eq_ci(v[i + k], n[k])) {
                let mut out = to.to_string();
                out.extend(&v[i + n.len()..]);
                return Some(out);
            }
        }
        return Some(value.to_string());
    }
    let n: Vec<char> = from.chars().collect();
    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    while i < v.len() {
        if i + n.len() <= v.len() && (0..n.len()).all(|k| eq_ci(v[i + k], n[k])) {
            out.push_str(to);
            i += n.len();
        } else {
            out.push(v[i]);
            i += 1;
        }
    }
    Some(out)
}

fn two(n: u16) -> String {
    format!("{n:02}")
}

/// The date as `%DATE%` and DIR show it: zero-padded, in the user's field order and separator.
pub fn date_string(st: &SYSTEMTIME) -> String {
    static FMT: OnceLock<(u8, String)> = OnceLock::new();
    let (order, sep) = FMT.get_or_init(|| {
        let order = locale_str(LOCALE_IDATE).trim().parse::<u8>().unwrap_or(1);
        let mut sep = locale_str(LOCALE_SDATE);
        if sep.is_empty() {
            sep = "/".into();
        }
        (order, sep)
    });
    let (d, m, y) = (two(st.wDay), two(st.wMonth), format!("{:04}", st.wYear));
    match order {
        0 => format!("{m}{sep}{d}{sep}{y}"),
        2 => format!("{y}{sep}{m}{sep}{d}"),
        _ => format!("{d}{sep}{m}{sep}{y}"),
    }
}

/// Month-first locales (US) put the abbreviated weekday in front, as cmd does.
pub fn date_with_day(st: &SYSTEMTIME) -> String {
    let month_first = locale_str(LOCALE_IDATE).trim() == "0";
    if month_first {
        // LOCALE_SABBREVDAYNAME1 is Monday
        let idx = (st.wDayOfWeek as u32 + 6) % 7;
        format!("{} {}", locale_str(LOCALE_SABBREVDAYNAME1 + idx), date_string(st))
    } else {
        date_string(st)
    }
}

/// Hours and minutes as DIR and TIME /T show them: 24-hour or `hh:mm AM` by locale.
pub fn time_hm(st: &SYSTEMTIME) -> String {
    static FMT: OnceLock<(bool, String, String, String)> = OnceLock::new();
    let (h24, sep, am, pm) = FMT.get_or_init(|| {
        let h24 = locale_str(0x23).trim() != "0";
        let mut sep = locale_str(LOCALE_STIME);
        if sep.is_empty() {
            sep = ":".into();
        }
        (h24, sep, locale_str(0x28), locale_str(0x29))
    });
    if *h24 {
        format!("{}{sep}{}", two(st.wHour), two(st.wMinute))
    } else {
        let h = match st.wHour % 12 {
            0 => 12,
            h => h,
        };
        format!("{}{sep}{} {}", two(h), two(st.wMinute), if st.wHour < 12 { am } else { pm })
    }
}

/// `%TIME%`: always 24-hour, hour padded with a space, hundredths after the locale's decimal mark.
pub fn time_string(st: &SYSTEMTIME) -> String {
    let mut sep = locale_str(LOCALE_STIME);
    if sep.is_empty() {
        sep = ":".into();
    }
    let mut dec = locale_str(LOCALE_SDECIMAL);
    if dec.is_empty() {
        dec = ".".into();
    }
    format!("{:2}{sep}{}{sep}{}{dec}{:02}", st.wHour, two(st.wMinute), two(st.wSecond), st.wMilliseconds / 10)
}

/// 1234567 -> "1,234,567" with the user's grouping character.
pub fn group(n: u64) -> String {
    static SEP: OnceLock<String> = OnceLock::new();
    let sep = SEP.get_or_init(|| {
        let s = locale_str(LOCALE_STHOUSAND);
        if s.is_empty() {
            ",".into()
        } else {
            s
        }
    });
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

/// The path with each component spelled as it is on disk (cmd shows `cd windows` as `C:\Windows`).
pub fn true_case(full: &str) -> String {
    let b: Vec<char> = full.chars().collect();
    // root: "C:\" or "\\server\share\"
    let mut root_end = 0;
    if b.len() >= 3 && b[1] == ':' && b[2] == '\\' {
        root_end = 3;
    } else if b.len() > 2 && b[0] == '\\' && b[1] == '\\' {
        let mut slashes = 0;
        for (i, &c) in b.iter().enumerate().skip(2) {
            if c == '\\' {
                slashes += 1;
                if slashes == 2 {
                    root_end = i + 1;
                    break;
                }
            }
        }
        if root_end == 0 {
            return full.to_string();
        }
    } else {
        return full.to_string();
    }
    let mut out: String = b[..root_end].iter().collect();
    let rest: String = b[root_end..].iter().collect();
    let mut failed = false;
    for comp in rest.split('\\').filter(|c| !c.is_empty()) {
        if !failed && !comp.contains(['*', '?']) {
            let probe = format!("{out}{comp}");
            if let Ok(mut f) = Find::new(&probe) {
                if let Some(e) = f.next() {
                    out.push_str(&e.name);
                    out.push('\\');
                    continue;
                }
            }
            failed = true;
        }
        out.push_str(comp);
        out.push('\\');
    }
    if out.len() > root_end {
        out.pop();
    }
    out
}

pub fn attr_string(a: u32) -> String {
    let bits: [(u32, char); 9] = [
        (FILE_ATTRIBUTE_DIRECTORY, 'd'),
        (FILE_ATTRIBUTE_READONLY, 'r'),
        (FILE_ATTRIBUTE_ARCHIVE, 'a'),
        (FILE_ATTRIBUTE_HIDDEN, 'h'),
        (FILE_ATTRIBUTE_SYSTEM, 's'),
        (FILE_ATTRIBUTE_COMPRESSED, 'c'),
        (FILE_ATTRIBUTE_OFFLINE, 'o'),
        (FILE_ATTRIBUTE_TEMPORARY, 't'),
        (FILE_ATTRIBUTE_REPARSE_POINT, 'l'),
    ];
    let mut s: String = bits.iter().map(|&(bit, c)| if a & bit != 0 { c } else { '-' }).collect();
    s.push_str("--");
    s
}

pub fn short_path(p: &str) -> String {
    let mut buf = [0u16; 600];
    let n = unsafe { GetShortPathNameW(w(p).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        p.to_string()
    } else {
        String::from_utf16_lossy(&buf[..n])
    }
}

/// (drive, directory with trailing backslash, base name, extension)
pub fn split_path(full: &str) -> (String, String, String, String) {
    let (drive, rest) =
        if full.len() >= 2 && full.as_bytes()[1] == b':' { (full[..2].to_string(), &full[2..]) } else { (String::new(), full) };
    let (dir, file) = match rest.rfind('\\') {
        Some(i) => (rest[..=i].to_string(), &rest[i + 1..]),
        None => (String::new(), rest),
    };
    let (name, ext) = match file.rfind('.') {
        Some(i) => (file[..i].to_string(), file[i..].to_string()),
        None => (file.to_string(), String::new()),
    };
    (drive, dir, name, ext)
}

/// `~` modifiers ahead of a batch argument digit: returns (modifiers, digit, characters consumed).
fn arg_mods(cs: &[char]) -> Option<(String, usize, usize)> {
    let mut i = 0;
    let mut mods = String::new();
    while i < cs.len() && "fdpnxsatzFDPNXSATZ".contains(cs[i]) {
        mods.push(cs[i]);
        i += 1;
    }
    if i < cs.len() && cs[i] == '$' {
        let colon = cs[i..].iter().position(|&c| c == ':')?;
        mods.extend(&cs[i..=i + colon]);
        i += colon + 1;
    }
    let d = *cs.get(i)?;
    if !d.is_ascii_digit() {
        return None;
    }
    Some((mods, d as usize - '0' as usize, i + 1))
}

impl Shell {
    /// An environment variable, or one of cmd's computed ones (CD, DATE, TIME, RANDOM, ERRORLEVEL...).
    pub fn var(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        if let Some(v) = get_env(name) {
            return Some(v);
        }
        if !self.ext {
            return None;
        }
        let up = name.to_ascii_uppercase();
        Some(match up.as_str() {
            "CD" => cwd(),
            "DATE" => date_with_day(&now()),
            "TIME" => time_string(&now()),
            "RANDOM" => self.random().to_string(),
            "ERRORLEVEL" => self.errorlevel.to_string(),
            "CMDEXTVERSION" => "2".to_string(),
            "CMDCMDLINE" => self.cmdline.clone(),
            "HIGHESTNUMANODENUMBER" => "0".to_string(),
            "__CD__" => {
                let mut c = cwd();
                if !c.ends_with('\\') {
                    c.push('\\');
                }
                c
            }
            "__APPDIR__" => self.self_exe[..=self.self_exe.rfind('\\')?].to_string(),
            _ => return None,
        })
    }

    // Return the number of input characters consumed, including the opener.
    // A missing variable consumes only through ':' and a malformed operation
    // on an existing variable leaves the name to be scanned again.
    fn expand_ref(&self, input: &[char], prompt: bool, out: &mut String) -> usize {
        let delim = input[0];
        let rest = &input[1..];
        let close = rest.iter().position(|&c| c == delim);
        let body = &rest[..close.unwrap_or(rest.len())];
        if self.ext {
            if let Some(k) = body.iter().position(|&c| c == ':').filter(|&k| k > 0 && k + 1 < body.len()) {
                let name: String = body[..k].iter().collect();
                if let Some(value) = self.var(&name) {
                    if close.is_some() {
                        let op: String = body[k + 1..].iter().collect();
                        if let Some(result) = var_op(&value, &op) {
                            out.push_str(&result);
                            return body.len() + 2;
                        }
                        if prompt && op.starts_with('~') {
                            out.extend(body);
                            return body.len() + 2;
                        }
                    }
                } else if !prompt {
                    return k + 2;
                }
                if prompt {
                    out.push(delim);
                }
                return 1;
            }
        }
        if let Some(n) = close {
            if n > 0 {
                let name: String = body.iter().collect();
                if let Some(value) = self.var(&name) {
                    out.push_str(&value);
                    return n + 2;
                }
                if !prompt {
                    return n + 2;
                }
            }
        }
        if prompt {
            out.push(delim);
        }
        1
    }

    /// Phase 1: `%VAR%`, `%1`, `%*`, `%~dp0` — done when a line is read, before it is parsed.
    pub fn percent_expand(&self, line: &str) -> String {
        self.expand_line(line).unwrap_or_default()
    }

    /// The same, or in a batch file the rest of the line from a `%~` that names no argument (`100%~ done`):
    /// cmd refuses such a line, even when it is a remark.
    pub fn expand_line(&self, line: &str) -> Result<String, String> {
        if !line.contains('%') {
            return Ok(line.to_string());
        }
        let batch = self.batch.last();
        let cs: Vec<char> = line.chars().collect();
        let mut out = String::with_capacity(line.len() + 32);
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i];
            if c != '%' {
                out.push(c);
                i += 1;
                continue;
            }
            let next = cs.get(i + 1).copied();
            if let Some(b) = batch {
                match next {
                    Some('%') => {
                        out.push('%');
                        i += 2;
                        continue;
                    }
                    Some('*') if self.ext => {
                        out.push_str(&b.raw_args);
                        i += 2;
                        continue;
                    }
                    Some(d) if d.is_ascii_digit() => {
                        out.push_str(b.arg(d as usize - '0' as usize));
                        i += 2;
                        continue;
                    }
                    Some('~') if self.ext => {
                        if let Some((mods, digit, used)) = arg_mods(&cs[i + 2..]) {
                            let arg = if digit == 0 && !mods.is_empty() && !b.shifted_zero && !mods.contains('$') {
                                &b.path
                            } else {
                                b.arg(digit)
                            };
                            out.push_str(&self.path_mods(&mods, arg));
                            i += 2 + used;
                            continue;
                        }
                        return Err(cs[i..].iter().collect());
                    }
                    _ => {}
                }
            }
            i += self.expand_ref(&cs[i..], batch.is_none(), &mut out);
        }
        Ok(out)
    }

    /// `!VAR!`, when delayed expansion is on. `^!` is a literal exclamation mark.
    pub fn delayed_expand(&self, s: &str) -> String {
        if !s.contains('!') {
            return s.to_string();
        }
        let cs: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        while i < cs.len() {
            match cs[i] {
                '^' => {
                    if let Some(&n) = cs.get(i + 1) {
                        out.push(n);
                    }
                    i += 2;
                }
                '!' => {
                    while cs.get(i + 1) == Some(&'!') {
                        i += 1;
                    }
                    i += self.expand_ref(&cs[i..], false, &mut out);
                }
                c => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        out
    }

    pub fn for_var(&self, c: char) -> Option<&str> {
        self.for_vars.iter().rev().find(|(v, _)| *v == c).map(|(_, s)| s.as_str())
    }

    /// `%i` and `%~nxi` for the FOR variables in scope.
    pub fn for_expand<'s>(&self, s: &'s str) -> Cow<'s, str> {
        if self.for_vars.len() <= self.for_base || !s.contains('%') {
            return Cow::Borrowed(s);
        }
        let cs: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len() + 16);
        let mut i = 0;
        while i < cs.len() {
            if cs[i] != '%' {
                out.push(cs[i]);
                i += 1;
                continue;
            }
            if self.ext && cs.get(i + 1) == Some(&'~') {
                // modifiers run as far as they can; the variable is the first defined name after them
                let start = i + 2;
                let mut j = start;
                while j < cs.len() && "fdpnxsatzFDPNXSATZ".contains(cs[j]) {
                    j += 1;
                }
                let letters_end = j;
                if j < cs.len() && cs[j] == '$' {
                    if let Some(colon) = cs[j..].iter().position(|&c| c == ':') {
                        j += colon + 1;
                    }
                }
                let mut found = None;
                if j < cs.len() && self.for_var(cs[j]).is_some() {
                    found = Some(j);
                } else {
                    // `%~nxa` where the variable's own letter is also a modifier letter
                    for k in (start..letters_end).rev() {
                        if self.for_var(cs[k]).is_some() {
                            found = Some(k);
                            break;
                        }
                    }
                }
                if let Some(k) = found {
                    let mods: String = cs[start..k].iter().collect();
                    out.push_str(&self.path_mods(&mods, self.for_var(cs[k]).unwrap()));
                    i = k + 1;
                    continue;
                }
            } else if let Some(v) = cs.get(i + 1).and_then(|&c| self.for_var(c)) {
                out.push_str(v);
                i += 2;
                continue;
            }
            out.push('%');
            i += 1;
        }
        Cow::Owned(out)
    }

    /// Everything that happens when a command runs: FOR variables, then `!VAR!`.
    pub fn late(&self, s: &str) -> String {
        let f = self.for_expand(s);
        if self.delayed && f.contains('!') {
            self.delayed_expand(&f)
        } else {
            f.into_owned()
        }
    }

    /// `%~f1`, `%~dp0`, `%~nxi`, `%~$PATH:1`, `%~atz1`...
    pub fn path_mods(&self, mods: &str, value: &str) -> String {
        if mods.is_empty() {
            // %~1 unquotes only the outside pair. Embedded quotes survive.
            return match value.strip_prefix('"') {
                Some(tail) => tail.strip_suffix('"').unwrap_or(tail).to_string(),
                None => value.to_string(),
            };
        }
        let v = strip_quotes(value);
        if v.is_empty() {
            // an argument that was not given has no path, size or date: `if "%~f1"=="" goto usage`
            return String::new();
        }
        let (letters, search) = match mods.find('$') {
            Some(d) => (mods[..d].to_ascii_lowercase(), Some(mods[d + 1..].trim_end_matches(':').to_string())),
            None => (mods.to_ascii_lowercase(), None),
        };
        let mut full;
        if let Some(var) = search {
            full = String::new();
            for dir in self.var(&var).unwrap_or_default().split(';') {
                let dir = dir.trim_matches('"');
                if dir.is_empty() {
                    continue;
                }
                let cand = format!("{}\\{}", dir.trim_end_matches('\\'), v);
                if exists(&cand) {
                    full = full_path(&cand);
                    break;
                }
            }
            if full.is_empty() {
                return String::new();
            }
            if letters.is_empty() {
                return full;
            }
        } else {
            full = true_case(&full_path(&v));
            if v.trim_end_matches(' ').ends_with(['\\', '/']) && !full.ends_with('\\') {
                full.push('\\');
            }
        }
        let has = |c: char| letters.contains(c);
        let info = if has('a') || has('t') || has('z') { stat(&full) } else { None };
        if has('s') {
            // GetShortPathName requires a complete existing path. CMD also
            // abbreviates the longest existing prefix of future output paths.
            let mut end = full.len();
            while end > 0 && !exists(&full[..end]) {
                let Some(i) = full[..end].trim_end_matches('\\').rfind('\\') else { break };
                if i < 3 {
                    break;
                }
                end = i;
            }
            full = format!("{}{}", short_path(&full[..end]), &full[end..]);
        }
        let mut parts: Vec<String> = Vec::new();
        if has('a') {
            if let Some(e) = &info {
                parts.push(attr_string(e.attr));
            }
        }
        if has('t') {
            if let Some(e) = &info {
                let st = wall_time(e.mtime);
                parts.push(format!("{} {}", date_string(&st), time_hm(&st)));
            }
        }
        if has('z') {
            if let Some(e) = &info {
                parts.push(e.size.to_string());
            }
        }
        let mut path = String::new();
        if has('f') {
            path = full;
        } else if has('d') || has('p') || has('n') || has('x') {
            let (d, p, n, x) = split_path(&full);
            if has('d') {
                path.push_str(&d);
            }
            if has('p') {
                path.push_str(&p);
            }
            if has('n') {
                path.push_str(&n);
            }
            if has('x') {
                path.push_str(&x);
            }
        } else if has('s') && parts.is_empty() {
            path = full;
        }
        if !path.is_empty() || parts.is_empty() {
            parts.push(path);
        }
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substring_and_replace() {
        assert_eq!(var_op("abcdefgh", "~2,3").unwrap(), "cde");
        assert_eq!(var_op("abcdefgh", "~-3").unwrap(), "fgh");
        assert_eq!(var_op("abcdefgh", "~0,-2").unwrap(), "abcdef");
        assert_eq!(var_op("abcdefgh", "~20").unwrap(), "");
        assert_eq!(var_op("Hello World", "o=0").unwrap(), "Hell0 W0rld");
        assert_eq!(var_op("Hello World", "L=").unwrap(), "Heo Word");
        assert_eq!(var_op("C:\\a\\b\\c.txt", "*\\b=X").unwrap(), "X\\c.txt");
        assert!(var_op("abc", "plain").is_none());
    }

    #[test]
    fn integers() {
        assert_eq!(parse_int("42"), Some(42));
        assert_eq!(parse_int("-0x1F"), Some(-31));
        assert_eq!(parse_int("010"), Some(8));
        assert_eq!(parse_int("08"), None);
        assert_eq!(parse_int("12a"), None);
    }

    #[test]
    fn paths_split() {
        assert_eq!(split_path("C:\\dir\\sub\\file.tar.gz"), ("C:".into(), "\\dir\\sub\\".into(), "file.tar".into(), ".gz".into()));
        assert_eq!(group(1234567), format!("1{0}234{0}567", locale_str(LOCALE_STHOUSAND)));
    }
}
