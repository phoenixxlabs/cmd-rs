//! less: text a screen at a time.

use super::regex::Regex;
use super::*;
use crate::terminal::{joins, Meter};

/// A line as the screen shows it.
#[derive(Default)]
struct Line {
    text: Vec<char>,
    /// colours (with -R): the sequence, and the character it stands before
    colours: Vec<(usize, String)>,
}

/// The sequence at the beginning of `rest` if it sets colours and does nothing else. `rest` begins after its ESC.
fn colour(rest: &str) -> Option<&str> {
    let end = rest.strip_prefix('[')?.find(|c: char| !matches!(c, '0'..='9' | ';' | ':'))? + 1;
    rest[end..].starts_with('m').then(|| &rest[..=end])
}

/// Tabs as blanks, and whatever would move the terminal in letters: ^X, ESC, <U+202E>.
fn display(line: &str, raw: bool, joined: bool) -> Line {
    let mut out = Line { text: Vec::with_capacity(line.len()), ..Line::default() };
    let mut meter = Meter::new(joined);
    let mut used = 0;
    let mut chars = line.char_indices();
    while let Some((at, c)) = chars.next() {
        let from = out.text.len();
        match c {
            '\t' => out.text.extend(std::iter::repeat_n(' ', 8 - used % 8)),
            '\x1b' => match colour(&line[at + 1..]).filter(|_| raw) {
                Some(found) => {
                    out.colours.push((from, format!("\x1b{found}")));
                    chars.nth(found.len() - 1);
                }
                None => out.text.extend(['E', 'S', 'C']),
            },
            '\0'..='\x1f' | '\x7f' => out.text.extend(['^', char::from(c as u8 ^ 0x40)]),
            '\u{80}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                out.text.extend(format!("<U+{:04X}>", c as u32).chars())
            }
            c => out.text.push(c),
        }
        used += out.text[from..].iter().map(|c| meter.add(*c).0).sum::<usize>();
    }
    out
}

/// Where the rows of a line begin and end when each has `usable` cells. What belongs together stays together.
fn rows(text: &[char], usable: usize, joined: bool) -> Vec<(usize, usize)> {
    let mut meter = Meter::new(joined);
    let (mut from, mut used, mut start, mut group) = (0, 0, 0, 0);
    let mut out = Vec::new();
    for (i, c) in text.iter().enumerate() {
        let (cells, belongs) = meter.add(*c);
        if !belongs {
            (start, group) = (i, 0);
        }
        (used, group) = (used + cells, group + cells);
        if used > usable {
            // the whole character goes to the next row, unless it fills this one by itself
            let cut = if start > from { start } else { i };
            if cut > from {
                out.push((from, cut));
                used = if cut == start { group } else { cells };
                from = cut;
            }
        }
    }
    out.push((from, text.len()));
    out
}

struct Pager {
    lines: Vec<Line>,
    /// screen rows: (line, first character, one past the last)
    rows: Vec<(usize, usize, usize)>,
    top: usize,
    width: usize,
    height: usize,
    numbers: bool,
    chop: bool,
    joined: bool,
    search: Option<Regex>,
    message: String,
}

impl Pager {
    fn size() -> (usize, usize) {
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        if unsafe { GetConsoleScreenBufferInfo(io::stdout(), &mut info) } == 0 {
            return (80, 25);
        }
        (
            ((info.srWindow.right - info.srWindow.left + 1).max(20)) as usize,
            ((info.srWindow.bottom - info.srWindow.top + 1).max(3)) as usize,
        )
    }

    /// Lay the lines out again for the window as it is now. True when the layout changed.
    fn layout(&mut self) -> bool {
        let (w, h) = Self::size();
        if w == self.width && h == self.height && !self.rows.is_empty() {
            return false;
        }
        let at_line = self.rows.get(self.top).map_or(0, |r| r.0);
        (self.width, self.height) = (w, h);
        let usable = (w - if self.numbers { 8 } else { 0 }).max(1);
        self.rows.clear();
        for (k, line) in self.lines.iter().enumerate() {
            let parts = rows(&line.text, usable, self.joined);
            let shown = if self.chop { 1 } else { parts.len() };
            self.rows.extend(parts[..shown].iter().map(|(from, to)| (k, *from, *to)));
        }
        self.top = self.rows.iter().position(|r| r.0 >= at_line).unwrap_or(0);
        true
    }

    fn page(&self) -> usize {
        self.height - 1
    }

    fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(self.page())
    }

    fn scroll(&mut self, by: isize) {
        self.top = (self.top as isize + by).clamp(0, self.last_top() as isize) as usize;
    }

    fn row(&self, s: &mut String, (k, from, to): (usize, usize, usize)) {
        if self.numbers {
            s.push_str(&if from == 0 { format!("{:>7} ", k + 1) } else { " ".repeat(8) });
        }
        let Line { text: line, colours } = &self.lines[k];
        // matches of the last search, in reverse video
        let mut marks: Vec<(usize, usize)> = Vec::new();
        if let Some(re) = &self.search {
            let mut at = 0;
            while at <= line.len() {
                let Some(caps) = re.find(line, at) else { break };
                let (a, b) = caps[0].unwrap_or((at, at));
                if b > a {
                    marks.push((a, b));
                }
                at = b.max(a + 1);
            }
        }
        // a row goes on in the colours of the one before
        colours.iter().filter(|c| c.0 < from).for_each(|c| s.push_str(&c.1));
        let mut marked = false;
        for (i, shown) in line.iter().enumerate().take(to).skip(from) {
            let mut changed = false;
            for c in colours.iter().filter(|c| c.0 == i) {
                s.push_str(&c.1);
                changed = true;
            }
            let mark = marks.iter().any(|m| m.0 <= i && i < m.1);
            if mark && (!marked || changed) {
                s.push_str("\x1b[7m");
            } else if marked && !mark {
                s.push_str("\x1b[27m");
            }
            marked = mark;
            s.push(*shown);
        }
        s.push_str(if colours.is_empty() { "\x1b[27m" } else { "\x1b[m" });
    }

    fn draw(&mut self) {
        self.layout();
        // a row is wiped before it is written: the cursor waits in the last cell of a full one, and wiping
        // from there would take its last character
        let mut s = String::from("\x1b[H");
        for row in self.top..self.top + self.page() {
            s.push_str("\x1b[K");
            match self.rows.get(row) {
                Some(row) => self.row(&mut s, *row),
                None => s.push('~'),
            }
            s.push_str("\r\n");
        }
        let status = if !self.message.is_empty() {
            std::mem::take(&mut self.message)
        } else if self.top >= self.last_top() {
            "(END)".to_string()
        } else {
            ":".to_string()
        };
        s.push_str(&if status == ":" { "\x1b[K:".to_string() } else { format!("\x1b[K\x1b[7m{status}\x1b[27m") });
        io::out(&s);
    }

    /// Go to the next line (or the one before) that the search matches.
    fn find(&mut self, forward: bool) {
        let Some(re) = &self.search else {
            self.message = "No previous regular expression".to_string();
            return;
        };
        let here = self.rows.get(self.top).map_or(0, |r| r.0);
        let hit = if forward {
            (here + 1..self.lines.len()).find(|&k| re.find(&self.lines[k].text, 0).is_some())
        } else {
            (0..here).rev().find(|&k| re.find(&self.lines[k].text, 0).is_some())
        };
        match hit {
            Some(k) => self.top = self.rows.iter().position(|r| r.0 == k).unwrap_or(self.top).min(self.last_top()),
            None => self.message = "Pattern not found".to_string(),
        }
    }
}

/// One key: (the character it types, its virtual-key code). `None` when the console went away.
pub fn key(h: HANDLE) -> Option<(char, u16)> {
    counted(h).map(|k| k.0)
}

/// One key and how often it counts: one held down while nobody was reading comes once, with a number.
fn counted(h: HANDLE) -> Option<((char, u16), u16)> {
    let mut high = 0u16;
    loop {
        let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
        let mut n = 0u32;
        if unsafe { ReadConsoleInputW(h, &mut rec, 1, &mut n) } == 0 || n == 0 {
            return None;
        }
        if rec.EventType == 4 {
            // the window changed size
            return Some((('\0', 0), 1));
        }
        let k = rec.key;
        // letting go of Alt delivers a character typed by its number, or one the keyboard does not have
        let composed = k.bKeyDown == 0 && k.wVirtualKeyCode == 0x12 && k.uChar != 0;
        if rec.EventType != KEY_EVENT
            || (k.bKeyDown == 0 && !composed)
            || (k.uChar == 0 && matches!(k.wVirtualKeyCode, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91))
        {
            continue;
        }
        if matches!(k.uChar, 0xD800..=0xDBFF) {
            high = k.uChar;
            continue;
        }
        let c = char::decode_utf16([high, k.uChar].into_iter().filter(|u| *u != 0)).last().and_then(Result::ok).unwrap_or('\0');
        return Some(((c, k.wVirtualKeyCode), k.wRepeatCount.max(1)));
    }
}

pub fn less(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -F (leave at once when it all fits) and -i (only capitals in a pattern mind capitals) are always so
    let o = options!(
        cmd,
        tail,
        &[],
        Numbers::Flags,
        "N LINE-NUMBERS S chop-long-lines R RAW-CONTROL-CHARS X no-init F quit-if-one-screen i ignore-case"
    );
    let files = operands(&o.args);
    if files.is_empty() && io::is_console(io::stdin()) {
        return fail(cmd, "Missing filename (\"less --help\" for help)");
    }
    let mut data = Vec::new();
    let mut r = 0;
    for f in if files.is_empty() { vec!["-".to_string()] } else { files } {
        match text_of(&f) {
            Ok(d) => data.extend(d),
            Err(e) => r = fail(cmd, &e),
        }
    }
    let screen = io::stdout();
    let plain = |data: &[u8]| {
        Out::new().bytes(data);
    };
    // not a screen, or one that does not take escape sequences: just the text
    let mut old_out = 0u32;
    if unsafe { GetConsoleMode(screen, &mut old_out) } == 0
        || unsafe { SetConsoleMode(screen, old_out | ENABLE_VIRTUAL_TERMINAL_PROCESSING) } == 0
    {
        plain(&data);
        return r;
    }
    // the keys come from the console, even when the text came down a pipe
    let keys = unsafe {
        CreateFileW(w("CONIN$").as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, 0)
    };
    let text = decode(&data);
    let raw = o.any(&["R", "RAW-CONTROL-CHARS"]);
    let joined = text.is_ascii() || joins();
    let lines: Vec<Line> = text.lines().map(|l| display(l, raw, joined)).collect();
    let mut p = Pager {
        lines,
        rows: Vec::new(),
        top: 0,
        width: 0,
        height: 0,
        numbers: o.any(&["N", "LINE-NUMBERS"]),
        chop: o.any(&["S", "chop-long-lines"]),
        joined,
        search: None,
        message: String::new(),
    };
    p.layout();
    if keys == INVALID_HANDLE_VALUE || p.rows.len() <= p.page() {
        // it all fits: no need to page. Text that is safe to print as it is stays as it is
        let safe = |c: char| {
            matches!(c, '\t' | '\r' | '\n') || !(c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        };
        if p.numbers || p.chop || !text.chars().all(safe) {
            let mut s = String::new();
            for row in &p.rows {
                p.row(&mut s, *row);
                // a line that goes on does so by itself where the row is full
                s.push_str("\r\n");
            }
            io::out(&s);
            data.clear();
        }
        unsafe {
            SetConsoleMode(screen, old_out);
            if keys != INVALID_HANDLE_VALUE {
                CloseHandle(keys);
            }
        }
        plain(&data);
        return r;
    }
    let mut old_in = 0u32;
    unsafe {
        GetConsoleMode(keys, &mut old_in);
        // keys one at a time, Ctrl+C as a key, and word of the window changing size
        SetConsoleMode(keys, 0x8);
    }
    // -X: on the screen itself, under what is there, and it stays when less is left
    let stay = o.any(&["X", "no-init"]);
    io::out(&if stay { "\r\n".repeat(p.height) } else { "\x1b[?1049h".to_string() });
    io::out("\x1b[?25l");
    loop {
        p.draw();
        let Some(((c, vk), times)) = counted(keys) else { break };
        let page = p.page() as isize;
        let times = times as isize;
        match (c, vk) {
            ('q' | 'Q' | '\x03', _) => break,
            (' ' | 'f' | '\x06', _) | (_, 0x22) => p.scroll(page * times),
            ('b' | '\x02', _) | (_, 0x21) => p.scroll(-page * times),
            ('j' | 'e' | '\r', _) | (_, 0x28) => p.scroll(times),
            ('k' | 'y', _) | (_, 0x26) => p.scroll(-times),
            ('d', _) => p.scroll(page / 2 * times),
            ('u', _) => p.scroll(-page / 2 * times),
            ('g' | '<', _) | (_, 0x24) => p.top = 0,
            ('G' | '>', _) | (_, 0x23) => p.top = p.last_top(),
            ('n', _) => (0..times).for_each(|_| p.find(true)),
            ('N', _) => (0..times).for_each(|_| p.find(false)),
            ('/' | '?', _) => {
                // the pattern is typed on the bottom line
                let mut typed = String::new();
                let entered = loop {
                    // the end of a long one, as the line must not go on below
                    let shown: String = typed.chars().skip(typed.chars().count().saturating_sub(p.width / 2 - 2)).collect();
                    io::out(&format!("\x1b[{};1H\x1b[K{c}{shown}\x1b[?25h", p.height));
                    match counted(keys) {
                        Some((('\r', _), _)) => break true,
                        Some((('\x1b' | '\x03', _), _)) | None => break false,
                        Some((('\x08', _), n)) => {
                            if typed.is_empty() {
                                break false;
                            }
                            typed = typed.chars().take(typed.chars().count().saturating_sub(n as usize)).collect();
                        }
                        Some(((ch, _), n)) if !ch.is_control() => typed.extend(std::iter::repeat_n(ch, n as usize)),
                        _ => {}
                    }
                };
                io::out("\x1b[?25l");
                if entered && !typed.is_empty() {
                    // capitals in the pattern make the search mind them
                    match Regex::new(&typed, true, !typed.chars().any(char::is_uppercase)) {
                        Ok(re) => {
                            p.search = Some(re);
                            p.find(c == '/');
                        }
                        Err(e) => p.message = e,
                    }
                } else if entered {
                    p.find(c == '/');
                }
            }
            _ => {}
        }
    }
    io::out(if stay { "\x1b[?25h\r\x1b[K" } else { "\x1b[?25h\x1b[?1049l" });
    unsafe {
        SetConsoleMode(keys, old_in);
        CloseHandle(keys);
        SetConsoleMode(screen, old_out);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_text() {
        let show = |line: &str| display(line, false, true).text.into_iter().collect::<String>();
        assert_eq!(show("a\tb"), "a       b");
        assert_eq!(show("\u{6f22}\tb"), "\u{6f22}      b");
        assert_eq!(show("\x01x\x1b[0m\x7f\u{9b}\u{202e}"), "^AxESC[0m^?<U+009B><U+202E>");
        let line = display("a\x1b[1;31mb\tc\x1b[m\x1b[2J", true, true);
        assert_eq!(line.text.iter().collect::<String>(), "ab      cESC[2J");
        assert_eq!(line.colours, [(1, "\x1b[1;31m".to_string()), (9, "\x1b[m".to_string())]);
    }

    #[test]
    fn rows_are_counted_in_cells() {
        let cut = |text: &str, joined| {
            let text: Vec<char> = text.chars().collect();
            rows(&text, 4, joined).into_iter().map(|(a, b)| text[a..b].iter().collect::<String>()).collect::<Vec<_>>()
        };
        assert_eq!(cut("", true), [""]);
        assert_eq!(cut("abcd", true), ["abcd"]);
        assert_eq!(cut("abcdefghi", true), ["abcd", "efgh", "i"]);
        assert_eq!(cut("a\u{6f22}\u{6f22}b", true), ["a\u{6f22}", "\u{6f22}b"]);
        assert_eq!(cut("abce\u{301}f", true), ["abce\u{301}", "f"]);
        assert_eq!(cut("abce\u{301}f", false), ["abc", "e\u{301}f"]);
        // an emoji of more cells than a row has is cut after all
        assert_eq!(cut("\u{1F468}\u{200d}\u{1F469}x", false).concat(), "\u{1F468}\u{200d}\u{1F469}x");
    }
}
