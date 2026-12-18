//! Console presentation. Measure unstyled text, then apply colour to complete fields.
use crate::unix::Out;
use crate::{io, win::*};
use std::cmp::Ordering;
use std::fmt::Write;

pub fn enabled(handle: HANDLE) -> bool {
    if get_env("NO_COLOR").is_some_and(|s| !s.is_empty()) || get_env("CMDRS_PLAIN").is_some() {
        return false;
    }
    let mut mode = 0;
    unsafe {
        GetConsoleMode(handle, &mut mode) != 0
            && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
                || SetConsoleMode(handle, mode | 1 | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0)
    }
}

#[derive(Default, Clone, Copy)]
pub struct Palette {
    pub bold: &'static str,
    pub accent: &'static str,
    pub muted: &'static str,
    pub warn: &'static str,
    pub high: &'static str,
    pub off: &'static str,
}

impl Palette {
    pub fn new(on: bool) -> Self {
        if !on {
            return Self::default();
        }
        Self { bold: "\x1b[1m", accent: "\x1b[96m", muted: "\x1b[90m", warn: "\x1b[93m", high: "\x1b[91m", off: "\x1b[0m" }
    }
    pub fn rule(self, out: &mut Out, len: usize) {
        out.line(&format!("  {}{}{}", self.muted, "─".repeat(len), self.off));
    }
    pub fn bar(self, line: &mut String, value: u64, max: u64, n: usize, colour: &str) {
        let filled = if value == 0 || max == 0 || n == 0 {
            0
        } else {
            (((value.min(max) as u128 * n as u128 + max as u128 / 2) / max as u128) as usize).clamp(1, n.max(1))
        };
        line.push_str(colour);
        line.extend(std::iter::repeat_n('█', filled));
        line.push_str(self.muted);
        line.extend(std::iter::repeat_n('░', n.saturating_sub(filled)));
        line.push_str(self.off);
    }
}

pub fn columns() -> usize {
    io::console_width().saturating_sub(1).min(144)
}

pub fn styled() -> bool {
    io::is_console(io::stdout()) && get_env("CMDRS_PLAIN").is_none()
}

pub fn diagnostic(cmd: &str, msg: &str) {
    if enabled(io::stderr()) {
        let p = Palette::new(true);
        let mut lines = msg.lines();
        let mut text = format!("  {}{}:{} {}", p.high, safe(cmd), p.off, safe(lines.next().unwrap_or("")));
        for line in lines {
            let _ = write!(text, "\r\n    {}", safe(line));
        }
        io::errln(&text);
    } else {
        io::errln(&format!("{cmd}: {msg}"));
    }
}

/// The first field is the row label. Numeric columns are right aligned.
/// A narrow terminal gets a labelled list with all values preserved.
pub struct Grid<'a> {
    pub title: &'a str,
    pub labels: &'a [&'a str],
    pub numeric: &'a [usize],
    pub accent: usize,
    pub usage: Option<usize>,
}

impl Grid<'_> {
    pub fn render(&self, out: &mut Out, rows: &[Vec<String>]) {
        let p = Palette::new(out.colours());
        let cols = columns().saturating_sub(2);
        let widths: Vec<_> = self
            .labels
            .iter()
            .enumerate()
            .map(|(i, h)| rows.iter().filter_map(|r| r.get(i)).map(|v| width(v)).max().unwrap_or(0).max(width(h)))
            .collect();
        let natural = widths.iter().sum::<usize>() + 2 * widths.len().saturating_sub(1);
        let stacked = natural > cols;
        let meter = self.usage.is_some() && natural + 14 <= cols;
        let total = natural + if meter { 14 } else { 0 };
        out.line(&format!("\r\n  {}{}{}", p.bold, self.title, p.off));
        if rows.is_empty() {
            out.line("  No matching entries");
            return;
        }
        let mut line = String::with_capacity(256);
        if !stacked {
            line.push_str("  ");
            line.push_str(p.muted);
            for (i, label) in self.labels.iter().enumerate() {
                if i > 0 {
                    line.push_str("  ");
                }
                pad(&mut line, label, widths[i], self.numeric.contains(&i));
            }
            if meter {
                line.push_str("  Used space");
            }
            line.truncate(line.trim_end().len());
            line.push_str(p.off);
            out.line(&line);
            p.rule(out, total);
        }
        for (r, row) in rows.iter().enumerate() {
            if out.stop() {
                break;
            }
            let pct = self
                .usage
                .and_then(|i| row.get(i))
                .and_then(|s| s.trim_start_matches('>').strip_suffix('%')?.split('.').next()?.parse::<u64>().ok());
            let tone = match pct {
                Some(95..) => p.high,
                Some(85..) => p.warn,
                _ => p.accent,
            };
            line.clear();
            line.push_str("  ");
            if stacked && r > 0 {
                out.line("");
            }
            let mut used = 2;
            for (i, cell) in row.iter().enumerate() {
                let color = if self.usage == Some(i) {
                    tone
                } else if i == 0 {
                    p.bold
                } else if i == self.accent {
                    p.accent
                } else {
                    ""
                };
                if i > 0 {
                    if stacked {
                        let label = self.labels[i];
                        let need = width(label) + width(cell) + 1;
                        if used + need + 3 > cols + 2 {
                            out.line(&line);
                            line.clear();
                            line.push_str("    ");
                            used = 4;
                        } else {
                            line.push_str("   ");
                            used += 3;
                        }
                        used += need;
                        let _ = write!(line, "{}{label}{} ", p.muted, p.off);
                    } else {
                        line.push_str("  ");
                    }
                }
                line.push_str(color);
                if stacked {
                    line.push_str(cell);
                    if i == 0 {
                        used += width(cell);
                    }
                } else {
                    pad(&mut line, cell, widths[i], self.numeric.contains(&i));
                }
                if !color.is_empty() {
                    line.push_str(p.off);
                }
            }
            if meter {
                if let Some(value) = pct {
                    line.push_str("  ");
                    p.bar(&mut line, value, 100, 12, tone);
                }
            }
            out.line(line.trim_end());
        }
    }
}

fn pad(line: &mut String, text: &str, n: usize, right: bool) {
    let spaces = n.saturating_sub(width(text));
    if right {
        line.extend(std::iter::repeat_n(' ', spaces));
    }
    line.push_str(text);
    if !right {
        line.extend(std::iter::repeat_n(' ', spaces));
    }
}

pub fn help(usage: &str) {
    if !styled() {
        io::outln(&format!("Usage: {usage}"));
        return;
    }
    let mut out = Out::new();
    let p = Palette::new(out.colours());
    let n = columns().min(104).saturating_sub(4).max(1);
    for (i, chunk) in usage.lines().enumerate() {
        let mut line = String::new();
        let mut used = 0;
        if i == 0 {
            out.line(&format!("\r\n  {}Usage:{}", p.bold, p.off));
        } else if i == 1 {
            out.line("");
        }
        let colour = if i == 0 { p.accent } else { "" };
        for word in chunk.split_whitespace() {
            let len = width(word);
            if used > 0 && used + 1 + len > n {
                out.line(&format!("    {colour}{line}{}", p.off));
                line.clear();
                used = 0;
            }
            if len > n {
                for c in word.chars() {
                    if used > 0 && used + cells(c) > n {
                        out.line(&format!("    {colour}{line}{}", p.off));
                        line.clear();
                        used = 0;
                    }
                    used += cells(c);
                    line.push(c);
                }
                continue;
            }
            if used > 0 {
                line.push(' ');
                used += 1;
            }
            line.push_str(word);
            used += len;
        }
        out.line(&format!("    {colour}{line}{}", p.off));
    }
}

/// Characters two cells wide, and those that take none of their own (accents, joiners, marks of direction):
/// the ranges Windows Terminal counts that way, with the gaps between them closed where nothing is assigned.
#[rustfmt::skip]
const WIDE: &[(u32, u32)] = &[(0x1100, 0x115F), (0x231A, 0x231B), (0x2329, 0x232A), (0x23E9, 0x23EC), (0x23F0, 0x23F0), (0x23F3, 0x23F3), (0x25FD, 0x25FE), (0x2614, 0x2615), (0x2630, 0x2637), (0x2648, 0x2653), (0x267F, 0x267F), (0x268A, 0x268F), (0x2693, 0x2693), (0x26A1, 0x26A1), (0x26AA, 0x26AB), (0x26BD, 0x26BE), (0x26C4, 0x26C5), (0x26CE, 0x26CE), (0x26D4, 0x26D4), (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5), (0x26FA, 0x26FA), (0x26FD, 0x26FD), (0x2705, 0x2705), (0x270A, 0x270B), (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E), (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797), (0x27B0, 0x27B0), (0x27BF, 0x27BF), (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55), (0x2E80, 0x3029), (0x3030, 0x303E), (0x3041, 0x3096), (0x309B, 0x3247), (0x3250, 0xA4C6), (0xA960, 0xA97C), (0xAC00, 0xD7A3), (0xF900, 0xFAFF), (0xFE10, 0xFE19), (0xFE30, 0xFE6B), (0xFF01, 0xFF60), (0xFFE0, 0xFFE6), (0x16FE0, 0x16FE3), (0x17000, 0x1B2FB), (0x1D300, 0x1D376), (0x1F004, 0x1F004), (0x1F0CF, 0x1F0CF), (0x1F18E, 0x1F18E), (0x1F191, 0x1F19A), (0x1F200, 0x1F320), (0x1F32D, 0x1F335), (0x1F337, 0x1F37C), (0x1F37E, 0x1F393), (0x1F3A0, 0x1F3CA), (0x1F3CF, 0x1F3D3), (0x1F3E0, 0x1F3F0), (0x1F3F4, 0x1F3F4), (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440), (0x1F442, 0x1F4FC), (0x1F4FF, 0x1F53D), (0x1F54B, 0x1F54E), (0x1F550, 0x1F567), (0x1F57A, 0x1F57A), (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4), (0x1F5FB, 0x1F64F), (0x1F680, 0x1F6C5), (0x1F6CC, 0x1F6CC), (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6DF), (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0, 0x1F7F0), (0x1F90C, 0x1F93A), (0x1F93C, 0x1F945), (0x1F947, 0x1F9FF), (0x1FA70, 0x1FAF8), (0x20000, 0x3FFFD)];
#[rustfmt::skip]
const NONE: &[(u32, u32)] = &[(0x300, 0x36F), (0x483, 0x489), (0x591, 0x5BD), (0x5BF, 0x5BF), (0x5C1, 0x5C2), (0x5C4, 0x5C5), (0x5C7, 0x5C7), (0x610, 0x61A), (0x61C, 0x61C), (0x64B, 0x65F), (0x670, 0x670), (0x6D6, 0x6DC), (0x6DF, 0x6E4), (0x6E7, 0x6E8), (0x6EA, 0x6ED), (0x711, 0x711), (0x730, 0x74A), (0x7A6, 0x7B0), (0x7EB, 0x7F3), (0x7FD, 0x7FD), (0x816, 0x819), (0x81B, 0x823), (0x825, 0x827), (0x829, 0x82D), (0x859, 0x85B), (0x897, 0x89F), (0x8CA, 0x8E1), (0x8E3, 0x902), (0x93A, 0x93A), (0x93C, 0x93C), (0x941, 0x948), (0x94D, 0x94D), (0x951, 0x957), (0x962, 0x963), (0x981, 0x981), (0x9BC, 0x9BC), (0x9C1, 0x9C4), (0x9CD, 0x9CD), (0x9E2, 0x9E3), (0x9FE, 0xA02), (0xA3C, 0xA3C), (0xA41, 0xA51), (0xA70, 0xA71), (0xA75, 0xA75), (0xA81, 0xA82), (0xABC, 0xABC), (0xAC1, 0xAC8), (0xACD, 0xACD), (0xAE2, 0xAE3), (0xAFA, 0xB01), (0xB3C, 0xB3C), (0xB3F, 0xB3F), (0xB41, 0xB44), (0xB4D, 0xB56), (0xB62, 0xB63), (0xB82, 0xB82), (0xBC0, 0xBC0), (0xBCD, 0xBCD), (0xC00, 0xC00), (0xC04, 0xC04), (0xC3C, 0xC3C), (0xC3E, 0xC40), (0xC46, 0xC56), (0xC62, 0xC63), (0xC81, 0xC81), (0xCBC, 0xCBC), (0xCBF, 0xCBF), (0xCC6, 0xCC6), (0xCCC, 0xCCD), (0xCE2, 0xCE3), (0xD00, 0xD01), (0xD3B, 0xD3C), (0xD41, 0xD44), (0xD4D, 0xD4D), (0xD62, 0xD63), (0xD81, 0xD81), (0xDCA, 0xDCA), (0xDD2, 0xDD6), (0xE31, 0xE31), (0xE34, 0xE3A), (0xE47, 0xE4E), (0xEB1, 0xEB1), (0xEB4, 0xEBC), (0xEC8, 0xECE), (0xF18, 0xF19), (0xF35, 0xF35), (0xF37, 0xF37), (0xF39, 0xF39), (0xF71, 0xF7E), (0xF80, 0xF84), (0xF86, 0xF87), (0xF8D, 0xFBC), (0xFC6, 0xFC6), (0x102D, 0x1030), (0x1032, 0x1037), (0x1039, 0x103A), (0x103D, 0x103E), (0x1058, 0x1059), (0x105E, 0x1060), (0x1071, 0x1074), (0x1082, 0x1082), (0x1085, 0x1086), (0x108D, 0x108D), (0x109D, 0x109D), (0x135D, 0x135F), (0x1712, 0x1714), (0x1732, 0x1733), (0x1752, 0x1753), (0x1772, 0x1773), (0x17B4, 0x17B5), (0x17B7, 0x17BD), (0x17C6, 0x17C6), (0x17C9, 0x17D3), (0x17DD, 0x17DD), (0x180B, 0x180F), (0x1885, 0x1886), (0x18A9, 0x18A9), (0x1920, 0x1922), (0x1927, 0x1928), (0x1932, 0x1932), (0x1939, 0x193B), (0x1A17, 0x1A18), (0x1A1B, 0x1A1B), (0x1A56, 0x1A56), (0x1A58, 0x1A60), (0x1A62, 0x1A62), (0x1A65, 0x1A6C), (0x1A73, 0x1A7F), (0x1AB0, 0x1B03), (0x1B34, 0x1B34), (0x1B36, 0x1B3A), (0x1B3C, 0x1B3C), (0x1B42, 0x1B42), (0x1B6B, 0x1B73), (0x1B80, 0x1B81), (0x1BA2, 0x1BA5), (0x1BA8, 0x1BA9), (0x1BAB, 0x1BAD), (0x1BE6, 0x1BE6), (0x1BE8, 0x1BE9), (0x1BED, 0x1BED), (0x1BEF, 0x1BF1), (0x1C2C, 0x1C33), (0x1C36, 0x1C37), (0x1CD0, 0x1CD2), (0x1CD4, 0x1CE0), (0x1CE2, 0x1CE8), (0x1CED, 0x1CED), (0x1CF4, 0x1CF4), (0x1CF8, 0x1CF9), (0x1DC0, 0x1DFF), (0x200B, 0x200F), (0x202A, 0x202E), (0x2060, 0x206F), (0x20D0, 0x20F0), (0x2CEF, 0x2CF1), (0x2D7F, 0x2D7F), (0x2DE0, 0x2DFF), (0x302A, 0x302D), (0x3099, 0x309A), (0xA66F, 0xA672), (0xA674, 0xA67D), (0xA69E, 0xA69F), (0xA6F0, 0xA6F1), (0xA802, 0xA802), (0xA806, 0xA806), (0xA80B, 0xA80B), (0xA825, 0xA826), (0xA82C, 0xA82C), (0xA8C4, 0xA8C5), (0xA8E0, 0xA8F1), (0xA8FF, 0xA8FF), (0xA926, 0xA92D), (0xA947, 0xA951), (0xA980, 0xA982), (0xA9B3, 0xA9B3), (0xA9B6, 0xA9B9), (0xA9BC, 0xA9BD), (0xA9E5, 0xA9E5), (0xAA29, 0xAA2E), (0xAA31, 0xAA32), (0xAA35, 0xAA36), (0xAA43, 0xAA43), (0xAA4C, 0xAA4C), (0xAA7C, 0xAA7C), (0xAAB0, 0xAAB0), (0xAAB2, 0xAAB4), (0xAAB7, 0xAAB8), (0xAABE, 0xAABF), (0xAAC1, 0xAAC1), (0xAAEC, 0xAAED), (0xAAF6, 0xAAF6), (0xABE5, 0xABE5), (0xABE8, 0xABE8), (0xABED, 0xABED), (0xFB1E, 0xFB1E), (0xFE00, 0xFE0F), (0xFE20, 0xFE2F), (0xFEFF, 0xFEFF), (0xFFF9, 0xFFFB), (0xE0001, 0xE01EF)];

fn within(ranges: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    ranges
        .binary_search_by(|r| {
            if c < r.0 {
                Ordering::Greater
            } else if c > r.1 {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

/// The cells of one character by itself.
fn cells(c: char) -> usize {
    match c {
        c if (c as u32) < 0x300 => 1,
        c if within(WIDE, c) => 2,
        c if within(NONE, c) => 0,
        _ => 1,
    }
}

/// Counts cells along a line. An accent, the people of a family emoji or the two letters of a flag belong
/// to the character before them.
pub struct Meter {
    /// whether this console draws such a group as one: see `joins`
    joined: bool,
    last: char,
    glue: bool,
    flag: bool,
    /// cells of the group so far
    group: usize,
}

impl Meter {
    pub fn new(joined: bool) -> Meter {
        Meter { joined, last: '\0', glue: false, flag: false, group: 0 }
    }

    /// The cells `c` adds, and whether it belongs to the character before it.
    pub fn add(&mut self, c: char) -> (usize, bool) {
        let picture = |c: char| matches!(c as u32, 0x2190..=0x2BFF | 0x1F000..=0x1FAFF);
        let letter = matches!(c as u32, 0x1F1E6..=0x1F1FF);
        let alone = cells(c);
        let first = self.last == '\0';
        let belongs = !first
            && (alone == 0
                || (picture(self.last)
                    && ((self.glue && picture(c)) || matches!(c as u32, 0x1F3FB..=0x1F3FF) || (letter && self.flag)))
                // the vowel and the end of a Korean syllable spelt out
                || (matches!(c as u32, 0x1160..=0x11FF) && matches!(self.last as u32, 0x1100..=0x11FF | 0xAC00..=0xD7A3)));
        self.flag = letter && !belongs;
        self.glue = c == '\u{200d}';
        let n = if !self.joined {
            // every code point on its own
            if letter {
                2
            } else {
                alone.max(1)
            }
        } else if !belongs {
            alone
        } else if letter || c == '\u{fe0f}' {
            // a flag is two cells wide, and so is a sign that is asked for as an emoji
            2usize.saturating_sub(self.group)
        } else {
            0
        };
        if alone > 0 || first {
            self.last = c;
        }
        self.group = if belongs { self.group + n } else { n };
        (n, belongs)
    }
}

pub fn width(s: &str) -> usize {
    if s.is_ascii() {
        return s.len();
    }
    let mut meter = Meter::new(true);
    s.chars().map(|c| meter.add(c).0).sum()
}

/// The cells text takes on the screen from `column` on: a wide character that does not fit at the right
/// edge leaves a cell empty there and goes to the next row.
pub fn extent(text: impl IntoIterator<Item = char>, column: usize, width: usize, joined: bool) -> usize {
    let mut meter = Meter::new(joined);
    let mut at = column;
    for c in text {
        let n = meter.add(c).0;
        if n == 2 && at % width == width - 1 {
            at += 1;
        }
        at += n;
    }
    at - column
}

/// Where the cursor is, in cells from the top left of the buffer, and the width and height of the buffer.
pub fn cursor() -> Option<(i64, i64, i64)> {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(io::stdout(), &mut info) } == 0 || info.dwSize.x <= 0 {
        return None;
    }
    let width = info.dwSize.x as i64;
    Some((info.dwCursorPosition.y as i64 * width + info.dwCursorPosition.x as i64, width, info.dwSize.y as i64))
}

/// Whether the console draws a letter and its accent in one cell, as Windows Terminal does, or gives every
/// code point a cell of its own, as the console of Windows does. It cannot be asked, so it is tried out once
/// where the cursor is, and wiped again.
pub fn joins() -> bool {
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(known) = KNOWN.get() {
        return *known;
    }
    let Some((before, width, _)) = cursor().filter(|(at, width, _)| at % width + 3 < *width) else { return true };
    io::out("e\u{301}");
    let Some((after, ..)) = cursor() else { return true };
    // back, and the try wiped: by the console itself, which works whatever it makes of escape sequences
    let from = COORD { x: (before % width) as i16, y: (before / width) as i16 };
    let mut n = 0u32;
    unsafe {
        SetConsoleCursorPosition(io::stdout(), from);
        FillConsoleOutputCharacterW(io::stdout(), b' ' as u16, 2, from, &mut n);
    }
    *KNOWN.get_or_init(|| after - before < 2)
}

pub fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { '?' } else { c }).collect()
}
pub fn fit(s: &str, n: usize) -> String {
    let text = safe(s);
    if width(&text) <= n {
        return text;
    }
    if n <= 3 {
        return ".".repeat(n);
    }
    // Preserve the drive and extension or last component.
    let mut left = (n - 3) / 2;
    let mut right = n - 3 - left;
    let mut out = String::new();
    for c in text.chars() {
        if cells(c) > left {
            break;
        }
        left -= cells(c);
        out.push(c);
    }
    out.push_str("...");
    let mut from = text.len();
    for (i, c) in text.char_indices().rev() {
        if cells(c) > right {
            break;
        }
        right -= cells(c);
        from = i;
    }
    out.push_str(&text[from..]);
    out
}

/// Keep localized Windows help text, indentation and line endings intact.
/// Only decorate the command's own syntax lines in an interactive shell.
pub fn windows_help(command: &str, text: &str, add_newline: bool, rich: bool) {
    if !rich || !crate::dress::colour() {
        if add_newline {
            io::outln(text)
        } else {
            io::out(text)
        }
        return;
    }
    let p = Palette::new(true);
    let mut result = String::with_capacity(text.len() + 128);
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let content = line.trim_end_matches(['\r', '\n']);
        let syntax = content.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case(command));
        let on = if syntax {
            p.accent
        } else if i == 0 {
            p.bold
        } else {
            ""
        };
        result.push_str(on);
        result.push_str(content);
        if !on.is_empty() {
            result.push_str(p.off);
        }
        result.push_str(&line[content.len()..]);
    }
    if add_newline {
        result.push_str("\r\n");
    }
    io::out(&result);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_meter_is_bounded_and_colour_free() {
        for (used, total) in [(0, 0), (1, 100), (u64::MAX, u64::MAX), (102, 100)] {
            let mut line = String::new();
            Palette::default().bar(&mut line, used, total, 12, "");
            assert_eq!(width(&line), 12);
            assert!(!line.contains('\x1b'));
        }
    }
    #[test]
    fn columns_use_visible_width() {
        let mut line = String::new();
        pad(&mut line, "漢字", 8, false);
        assert_eq!(width(&line), 8);
        assert_eq!(width("cafe\u{301}"), 4);
    }
    #[test]
    fn groups_are_counted_as_the_console_draws_them() {
        // measured: Windows Terminal 1.25, then the console of Windows 11
        for (text, joined, apart) in [
            ("\u{2705}", 2, 2),
            ("\u{2b50}", 2, 2),
            ("\u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467}", 2, 8),
            ("\u{1F1F8}\u{1F1EA}", 2, 4),
            ("\u{1F1F8}\u{1F1EA}\u{1F1F8}\u{1F1EA}", 4, 8),
            ("\u{1F44D}\u{1F3FD}", 2, 4),
            ("\u{2764}", 1, 1),
            ("\u{2764}\u{fe0f}", 2, 2),
            ("1\u{fe0f}\u{20e3}", 2, 3),
            ("\u{0e01}\u{0e34}\u{0e19}", 2, 3),
            ("e\u{301}", 1, 2),
            ("\u{1112}\u{1161}\u{11ab}", 2, 4),
            ("\u{6f22}\u{200d}\u{6f22}", 4, 5),
            ("\u{2026}\u{2500}\u{3b1}", 3, 3),
        ] {
            assert_eq!((width(text), extent(text.chars(), 0, 80, false)), (joined, apart), "{text}");
        }
        // a wide character does not fit in the last cell
        assert_eq!(extent("ab\u{6f22}".chars(), 77, 80, true), 5);
        assert_eq!(extent("a\u{6f22}".chars(), 77, 80, true), 3);
        for table in [WIDE, NONE] {
            assert!(table.windows(2).all(|w| w[0].1 < w[1].0) && table.iter().all(|r| r.0 <= r.1));
        }
    }
}
