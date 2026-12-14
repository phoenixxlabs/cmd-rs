//! Console presentation. Measure unstyled text, then apply colour to complete fields.
use crate::unix::Out;
use crate::{io, win::*};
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

// Approximate console cell widths for combining marks, CJK and emoji.
fn cells(c: char) -> usize {
    match c as u32 {
        0x300..=0x36f | 0xfe00..=0xfe0f | 0x200d => 0,
        0x1100..=0x115f
        | 0x2e80..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe6f
        | 0xff01..=0xff60
        | 0x1f300..=0x1faff
        | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}
pub fn width(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.chars().map(cells).sum()
    }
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
}
