//! less: text a screen at a time.

use super::regex::Regex;
use super::*;

/// A line as the screen shows it: tabs as blanks, control characters as ^X.
fn display(line: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    for c in line.chars() {
        match c {
            '\t' => {
                out.push(' ');
                while out.len() % 8 != 0 {
                    out.push(' ');
                }
            }
            '\x1b' => out.extend(['E', 'S', 'C']),
            c if (c as u32) < 0x20 => {
                out.push('^');
                out.push(char::from(c as u8 + 0x40));
            }
            c => out.push(c),
        }
    }
    out
}

struct Pager {
    lines: Vec<Vec<char>>,
    /// screen rows: (line, first character, one past the last)
    rows: Vec<(usize, usize, usize)>,
    top: usize,
    width: usize,
    height: usize,
    numbers: bool,
    chop: bool,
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
            if self.chop || line.len() <= usable {
                self.rows.push((k, 0, line.len().min(usable)));
                continue;
            }
            let mut from = 0;
            while from < line.len() {
                let to = (from + usable).min(line.len());
                self.rows.push((k, from, to));
                from = to;
            }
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

    fn draw(&mut self) {
        self.layout();
        let mut s = String::from("\x1b[H");
        for row in self.top..self.top + self.page() {
            if let Some(&(k, from, to)) = self.rows.get(row) {
                if self.numbers {
                    s.push_str(&if from == 0 { format!("{:>7} ", k + 1) } else { " ".repeat(8) });
                }
                let line = &self.lines[k];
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
                for (i, &c) in line[from..to].iter().enumerate() {
                    let i = from + i;
                    if marks.iter().any(|m| m.0 == i) {
                        s.push_str("\x1b[7m");
                    }
                    s.push(c);
                    if marks.iter().any(|m| m.1 == i + 1) {
                        s.push_str("\x1b[27m");
                    }
                }
                s.push_str("\x1b[27m");
            } else {
                s.push('~');
            }
            s.push_str("\x1b[K\r\n");
        }
        let status = if !self.message.is_empty() {
            std::mem::take(&mut self.message)
        } else if self.top >= self.last_top() {
            "(END)".to_string()
        } else {
            ":".to_string()
        };
        s.push_str(&if status == ":" { ":\x1b[K".to_string() } else { format!("\x1b[7m{status}\x1b[27m\x1b[K") });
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
            (here + 1..self.lines.len()).find(|&k| re.find(&self.lines[k], 0).is_some())
        } else {
            (0..here).rev().find(|&k| re.find(&self.lines[k], 0).is_some())
        };
        match hit {
            Some(k) => self.top = self.rows.iter().position(|r| r.0 == k).unwrap_or(self.top).min(self.last_top()),
            None => self.message = "Pattern not found".to_string(),
        }
    }
}

/// One key: (the character it types, its virtual-key code). `None` when the console went away.
pub fn key(h: HANDLE) -> Option<(char, u16)> {
    loop {
        let mut rec: INPUT_RECORD = unsafe { std::mem::zeroed() };
        let mut n = 0u32;
        if unsafe { ReadConsoleInputW(h, &mut rec, 1, &mut n) } == 0 || n == 0 {
            return None;
        }
        if rec.EventType == 4 {
            // the window changed size
            return Some(('\0', 0));
        }
        if rec.EventType == KEY_EVENT
            && rec.key.bKeyDown != 0
            && !matches!(rec.key.wVirtualKeyCode, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91)
        {
            return Some((char::from_u32(rec.key.uChar as u32).unwrap_or('\0'), rec.key.wVirtualKeyCode));
        }
    }
}

pub fn less(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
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
    let lines: Vec<Vec<char>> = text.lines().map(display).collect();
    let mut p = Pager {
        lines,
        rows: Vec::new(),
        top: 0,
        width: 0,
        height: 0,
        numbers: o.any(&["N", "LINE-NUMBERS"]),
        chop: o.any(&["S", "chop-long-lines"]),
        search: None,
        message: String::new(),
    };
    p.layout();
    if keys == INVALID_HANDLE_VALUE || p.rows.len() <= p.page() {
        // it all fits: no need to page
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
    io::out("\x1b[?1049h\x1b[?25l");
    loop {
        p.draw();
        let Some((c, vk)) = key(keys) else { break };
        let page = p.page() as isize;
        match (c, vk) {
            ('q' | 'Q' | '\x03', _) => break,
            (' ' | 'f' | '\x06', _) | (_, 0x22) => p.scroll(page),
            ('b' | '\x02', _) | (_, 0x21) => p.scroll(-page),
            ('j' | 'e' | '\r', _) | (_, 0x28) => p.scroll(1),
            ('k' | 'y', _) | (_, 0x26) => p.scroll(-1),
            ('d', _) => p.scroll(page / 2),
            ('u', _) => p.scroll(-page / 2),
            ('g' | '<', _) | (_, 0x24) => p.top = 0,
            ('G' | '>', _) | (_, 0x23) => p.top = p.last_top(),
            ('n', _) => p.find(true),
            ('N', _) => p.find(false),
            ('/' | '?', _) => {
                // the pattern is typed on the bottom line
                let mut typed = String::new();
                let entered = loop {
                    io::out(&format!("\x1b[{};1H{c}{typed}\x1b[K\x1b[?25h", p.height));
                    match key(keys) {
                        Some(('\r', _)) => break true,
                        Some(('\x1b' | '\x03', _)) | None => break false,
                        Some(('\x08', _)) => {
                            if typed.pop().is_none() {
                                break false;
                            }
                        }
                        Some((ch, _)) if ch >= ' ' => typed.push(ch),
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
    io::out("\x1b[?25h\x1b[?1049l");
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
        assert_eq!(display("a\tb").iter().collect::<String>(), "a       b");
        assert_eq!(display("\x01x\x1b[0m").iter().collect::<String>(), "^AxESC[0m");
    }
}
