//! The interpreter: runs parsed commands, redirection, pipes, programs and batch files.

use crate::builtin;
use crate::expand::{parse_int, strip_quotes, time_string};
use crate::io::{self, errln, out};
use crate::parse::*;
use crate::win::*;
use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set by Ctrl+C / Ctrl+Break; looked at between commands.
pub static CTRL_C: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn ctrl_handler(kind: u32) -> BOOL {
    if kind <= 1 {
        CTRL_C.store(true, Ordering::SeqCst);
        return 1;
    }
    0
}

pub fn install_ctrl_handler() {
    unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), 1) };
}

pub enum Unwind {
    Goto,
    /// `exit /b`, `goto :eof`, or control handed to another batch file
    EndBatch,
    Exit(i32),
    /// syntax error or Ctrl+C: every running batch file stops
    Abort,
}

/// What SETLOCAL remembers.
pub struct Local {
    pub env: Vec<u16>,
    pub cwd: String,
    pub ext: bool,
    pub delayed: bool,
}

pub struct Batch {
    /// A failed GOTO closes this frame before the rest of its line runs.
    pub jump_failed: bool,
    pub path: String,
    pub data: Rc<Vec<u8>>,
    pub stamp: (u64, u64),
    pub checked: u64,
    pub pos: usize,
    pub args: Vec<String>,
    pub raw_args: String,
    pub locals: Vec<Local>,
    /// `.cmd` rather than `.bat`: SET, PATH, PROMPT... always set ERRORLEVEL
    pub cmd_ext: bool,
    /// the file was deleted while it ran
    pub lost: bool,
    pub shifted_zero: bool,
    // An un-CALLed batch replaces the source of future lines, not the
    // remainder of the command already parsed on this line.
    chained: bool,
    // Direct transfers from a CALL :label inherit the label in the next file.
    label: Option<String>,
    direct_line: bool,
    retained: Vec<Saved>,
}

impl Batch {
    pub fn arg(&self, n: usize) -> &str {
        self.args.get(n).map(|s| s.as_str()).unwrap_or("")
    }
}

pub struct Shell {
    pub(crate) largest_cache: Option<crate::unix::largest::Cache>,
    pub echo: bool,
    pub ext: bool,
    pub delayed: bool,
    pub errorlevel: i32,
    pub batch: Vec<Batch>,
    pub for_vars: Vec<(char, String)>,
    /// Where the variables of the running batch file or label start. Those of the loop that called it are
    /// seen only inside a loop of its own (`for %%. in (.) do echo %%i`).
    pub for_base: usize,
    pub dir_stack: Vec<(String, Option<crate::builtin::network::Drive>)>,
    /// Linux-style conveniences are active for the command being run.
    pub bridge: bool,
    /// 0 never, 1 for commands typed at the prompt (default), 2 everywhere
    pub bridge_mode: u8,
    /// This child writes to a pipe ending in a comment, with no reader.
    pub pipe_to_rem: bool,
    pub unwind: Option<Unwind>,
    pub self_exe: String,
    pub(crate) startup_environment: Vec<u16>,
    /// processor time the programs waited for so far have used: (user, kernel), in units of 100 ns
    pub child_times: (u64, u64),
    /// a window that is typed into and dressed as a Linux terminal is: welcome, coloured prompt, own editor
    pub fancy: bool,
    /// the lines typed, where the editor here reads them (the console keeps its own otherwise)
    pub history: Vec<String>,
    pub recovery: crate::recovery::Recovery,
    pub cmdline: String,
    pub prev_dir: Option<String>,
    pub rng: Cell<u32>,
    pub default_attr: u16,
    /// CLS just ran: no blank line before the next prompt.
    pub no_newline: bool,
    pub verify: bool,
    /// The next batch file is entered with CALL: control comes back afterwards.
    pub calling: bool,
    /// started by a batch file for a side of a pipe or a FOR /F (the internal switch /SCRIPT)
    pub scripted: bool,
    /// Something may have written to disk since the running batch file was last checked for edits.
    pub fs_touched: bool,
    pub cp: u32,
    pub extra: [HANDLE; 10],
    /// A prompt is being shown (not /C).
    pub interactive: bool,
    /// What the FOR loop being run will return: its last body's result.
    pub loop_ret: i32,
    /// /Q: commands are never echoed, whatever ECHO says (ECHO still decides whether the prompt shows).
    pub quiet: bool,
    /// Commands are being read from a file or pipe at the prompt: cmd then says nothing about syntax errors.
    pub silent_syntax: bool,
    /// Ctrl+C stopped the command typed at the prompt.
    pub interrupted: bool,
}

/// Split batch arguments: blanks, `,` `;` `=` separate; quotes group and are kept.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut inq = false;
    for c in s.chars() {
        if c == '"' {
            inq = !inq;
            cur.push(c);
        } else if !inq && is_delim(c) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The options of FOR /F: `eol=c skip=n delims=xyz tokens=1,2,5-7* usebackq`.
struct LineOpts {
    eol: Option<char>,
    skip: usize,
    delims: Vec<char>,
    tokens: Vec<usize>,
    rest: bool,
    backq: bool,
}

impl LineOpts {
    /// The error is what is left of the options from the point where they stop making sense.
    fn parse(opts: &str) -> Result<LineOpts, &str> {
        let mut o = LineOpts { eol: Some(';'), skip: 0, delims: vec![' ', '\t'], tokens: vec![1], rest: false, backq: false };
        let mut left = opts;
        loop {
            left = left.trim_start_matches([' ', '\t']);
            if left.is_empty() {
                return Ok(o);
            }
            let after = |word: &str| left.get(..word.len()).filter(|s| s.eq_ignore_ascii_case(word)).map(|_| &left[word.len()..]);
            if let Some(t) = after("eol=") {
                o.eol = t.chars().next();
                left = &t[o.eol.map_or(0, char::len_utf8)..];
            } else if let Some(t) = after("skip=") {
                let (n, t) = Self::number(t)?;
                o.skip = n;
                left = t;
            } else if let Some(t) = after("delims=") {
                // everything up to the next blank; a blank that ends the options is a delimiter too
                let end = t.char_indices().find(|&(i, c)| c == ' ' && i + 1 < t.len()).map_or(t.len(), |(i, _)| i);
                o.delims = t[..end].chars().collect();
                left = &t[end..];
            } else if let Some(t) = after("tokens=") {
                left = o.positions(t)?;
            } else if let Some(t) = after("useback") {
                o.backq = true;
                left = t.strip_prefix(['q', 'Q']).unwrap_or(t);
            } else {
                return Err(left);
            }
        }
    }

    /// A count above zero, read as C does: blanks in front, then decimal, `0x` or octal.
    fn number(t: &str) -> Result<(usize, &str), &str> {
        let d = t.trim_start_matches([' ', '\t']);
        let digits = d.strip_prefix(['+', '-']).unwrap_or(d);
        let (radix, body) = match digits.as_bytes() {
            [b'0', b'x' | b'X', ..] => (16, &digits[2..]),
            [b'0', ..] => (8, digits),
            _ => (10, digits),
        };
        let end = body.find(|c: char| !c.is_digit(radix)).unwrap_or(body.len());
        if end == 0 {
            return Err(t);
        }
        let n = usize::from_str_radix(&body[..end], radix).unwrap_or(usize::MAX).min(i32::MAX as usize);
        if n == 0 || d.starts_with('-') {
            return Err(&body[end..]);
        }
        Ok((n, &body[end..]))
    }

    fn positions<'t>(&mut self, mut t: &'t str) -> Result<&'t str, &'t str> {
        (self.tokens, self.rest) = (Vec::new(), false);
        while !t.is_empty() {
            if let Some(end) = t.strip_prefix('*') {
                self.rest = true;
                t = end;
                break;
            }
            let (from, left) = Self::number(t)?;
            let (to, left) = match left.strip_prefix('-') {
                Some(end) => Self::number(end)?,
                None => (from, left),
            };
            // cmd can hold 31, and passes over a range that runs further or backwards
            if to <= 31 {
                self.tokens.extend(from..=to);
            }
            t = left;
            if let Some(next) = t.strip_prefix(',') {
                t = next;
            } else if !t.starts_with('*') {
                break;
            }
        }
        Ok(t)
    }
}

/// What is said about a `%~` that names no argument. `rest` is the line from there on.
pub fn bad_operator(rest: &str) -> String {
    format!(
        "The following usage of the path operator in batch-parameter\r\nsubstitution is invalid: {rest}\r\n\r\nFor valid formats type CALL /? or FOR /?"
    )
}

/// How much of the stack nested CALLs may fill before they are taken for endless recursion. It allows
/// some three times the depth cmd.exe reaches, and leaves half of the stack (see build.rs) to the command
/// that runs at the bottom.
const CALL_STACK: usize = 4 << 20;

pub fn console_cp() -> u32 {
    match unsafe { GetConsoleOutputCP() } {
        0 => 437,
        cp => cp,
    }
}

/// 2 = GUI program, 3 = console program, 0 = unknown.
fn pe_subsystem(path: &str) -> u16 {
    unsafe {
        let h = CreateFileW(w(path).as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, null(), OPEN_EXISTING, 0, 0);
        if h == INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut buf = [0u8; 1024];
        let mut n = 0u32;
        ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut());
        let mut sub = 0;
        if n >= 0x40 && buf[0] == b'M' && buf[1] == b'Z' {
            let pe = u32::from_le_bytes([buf[0x3C], buf[0x3D], buf[0x3E], buf[0x3F]]) as usize;
            let mut hdr = [0u8; 0x60];
            let mut got = 0u32;
            if SetFilePointerEx(h, pe as i64, null_mut(), FILE_BEGIN) != 0
                && ReadFile(h, hdr.as_mut_ptr(), hdr.len() as u32, &mut got, null_mut()) != 0
                && got as usize >= 0x5E
                && &hdr[..4] == b"PE\0\0"
            {
                sub = u16::from_le_bytes([hdr[0x5C], hdr[0x5D]]);
            }
        }
        CloseHandle(h);
        sub
    }
}

pub struct Saved(Vec<(u8, HANDLE)>);

impl Shell {
    pub fn new() -> Shell {
        let mut exe = [0u16; 600];
        let n = unsafe { GetModuleFileNameW(0, exe.as_mut_ptr(), exe.len() as u32) } as usize;
        let mut seed = 0i64;
        unsafe { QueryPerformanceCounter(&mut seed) };
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        let attr = if unsafe { GetConsoleScreenBufferInfo(io::stdout(), &mut info) } != 0 { info.wAttributes } else { 7 };
        Shell {
            largest_cache: None,
            echo: true,
            ext: true,
            delayed: false,
            errorlevel: 0,
            batch: Vec::new(),
            for_vars: Vec::new(),
            for_base: 0,
            dir_stack: Vec::new(),
            bridge: false,
            bridge_mode: 1,
            pipe_to_rem: false,
            unwind: None,
            startup_environment: env_block(),
            self_exe: String::from_utf16_lossy(&exe[..n]),
            child_times: (0, 0),
            fancy: false,
            history: Vec::new(),
            recovery: crate::recovery::Recovery::default(),
            cmdline: unsafe { from_wptr(GetCommandLineW()) },
            prev_dir: None,
            rng: Cell::new(seed as u32 ^ unsafe { GetCurrentProcessId() }),
            default_attr: attr,
            no_newline: false,
            verify: false,
            calling: false,
            scripted: false,
            fs_touched: false,
            cp: console_cp(),
            extra: [INVALID_HANDLE_VALUE; 10],
            interactive: false,
            loop_ret: 0,
            quiet: false,
            silent_syntax: false,
            interrupted: false,
        }
    }

    /// `%RANDOM%`: 0..32767.
    pub fn random(&self) -> u32 {
        let s = self.rng.get().wrapping_mul(214013).wrapping_add(2531011);
        self.rng.set(s);
        (s >> 16) & 0x7FFF
    }

    pub fn in_batch(&self) -> bool {
        !self.batch.is_empty()
    }

    pub fn prompt(&self) -> String {
        let fmt = get_env("PROMPT").unwrap_or_else(|| "$P$G".to_string());
        let mut s = String::with_capacity(64);
        let mut it = fmt.chars();
        while let Some(c) = it.next() {
            if c != '$' {
                s.push(c);
                continue;
            }
            let Some(code) = it.next() else { break };
            match code.to_ascii_uppercase() {
                'A' => s.push('&'),
                'B' => s.push('|'),
                'C' => s.push('('),
                'D' => s.push_str(&crate::expand::date_with_day(&now())),
                'E' => s.push('\x1b'),
                'F' => s.push(')'),
                'G' => s.push('>'),
                'H' => s.push_str("\x08 \x08"),
                'L' => s.push('<'),
                'N' => s.push_str(&cwd().chars().take(1).collect::<String>()),
                'P' => s.push_str(&cwd()),
                'Q' => s.push('='),
                'S' => s.push(' '),
                'T' => s.push_str(&time_string(&now())),
                'V' => s.push_str(&format!("Microsoft Windows [Version {}]", windows_version())),
                '_' => s.push_str("\r\n"),
                '$' => s.push('$'),
                '+' => s.push_str(&"+".repeat(self.dir_stack.len())),
                _ => {}
            }
        }
        s
    }

    // ---- handles and redirection -----------------------------------------------------------------

    pub fn fd(&self, n: u8) -> HANDLE {
        match n {
            0 => io::stdin(),
            1 => io::stdout(),
            2 => io::stderr(),
            n => self.extra[n as usize % 10],
        }
    }
    fn set_fd(&mut self, n: u8, h: HANDLE) {
        unsafe {
            match n {
                0 => {
                    SetStdHandle(STD_INPUT_HANDLE, h);
                }
                1 => {
                    SetStdHandle(STD_OUTPUT_HANDLE, h);
                }
                2 => {
                    SetStdHandle(STD_ERROR_HANDLE, h);
                }
                n => self.extra[n as usize % 10] = h,
            }
        }
    }

    /// Open the targets and swap them in. On failure the error is printed and nothing is changed.
    pub fn redirect(&mut self, redirs: &[Redir]) -> Result<Saved, ()> {
        let mut saved = Vec::new();
        for (i, r) in redirs.iter().enumerate() {
            // CMD resolves duplicate descriptors before opening any target.
            if redirs[i + 1..].iter().any(|later| later.fd == r.fd) {
                continue;
            }
            let sa = inheritable();
            let h = match &r.kind {
                RKind::Dup(m) => {
                    let src = self.fd(*m);
                    let mut dup = INVALID_HANDLE_VALUE;
                    let me = unsafe { GetCurrentProcess() };
                    if src == INVALID_HANDLE_VALUE
                        || src == 0
                        || unsafe { DuplicateHandle(me, src, me, &mut dup, 0, 1, DUPLICATE_SAME_ACCESS) } == 0
                    {
                        errln(&format!("The handle could not be duplicated\r\nduring redirection of handle {}.", r.fd));
                        INVALID_HANDLE_VALUE
                    } else {
                        dup
                    }
                }
                kind => {
                    let mut target = strip_quotes(&self.late(&r.target));
                    if self.bridge && target.eq_ignore_ascii_case("/dev/null") {
                        target = "nul".into();
                    }
                    let wt = w(&target);
                    let h = unsafe {
                        match kind {
                            RKind::In => CreateFileW(
                                wt.as_ptr(),
                                GENERIC_READ,
                                FILE_SHARE_READ | FILE_SHARE_WRITE,
                                &sa,
                                OPEN_EXISTING,
                                FILE_ATTRIBUTE_NORMAL,
                                0,
                            ),
                            RKind::Append => {
                                let h =
                                    CreateFileW(wt.as_ptr(), GENERIC_WRITE, FILE_SHARE_READ, &sa, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, 0);
                                if h != INVALID_HANDLE_VALUE {
                                    SetFilePointerEx(h, 0, null_mut(), FILE_END);
                                }
                                h
                            }
                            _ => CreateFileW(wt.as_ptr(), GENERIC_WRITE, FILE_SHARE_READ, &sa, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, 0),
                        }
                    };
                    if h == INVALID_HANDLE_VALUE {
                        errln(&error_text(last_error()));
                    } else if *kind != RKind::In {
                        self.fs_touched = true;
                    }
                    h
                }
            };
            if h == INVALID_HANDLE_VALUE {
                self.restore(Saved(saved));
                return Err(());
            }
            saved.push((r.fd, self.fd(r.fd)));
            self.set_fd(r.fd, h);
        }
        Ok(Saved(saved))
    }

    pub fn restore(&mut self, saved: Saved) {
        for (fd, old) in saved.0.into_iter().rev() {
            let cur = self.fd(fd);
            self.set_fd(fd, old);
            unsafe { CloseHandle(cur) };
        }
    }

    // If a nested transfer retained handles, the enclosing redirect must
    // stay below them. Unwind all of them in reverse order at frame exit.
    fn finish_redirect(&mut self, saved: Saved, prior: usize) {
        if saved.0.is_empty() {
            return;
        }
        if let Some(b) = self.batch.last_mut().filter(|b| b.retained.len() > prior) {
            b.retained.insert(prior, saved);
        } else {
            self.restore(saved);
        }
    }

    // ---- running commands ------------------------------------------------------------------------

    pub fn exec(&mut self, n: &Node) -> i32 {
        if self.unwind.is_some() {
            return 1;
        }
        match n {
            Node::Simple(c) => self.exec_simple(c),
            Node::Block(cmds, redirs) => {
                let prior = self.batch.last().map_or(0, |b| b.retained.len());
                let Ok(saved) = self.redirect(redirs) else {
                    self.errorlevel = 1;
                    return 1;
                };
                let mut r = 0;
                for (k, c) in cmds.iter().enumerate() {
                    r = self.exec(c);
                    if self.unwind.is_some() {
                        if k + 1 < cmds.len() {
                            r = self.passed_over(r);
                        }
                        break;
                    }
                }
                self.finish_redirect(saved, prior);
                r
            }
            Node::Seq(a, b) => {
                let r = self.exec(a);
                if self.unwind.is_some() {
                    return self.passed_over(r);
                }
                self.exec(b)
            }
            Node::Quiet(inner) => self.exec(inner),
            Node::And(a, b) => {
                let r = self.exec(a);
                if r == 0 && self.unwind.is_none() {
                    self.exec(b)
                } else {
                    r
                }
            }
            Node::Or(a, b) => {
                let r = self.exec(a);
                if r != 0 && self.unwind.is_none() {
                    // `||` is where a failing built-in's result becomes ERRORLEVEL
                    self.errorlevel = r;
                    self.exec(b)
                } else if r != 0 {
                    self.passed_over(r)
                } else {
                    r
                }
            }
            Node::Pipe(_, _) => self.exec_pipe(n),
            Node::If(f) => self.exec_if(f),
            Node::For(f) => self.exec_for(f),
        }
    }

    /// What a statement returns when EXIT /B ended the batch file before all of it was done: commands that
    /// are passed over count as successes, so `exit /b 1 & rem` makes `cmd /c` return 0. ERRORLEVEL is set
    /// all the same, and is what CALL goes by.
    fn passed_over(&self, r: i32) -> i32 {
        if matches!(self.unwind, Some(Unwind::EndBatch)) {
            0
        } else {
            r
        }
    }

    /// What CALL returns for a batch file or label that ran: ERRORLEVEL, whatever its last command made of
    /// itself. `call build.bat || goto failed` depends on it.
    fn call_result(&self, r: i32) -> i32 {
        if matches!(self.unwind, Some(Unwind::Abort | Unwind::Exit(_))) {
            r
        } else {
            self.errorlevel
        }
    }

    fn exec_simple(&mut self, c: &Simple) -> i32 {
        // The CALL command has already undergone delayed expansion before
        // its second percent-expansion pass. Do not rescan new exclamation marks.
        let mut name = if self.calling { c.name.clone() } else { self.late(&c.name) };
        let mut tail = if self.calling { c.tail.clone() } else { self.late(&c.tail) };
        if name != c.name {
            // a variable that held "command arguments" is split again where the command ends
            let mut inq = false;
            let cut = name.char_indices().find(|&(_, ch)| {
                if ch == '"' {
                    inq = !inq;
                }
                !inq && is_delim(ch)
            });
            if let Some((i, _)) = cut {
                tail = format!("{}{}", &name[i..], tail);
                name.truncate(i);
            }
        }
        let Ok(saved) = self.redirect(&c.redirs) else {
            self.errorlevel = 1;
            return 1;
        };
        let prior = self.batch.last().map_or(0, |b| b.retained.len());
        let r = if name.is_empty() { 0 } else { self.run_command(&name, &tail) };
        let depth = self.batch.len();
        if !saved.0.is_empty() && depth >= 2 && self.batch.last().is_some_and(|b| b.chained && b.direct_line && b.label.is_some()) {
            self.batch[depth - 2].retained.push(saved);
        } else {
            self.finish_redirect(saved, prior);
        }
        r
    }

    /// A command name and the raw text after it: drive change, built-in, batch file or program.
    pub fn run_command(&mut self, name: &str, tail: &str) -> i32 {
        let bare = strip_quotes(name);
        // "D:" switches drive
        let b = bare.as_bytes();
        if b.len() == 2 && b[1] == b':' && b[0].is_ascii_alphabetic() && !name.contains('"') {
            return builtin::change_drive(self, b[0] as char);
        }
        // (a label is only a label unquoted: `":x"` is asked for as a drive, as `1:` is)
        let quoted_label = b.first() == Some(&b':') && name.contains('"');
        if quoted_label || b.len() >= 2 && b[1] == b':' && b[0].is_ascii() && !b[0].is_ascii_alphabetic() && !name.contains('"') {
            errln(&error_text(ERROR_INVALID_DRIVE)); // `1:`, and `::` where a command is wanted
            if self.calling {
                self.errorlevel = 1;
            }
            return 1;
        }
        if b.first() == Some(&b':') {
            return 0; // `a && :x`: a label is nothing to run
        }
        if self.bridge {
            // session.cmd is also the explicit launcher for /session. Keep that
            // name available, and reserve the bare word only at our own prompt.
            if self.fancy && self.interactive && self.batch.is_empty() && name.eq_ignore_ascii_case("session") {
                if let Some(result) = crate::unix::run(self, name, tail) {
                    return result;
                }
            }
            // find . -name x, sort -n, date +%F: a Windows name given plainly Unix arguments
            if let Some(r) = crate::unix::takes_over(self, name, tail) {
                return r;
            }
        }
        if builtin::control_help(name, tail, self.ext, self.fancy && self.interactive && self.batch.is_empty()) {
            return 0;
        }
        // COLOR, ASSOC and FTYPE are commands only while command extensions are on
        if let Some((cmd, suffix)) = builtin::find(name).filter(|(c, _)| self.ext || !matches!(c.name, "color" | "assoc" | "ftype")) {
            let mut args = String::with_capacity(suffix.len() + tail.len());
            args.push_str(suffix);
            args.push_str(tail);
            return builtin::run(self, cmd, &args);
        }
        self.run_external(name, tail)
    }

    pub fn pathext() -> Vec<String> {
        let v = get_env("PATHEXT").filter(|s| !s.is_empty()).unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string());
        if v.starts_with(';') {
            return Vec::new();
        }
        v.split(';').filter(|e| !e.is_empty()).map(|e| e.to_string()).collect()
    }

    /// Find what a command name refers to, the way cmd searches: the current folder, then PATH, trying
    /// the name as given (if it has an extension) and then with each PATHEXT extension.
    pub fn find_program(&self, name: &str) -> Option<String> {
        let name = strip_quotes(name);
        let name = name.trim_end_matches(' ');
        if name.is_empty() {
            return None;
        }
        let companion = if self.ember() { crate::ember::alias(name).and_then(crate::ember::App::path) } else { None };
        if companion.is_some() && crate::ember::stands_in(name) {
            return companion;
        }
        Self::search_program(name).or(companion).or_else(|| {
            // a shell is always to be had, whatever PATH and PATHEXT are
            let shell = name.eq_ignore_ascii_case("cmd") || name.eq_ignore_ascii_case("cmd.exe");
            get_env("ComSpec").filter(|path| shell && is_file(path))
        })
    }

    /// Do names and documents go to the programs of the Ember desktop? At its prompts and for what it runs
    /// with /C, but never for what a batch file does, nor where this shell stands in for cmd.exe.
    pub fn ember(&self) -> bool {
        crate::ember::enabled() && (self.bridge_mode >= 2 || self.bridge_mode == 1 && !self.in_batch() && !self.scripted)
    }

    /// The internal switches a child shell needs to go on as this one does.
    fn child_switches(&self) -> String {
        let script = crate::ember::enabled() && self.bridge_mode == 1 && !self.ember();
        format!("{}{}", if self.bridge { " /BRIDGE" } else { "" }, if script { " /SCRIPT" } else { "" })
    }

    fn search_program(name: &str) -> Option<String> {
        let exts = Self::pathext();
        let file_part = name.rsplit(['\\', '/']).next().unwrap_or(name);
        let has_ext = file_part.rfind('.').is_some_and(|i| i + 1 < file_part.len());
        let try_at = |base: &str| -> Option<String> {
            if has_ext && is_file(base) {
                return Some(full_path(base));
            }
            let mut cand = String::with_capacity(base.len() + 5);
            for e in &exts {
                cand.clear();
                cand.push_str(base);
                cand.push_str(e);
                if is_file(&cand) {
                    return Some(full_path(&cand));
                }
            }
            None
        };
        if name.contains(['\\', '/']) || name.as_bytes().get(1) == Some(&b':') {
            return try_at(name);
        }
        if get_env("NoDefaultCurrentDirectoryInExePath").is_none() {
            if let Some(p) = try_at(name) {
                return Some(p);
            }
        }
        let path = get_env("PATH").unwrap_or_default();
        for dir in path.split(';') {
            let dir = dir.trim_matches('"');
            if dir.is_empty() {
                continue;
            }
            let base = if dir.ends_with('\\') { format!("{dir}{name}") } else { format!("{dir}\\{name}") };
            if let Some(p) = try_at(&base) {
                return Some(p);
            }
        }
        None
    }

    fn not_recognized(&mut self, name: &str) -> i32 {
        errln(&format!("'{name}' is not recognized as an internal or external command,\r\noperable program or batch file."));
        // through CALL the failure is reported as 1
        self.errorlevel = if self.calling { 1 } else { 9009 };
        1
    }

    fn missing_program(&mut self, name: &str, pipeline: bool) -> i32 {
        // A missing parent directory has a different diagnostic from a missing executable.
        let bare = strip_quotes(name);
        if bare.contains('\\') || bare.as_bytes().get(1..3) == Some(b":/") || (pipeline && bare.contains('/') && !bare.ends_with('/')) {
            let full = full_path(&bare);
            if let Some((parent, _)) = full.rsplit_once('\\').filter(|(p, _)| p.len() > 2) {
                let code = match attrs(parent) {
                    Some(a) if a & FILE_ATTRIBUTE_DIRECTORY == 0 && !bare.ends_with('\\') => Some(ERROR_DIRECTORY),
                    None if matches!(last_error(), ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => Some(ERROR_PATH_NOT_FOUND),
                    _ => None,
                };
                if let Some(code) = code {
                    errln(&error_text(code));
                    self.errorlevel = if self.calling { 1 } else { code as i32 };
                    return 1;
                }
            }
        }
        self.not_recognized(name)
    }

    fn run_external(&mut self, name: &str, tail: &str) -> i32 {
        let mut cmdline = format!("{name}{tail}");
        let mut found = None;
        // cmd ends an unquoted command name at the first slash: `ipconfig/all`, `dir/w`
        let slash = if name.contains('"') { None } else { name.find('/') };
        // Try a drive-qualified path with either separator as a whole
        // before treating the first slash as an attached switch.
        if slash.is_none() || name.as_bytes().get(1) == Some(&b':') {
            found = self.find_program(name);
        }
        if found.is_none() && self.bridge {
            if let Some((path, rest)) = crate::bridge::command_path(self, name) {
                // ./tool, ~/bin/x, /c/dir/prog: a Linux-style path to a program
                cmdline = format!("\"{path}\"{rest}{tail}");
                found = Some(path);
            }
        }
        if found.is_none() {
            if let Some(i) = slash.filter(|&i| i > 0) {
                let (head, rest) = name.split_at(i);
                if let Some((cmd, suffix)) = builtin::find(head) {
                    return builtin::run(self, cmd, &format!("{suffix}{rest}{tail}"));
                }
                if let Some(p) = self.find_program(head) {
                    cmdline = format!("{head} {rest}{tail}");
                    found = Some(p);
                }
            }
        }
        if found.is_none() && self.bridge_mode >= 1 {
            // ls, grep, cat...: the commands Windows has no program for
            if let Some(r) = crate::unix::run(self, name, tail) {
                return r;
            }
        }
        let Some(path) = found else {
            let drive = name.as_bytes().get(1) == Some(&b':');
            let end = slash.filter(|&i| i > 0 && !drive && !self.bridge).unwrap_or(name.len());
            return self.missing_program(&name[..end], false);
        };
        let lower = path.to_ascii_lowercase();
        crate::recovery::before_launch(self, &lower, tail);
        if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            return self.run_batch_file(&path, name, tail);
        }
        self.calling = false;
        if lower.ends_with("\\doskey.exe") && !tail.to_ascii_lowercase().contains("/exename") {
            // macros and history belong to this program, not to cmd.exe
            let exe = self.self_exe.rsplit('\\').next().unwrap_or("cmd-rs.exe");
            cmdline.push_str(&format!(" /exename={exe}"));
        }
        if lower.ends_with(".exe") || lower.ends_with(".com") {
            self.launch(&path, &cmdline)
        } else {
            self.shell_open(&path, tail.trim_start())
        }
    }

    /// Start a program with the current standard handles. `Err` carries the Win32 error.
    pub fn spawn(
        &mut self,
        app: Option<&str>,
        cmdline: &str,
        flags: u32,
        dir: Option<&str>,
        title: Option<&str>,
        show: Option<u16>,
    ) -> Result<PROCESS_INFORMATION, u32> {
        self.spawn_with_env(app, cmdline, flags, dir, title, show, false, &Placement::default())
    }

    // (each argument is a separate CreateProcess setting; a struct for them would only move the list)
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_env(
        &mut self,
        app: Option<&str>,
        cmdline: &str,
        mut flags: u32,
        dir: Option<&str>,
        title: Option<&str>,
        show: Option<u16>,
        original: bool,
        placement: &Placement,
    ) -> Result<PROCESS_INFORMATION, u32> {
        let mut attributes = LaunchAttributes::new(placement)?;
        if placement.affinity.is_some() {
            flags |= CREATE_SUSPENDED; // until the requested CPU mask is in place
        }
        unsafe {
            let mut extended: STARTUPINFOEXW = std::mem::zeroed();
            extended.attributes = attributes.ptr();
            let si = &mut extended.info;
            si.cb = if extended.attributes.is_null() {
                std::mem::size_of::<STARTUPINFOW>() as u32
            } else {
                flags |= 0x0008_0000; // EXTENDED_STARTUPINFO_PRESENT
                std::mem::size_of::<STARTUPINFOEXW>() as u32
            };
            let new_console = flags & CREATE_NEW_CONSOLE != 0;
            if !new_console {
                si.dwFlags = STARTF_USESTDHANDLES;
                si.hStdInput = io::stdin();
                si.hStdOutput = io::stdout();
                si.hStdError = io::stderr();
            }
            if let Some(s) = show {
                si.dwFlags |= STARTF_USESHOWWINDOW;
                si.wShowWindow = s;
            }
            let wtitle = title.map(w);
            if let Some(t) = &wtitle {
                si.lpTitle = t.as_ptr() as *mut u16;
            }
            // Only affect commands this interpreter is launching itself.
            // Use our actual image and argv[0], retaining the caller's switches.
            let redirected;
            let (app, cmdline) = if app.is_some_and(crate::session::redirect_system_cmd) {
                redirected = format!("\"{}\" {}", self.self_exe, cmdline_args(cmdline));
                (Some(self.self_exe.as_str()), redirected.as_str())
            } else {
                (app, cmdline)
            };
            let wapp = app.map(w);
            let wdir = dir.map(w);
            let mut wcmd = w(cmdline);
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                wapp.as_ref().map_or(null(), |v| v.as_ptr()),
                wcmd.as_mut_ptr(),
                null(),
                null(),
                1,
                if original { flags | CREATE_UNICODE_ENVIRONMENT } else { flags },
                if original { self.startup_environment.as_ptr().cast() } else { null() },
                wdir.as_ref().map_or(null(), |v| v.as_ptr()),
                std::ptr::addr_of!(extended).cast(),
                &mut pi,
            );
            if ok == 0 {
                return Err(last_error());
            }
            if let Some(group) = &placement.affinity {
                // This is exclusively the new, still-suspended child. Never
                // change the shell's affinity or run a child after a setup error.
                let placed = placement.node.is_none() || SetThreadGroupAffinity(pi.hThread, group, null_mut()) != 0;
                if !placed || SetProcessAffinityMask(pi.hProcess, group.mask) == 0 || ResumeThread(pi.hThread) == u32::MAX {
                    let error = last_error();
                    TerminateProcess(pi.hProcess, 1);
                    CloseHandle(pi.hThread);
                    CloseHandle(pi.hProcess);
                    return Err(error);
                }
            }
            self.fs_touched = true;
            Ok(pi)
        }
    }

    /// Wait for a child and take its exit code as ERRORLEVEL. cmd also keeps that code in two hidden
    /// variables, which are real ones: programs started later inherit them.
    pub fn wait(&mut self, pi: PROCESS_INFORMATION) -> i32 {
        let code = self.wait_piped(pi) as u32;
        set_env("=ExitCode", Some(&format!("{code:08X}")));
        let ascii = [code as u8];
        set_env("=ExitCodeAscii", if (0x20..0x7F).contains(&code) { std::str::from_utf8(&ascii).ok() } else { None });
        code as i32
    }

    /// The same for the programs of a pipeline, which leave those two variables alone.
    pub fn wait_piped(&mut self, pi: PROCESS_INFORMATION) -> i32 {
        unsafe {
            CloseHandle(pi.hThread);
            WaitForSingleObject(pi.hProcess, INFINITE);
            let mut code = 0u32;
            GetExitCodeProcess(pi.hProcess, &mut code);
            let (mut made, mut ended, mut kernel, mut user) =
                (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetProcessTimes(pi.hProcess, &mut made, &mut ended, &mut kernel, &mut user) != 0 {
                self.child_times.0 += user.as_u64();
                self.child_times.1 += kernel.as_u64();
            }
            CloseHandle(pi.hProcess);
            if code == 0xC000_013A {
                // the program was stopped with Ctrl+C: cmd marks the spot, on standard error
                io::err("^C");
            }
            self.errorlevel = code as i32;
            self.cp = console_cp(); // the program may have been chcp
            code as i32
        }
    }

    /// While a program runs the window title shows its command line, as cmd does.
    fn with_title<T>(&mut self, cmdline: &str, f: impl FnOnce(&mut Shell) -> T) -> T {
        let mut old = [0u16; 512];
        let n = unsafe { GetConsoleTitleW(old.as_mut_ptr(), old.len() as u32) } as usize;
        if n > 0 && n < old.len() {
            let mut t = String::from_utf16_lossy(&old[..n]);
            t.push_str(" - ");
            t.push_str(cmdline.trim());
            unsafe { SetConsoleTitleW(w(&t).as_ptr()) };
        }
        let r = f(self);
        if n > 0 && n < old.len() {
            unsafe { SetConsoleTitleW(old.as_ptr()) };
        }
        r
    }

    fn launch(&mut self, path: &str, cmdline: &str) -> i32 {
        // Only a prompt detaches a directly launched GUI executable. /C and
        // the initial command of /K must see its exit code (e.g. msiexec).
        let wait = !self.interactive || self.in_batch() || pe_subsystem(path) != 2;
        self.with_title(cmdline, |sh| match sh.spawn(Some(path), cmdline, 0, None, None, None) {
            Ok(pi) => {
                if wait {
                    sh.wait(pi)
                } else {
                    unsafe {
                        CloseHandle(pi.hThread);
                        CloseHandle(pi.hProcess);
                    }
                    0
                }
            }
            Err(ERROR_ELEVATION_REQUIRED) | Err(ERROR_BAD_EXE_FORMAT) => sh.shell_open(path, cmdline_args(cmdline)),
            Err(code) => {
                errln(&error_text(code));
                sh.errorlevel = 1;
                1
            }
        })
    }

    /// Open a document, script or shortcut with its registered program (`readme.txt`, `tool.py`).
    pub fn shell_open(&mut self, path: &str, params: &str) -> i32 {
        if params.trim().is_empty() && self.ember() {
            if let Some((app, argument)) = crate::ember::document(path, None) {
                if let Some(exe) = app.path() {
                    return self.launch(&exe, &format!("\"{exe}\" {argument}"));
                }
            }
        }
        type ShellExecuteExW = unsafe extern "system" fn(*mut SHELLEXECUTEINFOW) -> BOOL;
        let f = lazy_fn("shell32.dll", b"ShellExecuteExW\0");
        if f.is_null() {
            return self.not_recognized(path);
        }
        let f: ShellExecuteExW = unsafe { std::mem::transmute(f) };
        let (wfile, wparams) = (w(path), w(params));
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = 0x40 | 0x8000 | 0x400; // keep the process handle, share our console, no error dialogs
        info.lpFile = wfile.as_ptr();
        info.lpParameters = wparams.as_ptr();
        info.nShow = 1;
        if unsafe { f(&mut info) } == 0 {
            let code = last_error();
            errln(&error_text(if code == 0 { ERROR_ACCESS_DENIED } else { code }));
            self.errorlevel = 1;
            return 1;
        }
        self.fs_touched = true;
        if info.hProcess == 0 {
            return 0;
        }
        let mut image = [0u16; 600];
        let mut n = image.len() as u32;
        let console = unsafe { QueryFullProcessImageNameW(info.hProcess, 0, image.as_mut_ptr(), &mut n) } != 0
            && pe_subsystem(&String::from_utf16_lossy(&image[..n as usize])) == 3;
        if self.in_batch() || console {
            return self.wait(PROCESS_INFORMATION { hProcess: info.hProcess, hThread: 0, dwProcessId: 0, dwThreadId: 0 });
        }
        unsafe { CloseHandle(info.hProcess) };
        0
    }

    // ---- pipes -----------------------------------------------------------------------------------

    fn exec_pipe(&mut self, n: &Node) -> i32 {
        let mut stages: Vec<&Node> = Vec::new();
        let mut cur = n;
        while let Node::Pipe(a, b) = cur {
            stages.push(a);
            cur = b;
        }
        stages.push(cur);
        let (orig_in, orig_out) = (io::stdin(), io::stdout());
        let mut prev_read: Option<HANDLE> = None;
        let mut procs: Vec<PROCESS_INFORMATION> = Vec::new();
        let last = stages.len() - 1;
        // A trailing REM consumes the rest of the line, but it is not a
        // reader. Close that pipe before running the preceding stage.
        let comment = matches!(stages[last], Node::Simple(c)
            if c.name.eq_ignore_ascii_case("rem") && !builtin::wants_help(&c.tail));
        let count = stages.len() - usize::from(comment);
        for (k, stage) in stages.iter().take(count).enumerate() {
            let mut next_read = None;
            let mut write_end = None;
            if k < last {
                let (mut r, mut wr) = (0, 0);
                if unsafe { CreatePipe(&mut r, &mut wr, null(), 0) } == 0 {
                    errln(&error_text(last_error()));
                    break;
                }
                next_read = Some(r);
                write_end = Some(wr);
            }
            // only the ends this stage needs are inheritable while it starts
            unsafe {
                if let Some(r) = prev_read {
                    SetHandleInformation(r, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                    SetStdHandle(STD_INPUT_HANDLE, r);
                }
                if let Some(wr) = write_end {
                    SetHandleInformation(wr, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                    SetStdHandle(STD_OUTPUT_HANDLE, wr);
                }
            }
            if let Some(pi) = self.spawn_stage(stage, comment && k + 1 == count) {
                procs.push(pi);
            }
            unsafe {
                SetStdHandle(STD_INPUT_HANDLE, orig_in);
                SetStdHandle(STD_OUTPUT_HANDLE, orig_out);
                if let Some(r) = prev_read {
                    CloseHandle(r);
                }
                if let Some(wr) = write_end {
                    CloseHandle(wr);
                }
            }
            prev_read = next_read;
            if procs.len() != k + 1 {
                break;
            }
        }
        if let Some(r) = prev_read {
            unsafe { CloseHandle(r) };
        }
        // A missing external stage aborts the entire pipeline. Only start
        // the new children after every executable and redirect is ready.
        if procs.len() != count || procs.iter().any(|pi| unsafe { ResumeThread(pi.hThread) == u32::MAX }) {
            for pi in procs {
                unsafe {
                    TerminateProcess(pi.hProcess, 255);
                    CloseHandle(pi.hThread);
                    CloseHandle(pi.hProcess);
                }
            }
            self.unwind = Some(Unwind::Abort);
            return 255;
        }
        let mut code = 0;
        for pi in procs {
            code = self.wait_piped(pi);
        }
        code
    }

    // These forms need a shell even when the whole token isn't an executable
    // on PATH, e.g. findstr/i or an enabled Unix utility.
    fn pipe_needs_shell(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        matches!(lower.as_str(), "if" | "for")
            || (self.bridge_mode >= 1 && crate::unix::lookup(&lower).is_some())
            || (self.bridge && crate::bridge::command_path(self, name).is_some())
            || name.split_once('/').is_some_and(|(head, _)| builtin::find(head).is_some() || self.find_program(head).is_some())
    }

    /// One side of a pipe. A plain program is started directly; anything else (a built-in, a block, a
    /// batch file) runs in a child copy of this shell, exactly as cmd does.
    fn spawn_stage(&mut self, stage: &Node, pipe_to_rem: bool) -> Option<PROCESS_INFORMATION> {
        if let Node::Simple(c) = stage {
            let name = self.late(&c.name);
            if name.starts_with(':') {
                errln(&error_text(ERROR_INVALID_NAME));
                return None;
            }
            // Unlike a standalone REM., a suffixed name in a pipe is
            // resolved as a program. REM /? still requests built-in help.
            let built_in = builtin::find(&name);
            let rem_suffix = matches!(built_in, Some((cmd, suffix))
                if cmd.name == "rem" && !suffix.is_empty() && !builtin::wants_help(suffix));
            // (find . -name x and sort -n are ours to run, though FIND.EXE and SORT.EXE are programs)
            if !name.is_empty()
                && (built_in.is_none() || rem_suffix)
                && !(self.bridge && crate::unix::wanted(&name, &self.late(&c.tail)).is_some())
            {
                if let Some(path) = self.find_program(&name) {
                    let lower = path.to_ascii_lowercase();
                    if lower.ends_with(".exe") || lower.ends_with(".com") {
                        let tail = self.late(&c.tail);
                        let saved = self.redirect(&c.redirs).ok()?;
                        let r = self.spawn(Some(&path), &format!("{name}{tail}"), CREATE_SUSPENDED, None, None, None);
                        self.restore(saved);
                        return match r {
                            Ok(pi) => Some(pi),
                            Err(code) => {
                                errln(&error_text(code));
                                None
                            }
                        };
                    }
                } else if rem_suffix || !self.pipe_needs_shell(&name) {
                    let saved = self.redirect(&c.redirs).ok()?;
                    self.missing_program(&name, true);
                    self.restore(saved);
                    return None;
                }
            }
        }
        let source = show(stage, true);
        let text = if matches!(stage, Node::Block(..)) { self.for_expand(&source).into_owned() } else { self.late(&source) };
        let bridge = self.child_switches();
        let sink = if pipe_to_rem { " /PIPE:REM" } else { "" };
        let cmdline = format!("\"{}\"{bridge}{sink} /S /D /c\" {text}\"", self.self_exe);
        let exe = self.self_exe.clone();
        match self.spawn(Some(&exe), &cmdline, CREATE_SUSPENDED, None, None, None) {
            Ok(pi) => Some(pi),
            Err(code) => {
                errln(&error_text(code));
                None
            }
        }
    }

    /// Run a command line in a child shell of its own, as C's system() does: an EXIT or a CD there
    /// stays there. Gives the child's exit code.
    pub fn subshell(&mut self, command: &str) -> i32 {
        let bridge = self.child_switches();
        let line = format!("\"{}\"{bridge} /S /D /c\" {command}\"", self.self_exe);
        self.run_line(&line, &mut || None)
    }

    /// Run a command in a child shell and collect what it prints (FOR /F over a command).
    pub fn capture(&mut self, command: &str) -> Vec<u8> {
        let (mut r, mut wr) = (0, 0);
        if unsafe { CreatePipe(&mut r, &mut wr, null(), 0) } == 0 {
            return Vec::new();
        }
        let orig_out = io::stdout();
        unsafe {
            SetHandleInformation(wr, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            SetStdHandle(STD_OUTPUT_HANDLE, wr);
        }
        let bridge = self.child_switches();
        // Unlike a side of a pipe the command is passed on as it is, so the rule for the quotes after /C
        // applies: `'""my tool" "an arg""'` is how scripts keep the quotes around both.
        let cmdline = format!("\"{}\"{bridge} /c {command}", self.self_exe);
        let exe = self.self_exe.clone();
        let spawned = self.spawn(Some(&exe), &cmdline, 0, None, None, None);
        unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, orig_out);
            CloseHandle(wr);
        }
        let data = io::read_all(r);
        unsafe { CloseHandle(r) };
        if let Ok(pi) = spawned {
            let keep = self.errorlevel;
            self.wait_piped(pi);
            self.errorlevel = keep;
        }
        data
    }

    // ---- IF --------------------------------------------------------------------------------------

    fn exec_if(&mut self, f: &IfNode) -> i32 {
        let truth = match &f.cond {
            Cond::ErrorLevel(v) | Cond::CmdExtVersion(v) => {
                // These predicates require decimal tokens, unlike IF EQU.
                let value = self.late(v);
                let level = matches!(f.cond, Cond::ErrorLevel(_));
                let digits = if level { value.strip_prefix('-').unwrap_or(&value) } else { &value };
                if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
                    Self::syntax_error(&PErr::Unexpected(value));
                    return 1;
                }
                let threshold = value.parse::<i32>().unwrap_or_else(|_| if value.starts_with('-') { i32::MIN } else { i32::MAX });
                (if level { self.errorlevel } else { 2 }) >= threshold
            }
            Cond::Defined(v) => self.var(&self.late(v)).is_some(),
            Cond::Exist(p) => {
                let token = self.late(p);
                let p = strip_quotes(&token);
                let (parent, leaf) = p.rfind(['\\', '/']).map_or(("", p.as_str()), |i| p.split_at(i + 1));
                let device = leaf.trim_end_matches(':').to_ascii_uppercase();
                // Quoted device names are tested as literal filenames. The
                // unquoted directory\NUL idiom tests the parent directory.
                if matches!(device.as_str(), "NUL" | "CON" | "PRN" | "AUX") {
                    !token.contains('"') && (parent.is_empty() || device == "NUL" && is_dir(parent))
                } else if p.contains(['*', '?']) {
                    Find::new(&p).is_ok()
                } else {
                    exists(&p)
                }
            }
            Cond::Cmp(l, op, r) => {
                let (l, r) = (self.late(l), self.late(r));
                match op {
                    CmpOp::Eq => {
                        if f.icase {
                            unsafe { lstrcmpiW(w(&l).as_ptr(), w(&r).as_ptr()) == 0 }
                        } else {
                            l == r
                        }
                    }
                    _ => {
                        let number = |s: &str| parse_int(s).map(|n| n.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
                        let ord = match (number(&l), number(&r)) {
                            // Numeric IF compares the sign of a 32-bit difference.
                            (Some(a), Some(b)) => a.wrapping_sub(b).cmp(&0),
                            _ => {
                                let c = unsafe {
                                    if f.icase {
                                        lstrcmpiW(w(&l).as_ptr(), w(&r).as_ptr())
                                    } else {
                                        lstrcmpW(w(&l).as_ptr(), w(&r).as_ptr())
                                    }
                                };
                                c.cmp(&0)
                            }
                        };
                        use std::cmp::Ordering::*;
                        match op {
                            CmpOp::Equ => ord == Equal,
                            CmpOp::Neq => ord != Equal,
                            CmpOp::Lss => ord == Less,
                            CmpOp::Leq => ord != Greater,
                            CmpOp::Gtr => ord == Greater,
                            _ => ord != Less,
                        }
                    }
                }
            }
        };
        if truth != f.not {
            self.exec(&f.then)
        } else if let Some(e) = &f.els {
            self.exec(e)
        } else {
            0
        }
    }

    // ---- FOR -------------------------------------------------------------------------------------

    /// Run the body once with the loop variables set. Returns false when the loop must stop.
    fn for_body(&mut self, f: &ForNode, vars: &[(char, String)]) -> bool {
        let base = self.for_vars.len();
        self.for_vars.extend(vars.iter().cloned());
        if self.echo && !self.quiet && !f.quiet {
            let text = self.late(&show(&f.body, false));
            out(&format!("\r\n{}{}\r\n", self.prompt(), text));
        }
        self.loop_ret = self.exec(&f.body);
        self.for_vars.truncate(base);
        if CTRL_C.load(Ordering::SeqCst) {
            self.check_ctrl_c();
        }
        self.unwind.is_none()
    }

    /// A loop returns what its last body returned. One that never ran its body returns 0, except FOR /F,
    /// which returns 1 (the `(for /f ...) || echo nothing` idiom relies on it).
    fn exec_for(&mut self, f: &ForNode) -> i32 {
        let set = self.late(&f.set);
        self.loop_ret = if matches!(f.kind, ForKind::Lines(_)) { 1 } else { 0 };
        match &f.kind {
            ForKind::Range => {
                let nums: Vec<i64> = set.split(is_delim).filter(|t| !t.is_empty()).map(|t| parse_int(t).unwrap_or(0)).collect();
                let (start, step, end) =
                    (nums.first().copied().unwrap_or(0), nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
                let mut i = start;
                while if step >= 0 { i <= end } else { i >= end } {
                    if !self.for_body(f, &[(f.var, (i as i32).to_string())]) {
                        // A remaining /L iteration after EXIT /B clears the
                        // loop result while preserving the batch ERRORLEVEL.
                        let more = i.checked_add(step).is_some_and(|n| if step >= 0 { n <= end } else { n >= end });
                        if more && matches!(self.unwind, Some(Unwind::EndBatch)) {
                            self.loop_ret = 0;
                        }
                        break;
                    }
                    i += step;
                }
            }
            ForKind::Files | ForKind::Dirs => {
                let dirs = f.kind == ForKind::Dirs;
                'items: for item in split_args(&set) {
                    if item.contains(['*', '?']) {
                        let pat = strip_quotes(&item);
                        let prefix = match pat.rfind(['\\', '/', ':']) {
                            Some(i) => pat[..=i].to_string(),
                            None => String::new(),
                        };
                        let names: Vec<String> = match Find::new(&pat) {
                            Ok(it) => it
                                .filter(|e| !e.is_dots() && e.is_dir() == dirs && (dirs || e.attr & FILE_ATTRIBUTE_HIDDEN == 0))
                                .map(|e| e.name)
                                .collect(),
                            Err(_) => Vec::new(),
                        };
                        for name in names {
                            if !self.for_body(f, &[(f.var, format!("{prefix}{name}"))]) {
                                break 'items;
                            }
                        }
                    } else if !self.for_body(f, &[(f.var, item)]) {
                        break;
                    }
                }
            }
            ForKind::Recurse(root, dirs) => {
                let root = match root {
                    Some(r) => full_path(&strip_quotes(&self.late(r))),
                    None => cwd(),
                };
                let items = split_args(&set);
                self.for_walk(f, root.trim_end_matches('\\'), &items, *dirs);
            }
            ForKind::Lines(opts) => self.for_lines(f, opts, &set),
        }
        self.loop_ret
    }

    fn for_walk(&mut self, f: &ForNode, dir: &str, items: &[String], dirs: bool) -> bool {
        for item in items {
            if item.contains(['*', '?']) {
                let pat = format!("{dir}\\{}", strip_quotes(item));
                let names: Vec<String> = match Find::new(&pat) {
                    Ok(it) => it.filter(|e| !e.is_dots() && e.is_dir() == dirs).map(|e| e.name).collect(),
                    Err(_) => Vec::new(),
                };
                for name in names {
                    if !self.for_body(f, &[(f.var, format!("{dir}\\{name}"))]) {
                        return false;
                    }
                }
            } else if !self.for_body(f, &[(f.var, format!("{dir}\\{item}"))]) {
                return false;
            }
        }
        let subs: Vec<String> = match Find::new(&format!("{dir}\\*")) {
            Ok(it) => it.filter(|e| e.is_dir() && !e.is_dots()).map(|e| e.name).collect(),
            Err(_) => Vec::new(),
        };
        for s in subs {
            if !self.for_walk(f, &format!("{dir}\\{s}"), items, dirs) {
                return false;
            }
        }
        true
    }

    fn for_lines(&mut self, f: &ForNode, opts: &str, set: &str) {
        let LineOpts { eol, skip, delims, mut tokens, rest, backq } = match LineOpts::parse(opts) {
            Ok(o) => o,
            Err(at) => {
                errln(&format!("{at}\" was unexpected at this time."));
                return;
            }
        };
        let text = set.trim();
        let wrapped = |q: char| text.len() >= 2 && text.starts_with(q) && text.ends_with(q);
        let inner = || text[1..text.len() - 1].to_string();
        // CMD selects a set of positions, binding the results left to right.
        // Repeated positions still reserve variable slots.
        if tokens.is_empty() && !rest {
            return;
        }
        let slots = tokens.len();
        tokens.sort_unstable();
        tokens.dedup();
        let first_var = f.var as u32;
        let command = (backq && wrapped('`')) || (!backq && wrapped('\''));
        let literal = (backq && wrapped('\'')) || (!backq && wrapped('"'));
        let sources = if command || literal { vec![inner()] } else { split_args(text) };
        // Finish each source before opening the next. The loop body may even
        // create the next file. SKIP is relative to each individual input.
        for source in sources {
            let input = if command {
                let data = self.capture(&source);
                io::decode(&data, io::code_page())
            } else if literal {
                source
            } else {
                let file = strip_quotes(&source);
                let Ok(data) = io::read_file(&file) else {
                    errln(&format!("The system cannot find the file {file}."));
                    self.loop_ret = ERROR_FILE_NOT_FOUND as i32;
                    return;
                };
                if data.starts_with(&[0xff, 0xfe]) {
                    continue;
                }
                if data.is_ascii() {
                    String::from_utf8(data).unwrap_or_default()
                } else {
                    io::decode(&data, io::code_page())
                }
            };
            for raw in input.split('\n').skip(skip) {
                let line = if literal { raw } else { raw.trim_end_matches('\r') };
                let cs: Vec<char> = line.chars().collect();
                // tokens with the position each starts at
                let mut toks: Vec<(usize, String)> = Vec::new();
                let mut p = 0;
                while p < cs.len() {
                    while p < cs.len() && delims.contains(&cs[p]) {
                        p += 1;
                    }
                    if p >= cs.len() {
                        break;
                    }
                    let start = p;
                    while p < cs.len() && !delims.contains(&cs[p]) {
                        p += 1;
                    }
                    toks.push((start, cs[start..p].iter().collect()));
                }
                let Some((first_at, _)) = toks.first() else { continue };
                if eol.is_some() && cs.get(*first_at) == eol.as_ref() {
                    continue;
                }
                let mut vars: Vec<(char, String)> = Vec::new();
                for (k, &t) in tokens.iter().enumerate() {
                    let v = toks.get(t.wrapping_sub(1)).map(|x| x.1.clone()).unwrap_or_default();
                    vars.push((char::from_u32(first_var + k as u32).unwrap_or(f.var), v));
                }
                for k in tokens.len()..slots {
                    vars.push((char::from_u32(first_var + k as u32).unwrap_or(f.var), String::new()));
                }
                if rest {
                    let after = if slots == tokens.len() { tokens.last().copied().unwrap_or(0) } else { usize::MAX };
                    let v = toks.get(after).map(|x| cs[x.0..].iter().collect::<String>()).unwrap_or_default();
                    vars.push((char::from_u32(first_var + slots as u32).unwrap_or(f.var), v));
                }
                if vars.first().is_some_and(|v| v.1.is_empty()) {
                    continue;
                }
                if !self.for_body(f, &vars) {
                    return;
                }
            }
        }
    }

    // ---- batch files -----------------------------------------------------------------------------

    /// Ctrl+C during a batch file asks whether to stop it; at the prompt it just stops the command.
    pub fn check_ctrl_c(&mut self) {
        if !CTRL_C.swap(false, Ordering::SeqCst) {
            return;
        }
        if !self.in_batch() {
            self.interrupted = true;
            self.unwind = Some(Unwind::Abort);
            return;
        }
        use builtin::question::{Answer, Question};
        let prompt = Question::Terminate.prompt("");
        loop {
            io::out(&prompt.text);
            let answer = io::read_reply();
            CTRL_C.store(false, Ordering::SeqCst);
            // as with every Y/N question, only the first character counts and a blank is not skipped
            match answer.as_deref().map(|a| prompt.parse(a)) {
                Some(Some(Answer::Yes)) => {
                    self.unwind = Some(Unwind::Abort);
                    return;
                }
                Some(Some(Answer::No)) => return,
                None if io::is_console(io::stdin()) => {
                    // Ctrl+C again, at the question: the batch file carries on
                    io::out("\r\n^C");
                    return;
                }
                None => {
                    self.unwind = Some(Unwind::Abort);
                    return;
                }
                _ => {}
            }
        }
    }

    /// The next line of the running batch file, or `None` at its end.
    fn batch_line(&mut self) -> Option<String> {
        let cp = self.cp;
        io::use_code_page(cp);
        let touched = std::mem::take(&mut self.fs_touched);
        let b = self.batch.last_mut()?;
        // The file may have been edited while it runs (cmd re-reads it for every line). Look again when
        // something could have written to disk, at the end of what is cached, and a few times a second.
        let tick = unsafe { GetTickCount64() };
        if touched || b.pos >= b.data.len() || tick.wrapping_sub(b.checked) > 200 {
            b.checked = tick;
            match stat(&b.path) {
                Some(e) => {
                    if (e.size, e.mtime) != b.stamp {
                        if let Ok(d) = io::read_file(&b.path) {
                            b.data = Rc::new(d);
                            b.stamp = (e.size, e.mtime);
                        }
                    }
                }
                None => {
                    errln("The batch file cannot be found.");
                    self.errorlevel = 1;
                    b.lost = true;
                    return None;
                }
            }
        }
        if b.pos == 0 && b.data.starts_with(&[0xEF, 0xBB, 0xBF]) {
            b.pos = 3;
        }
        if b.pos >= b.data.len() {
            return None;
        }
        // Ctrl+Z terminates the current line. A NUL truncates the
        // decoded fragment, leaving the next physical line to complete it.
        let mut joined = Vec::new();
        let line = loop {
            let rest = &b.data[b.pos..];
            let len = rest.iter().position(|&c| c == b'\n' || c == 0x1A).unwrap_or(rest.len());
            b.pos += len + usize::from(len < rest.len());
            let part = &rest[..len];
            if let Some(z) = part.iter().position(|&c| c == 0) {
                joined.extend_from_slice(&part[..z]);
                if b.pos < b.data.len() {
                    continue;
                }
            } else if joined.is_empty() {
                break part;
            } else {
                joined.extend_from_slice(part);
            }
            break joined.as_slice();
        };
        // carriage returns are not part of a line, wherever they are (a file saved with CR CR LF runs fine)
        let stripped: Vec<u8>;
        let line = if line.contains(&b'\r') {
            stripped = line.iter().copied().filter(|&c| c != b'\r').collect();
            &stripped[..]
        } else {
            line
        };
        let text = if line.is_ascii() { String::from_utf8_lossy(line).into_owned() } else { io::decode(line, cp) };
        Some(text)
    }

    fn syntax_error(e: &PErr) {
        match e {
            PErr::Unexpected(t) => errln(&format!("{t} was unexpected at this time.")),
            _ => errln("The syntax of the command is incorrect."),
        }
    }

    /// Run the current batch file to its end. The result is what its last command returned, which is
    /// what `cmd /c file.bat` exits with (not ERRORLEVEL: a script ending in ECHO exits 0).
    fn batch_loop(&mut self) -> i32 {
        let depth = self.batch.len();
        let mut ret = 0;
        loop {
            if CTRL_C.load(Ordering::SeqCst) {
                self.check_ctrl_c();
            }
            if self.unwind.is_some() {
                break;
            }
            let Some(first) = self.batch_line() else {
                if self.batch.last().is_some_and(|b| b.lost) {
                    ret = 1;
                }
                break;
            };
            // where the last line read begins, when the statement runs over more than one
            let mut last_at: Option<usize> = None;
            let mut bad = None;
            let expanded = self.expand_line(&first).unwrap_or_else(|rest| {
                bad = Some((first.clone(), rest));
                String::new()
            });
            let (unix, ext) = (self.bridge, self.ext);
            let parsed = {
                let mut more = || {
                    last_at = self.batch.last().map(|b| b.pos);
                    let l = self.batch_line()?;
                    match self.expand_line(&l) {
                        Ok(text) => Some(text),
                        Err(rest) => {
                            bad = Some((l, rest));
                            None
                        }
                    }
                };
                Parser::new(&expanded, &mut more).unix_quotes(unix).extensions(ext).parse()
            };
            if let Some((line, rest)) = bad {
                errln(&bad_operator(&format!("{rest}\r\n")));
                Self::syntax_error(&PErr::Syntax);
                if self.echo && !self.quiet {
                    out(&format!("\r\n{}{line}\r\n", self.prompt()));
                }
                self.errorlevel = 255;
                self.unwind = Some(Unwind::Abort);
                return 255;
            }
            match parsed {
                Ok(None) => continue,
                Ok(Some(p)) => {
                    if self.echo && !self.quiet && !p.quiet {
                        out(&format!("\r\n{}{}\r\n", self.prompt(), show(&p.node, false)));
                    }
                    self.bridge = self.bridge_mode >= 2;
                    self.batch.last_mut().unwrap().direct_line = matches!(p.node, Node::Simple(_));
                    ret = self.exec(&p.node);
                }
                Err(PErr::Eof) => {
                    // the file ended inside a block: cmd shows a last prompt and gives up
                    if self.echo {
                        out(&format!("\r\n{}", self.prompt()));
                    }
                    ret = 255;
                    break;
                }
                Err(e) => {
                    Self::syntax_error(&e);
                    if self.echo && !self.quiet {
                        // with ECHO on, cmd then shows the line it was reading, as it stood after %VAR% expansion
                        let line = match last_at {
                            Some(pos) => {
                                if let Some(b) = self.batch.last_mut() {
                                    b.pos = pos;
                                }
                                self.batch_line().map(|l| self.percent_expand(&l)).unwrap_or_default()
                            }
                            None => expanded,
                        };
                        out(&format!("\r\n{}{}\r\n", self.prompt(), line));
                    }
                    self.errorlevel = 255;
                    self.unwind = Some(Unwind::Abort);
                    ret = 255;
                    break;
                }
            }
            match self.unwind.take() {
                Some(Unwind::Goto) => {}
                Some(Unwind::EndBatch) => {
                    // After a transfer in a compound statement the remaining
                    // EXIT /B acts on the caller, not the replaced subroutine.
                    if self.batch.last().is_some_and(|b| b.chained && b.label.is_some()) {
                        self.unwind = Some(Unwind::EndBatch);
                    }
                    break;
                }
                Some(other) => {
                    self.unwind = Some(other);
                    break;
                }
                None => {}
            }
            if self.batch.last().is_some_and(|b| b.chained || b.jump_failed) {
                break;
            }
            debug_assert_eq!(self.batch.len(), depth);
        }
        if matches!(self.unwind, Some(Unwind::Abort)) {
            ret = 255; // stopped by a syntax error or by Ctrl+C
        }
        ret
    }

    /// Move the running batch file to just after `:label`. Searches from here to the end, then from the top.
    pub fn goto(&mut self, label: &str) -> bool {
        let cp = self.cp;
        let Some(b) = self.batch.last_mut() else { return false };
        let want: String =
            label.trim_start_matches(':').chars().take_while(|c| !matches!(c, ' ' | '\t' | ':' | '+')).collect::<String>().to_lowercase();
        if want.is_empty() {
            return false;
        }
        let data = b.data.clone();
        let scan = |from: usize, to: usize| -> Option<usize> {
            let mut pos = from;
            while pos < to {
                let end = data[pos..].iter().position(|&c| c == b'\n').map_or(data.len(), |i| pos + i + 1);
                let line = &data[pos..end];
                // The label scanner allows one initial byte before leading
                // separators, including '@' in the common '@:label' idiom.
                let t = if line.first() == Some(&b':') { 0 } else { 1 + line[1..].iter().take_while(|&&c| is_delim(c as char)).count() };
                if line.get(t) == Some(&b':') {
                    let text = io::decode(&line[t + 1..], cp);
                    let name: String = text
                        .trim_start_matches(is_delim)
                        .chars()
                        .take_while(|c| !matches!(c, ' ' | '\t' | ':' | '+' | '\r' | '\n' | '&' | '|' | '<' | '>'))
                        .collect();
                    if name.to_lowercase() == want {
                        return Some(end);
                    }
                }
                pos = end;
            }
            None
        };
        let here = b.pos.min(data.len());
        match scan(here, data.len()).or_else(|| scan(0, here)) {
            Some(p) => {
                b.pos = p;
                true
            }
            None => false,
        }
    }

    fn end_batch(&mut self) {
        if let Some(b) = self.batch.pop() {
            for handles in b.retained.into_iter().rev() {
                self.restore(handles);
            }
            // SETLOCALs left open end with the file
            if let Some(first) = b.locals.into_iter().next() {
                self.restore_local(first);
            }
        }
        if let Some(Unwind::EndBatch) | Some(Unwind::Goto) = self.unwind {
            self.unwind = None;
        }
    }

    pub fn restore_local(&mut self, l: Local) {
        let old = env_entries(&l.env);
        for (k, _) in env_entries(&env_block()) {
            if !old.iter().any(|(ok, _)| ok.eq_ignore_ascii_case(&k)) {
                set_env(&k, None);
            }
        }
        for (k, v) in &old {
            if get_env(k).as_deref() != Some(v) {
                set_env(k, Some(v));
            }
        }
        // A POPD inside SETLOCAL may have removed the saved drive.
        if unsafe { SetCurrentDirectoryW(w(&l.cwd).as_ptr()) } == 0 {
            errln(&error_text(ERROR_PATH_NOT_FOUND));
        }
        self.ext = l.ext;
        self.delayed = l.delayed;
    }

    /// Batch files and labels that call themselves without end. Everything is stopped then, as cmd does:
    /// carrying on at the level above would only run into the same wall again.
    fn too_deep(&mut self) -> bool {
        if stack_used() < CALL_STACK {
            return false;
        }
        errln(&format!(
            "******  B A T C H   R E C U R S I O N  exceeds STACK limits ******\r\nRecursion Count={}, Stack Usage=90 percent\r\n******       B A T C H   PROCESSING IS   A B O R T E D      ******",
            self.batch.len()
        ));
        self.unwind = Some(Unwind::Abort);
        true
    }

    pub fn run_batch_file(&mut self, path: &str, name: &str, tail: &str) -> i32 {
        let called = std::mem::take(&mut self.calling);
        if self.too_deep() {
            return 255;
        }
        let data = match io::read_file(path) {
            Ok(d) => d,
            Err(code) => {
                errln(&error_text(code));
                self.errorlevel = 1;
                return 1;
            }
        };
        let stamp = stat(path).map(|e| (e.size, e.mtime)).unwrap_or((0, 0));
        let mut args = vec![name.to_string()];
        args.extend(split_args(tail));
        let was_in_batch = self.in_batch();
        let transfer = self.batch.last().filter(|b| !called && b.direct_line).and_then(|b| b.label.clone());
        let saved_echo = self.echo;
        let saved_bridge = self.bridge;
        self.batch.push(Batch {
            jump_failed: false,
            path: path.to_string(),
            data: Rc::new(data),
            stamp,
            checked: unsafe { GetTickCount64() },
            pos: 0,
            args,
            raw_args: tail.trim_matches([' ', '\t']).to_string(),
            locals: Vec::new(),
            shifted_zero: false,
            chained: false,
            label: transfer.clone(),
            direct_line: false,
            retained: Vec::new(),
            cmd_ext: path.to_ascii_lowercase().ends_with(".cmd"),
            lost: false,
        });
        self.fs_touched = false;
        let outer_base = std::mem::replace(&mut self.for_base, self.for_vars.len());
        let ret = match transfer {
            Some(label) if !self.goto(&label) => {
                errln(&format!("The system cannot find the batch label specified - {}", label.trim_start_matches(':')));
                self.errorlevel = 1;
                1
            }
            _ => self.batch_loop(),
        };
        self.for_base = outer_base;
        self.end_batch();
        self.bridge = saved_bridge;
        if !was_in_batch {
            // a batch file stopped by a syntax error or Ctrl+C takes the rest of the command line with
            // it (`bad.bat & echo after` prints nothing more): the unwinding ends in run_line
            self.echo = saved_echo;
        } else if !called && self.unwind.is_none() {
            if let Some(parent) = self.batch.last_mut() {
                parent.chained = true;
            }
        }
        if called {
            self.call_result(ret)
        } else {
            ret
        }
    }

    /// `call :label args`
    pub fn call_label(&mut self, label: &str, tail: &str) -> i32 {
        if self.too_deep() {
            return 255;
        }
        let Some(cur) = self.batch.last().filter(|b| !b.jump_failed) else {
            errln("Invalid attempt to call batch label outside of batch script.");
            self.errorlevel = 1;
            return 1;
        };
        let mut args = vec![label.to_string()];
        args.extend(split_args(tail));
        let ctx = Batch {
            jump_failed: false,
            path: cur.path.clone(),
            data: cur.data.clone(),
            stamp: cur.stamp,
            checked: cur.checked,
            pos: cur.pos,
            args,
            raw_args: tail.trim_matches([' ', '\t']).to_string(),
            locals: Vec::new(),
            shifted_zero: false,
            chained: false,
            label: Some(label.to_owned()),
            direct_line: false,
            retained: Vec::new(),
            cmd_ext: cur.cmd_ext,
            lost: false,
        };
        self.batch.push(ctx);
        if !self.goto(label) {
            self.batch.pop();
            errln(&format!("The system cannot find the batch label specified - {}", label.trim_start_matches(':')));
            self.errorlevel = 1;
            return 1;
        }
        let outer_base = std::mem::replace(&mut self.for_base, self.for_vars.len());
        let ret = self.batch_loop();
        self.for_base = outer_base;
        let exit_caller = matches!(self.unwind, Some(Unwind::EndBatch));
        self.end_batch();
        if exit_caller {
            self.unwind = Some(Unwind::EndBatch);
        }
        self.call_result(ret)
    }

    // ---- commands typed or passed with /C ---------------------------------------------------------

    /// Run one command line that did not come from a batch file. `more` supplies continuation lines.
    /// Returns what the command returned: the exit code of `cmd /c`.
    pub fn run_line(&mut self, line: &str, more: &mut dyn FnMut() -> Option<String>) -> i32 {
        let expanded = self.percent_expand(line);
        let (unix, ext) = (self.bridge, self.ext);
        let parsed = {
            let mut next = || more().map(|l| self.percent_expand(&l));
            Parser::new(&expanded, &mut next).unix_quotes(unix).extensions(ext).parse()
        };
        let ret = match parsed {
            Ok(Some(p)) => self.exec(&p.node),
            Ok(None) => {
                // nothing to run (a label, a stray bracket): no blank line before the next prompt,
                // unless the line was an `@`
                if !expanded.trim_start_matches([' ', '\t', ',', ';', '=']).starts_with('@') {
                    self.no_newline = true;
                }
                0
            }
            Err(PErr::Eof) => 0,
            Err(e) => {
                if !self.silent_syntax {
                    Self::syntax_error(&e);
                }
                1
            }
        };
        // GOTO means nothing outside a batch file
        if !matches!(self.unwind, Some(Unwind::Exit(_))) {
            self.unwind = None;
        }
        ret
    }
}

/// The arguments of a command line: everything after the program name.
fn cmdline_args(cmdline: &str) -> &str {
    let t = cmdline.trim_start();
    let end =
        if let Some(r) = t.strip_prefix('"') { r.find('"').map_or(t.len(), |i| i + 2) } else { t.find([' ', '\t']).unwrap_or(t.len()) };
    t[end.min(t.len())..].trim_start()
}
