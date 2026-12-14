//! The system commands: processes, the environment, the clock, memory, and the names that hand a request
//! to the Windows program that does the same job.

use super::files::Accounts;
use super::regex::Regex;
use super::*;
use crate::terminal::{self, Grid, Palette};
use std::ffi::c_void;

/// The first word of a command tail and everything after it, both as written: for the commands that run
/// another command (`time`, `sudo`) and should leave its quoting alone.
fn head_word(tail: &str) -> (&str, &str) {
    let t = tail.trim_start_matches([' ', '\t']);
    let mut quoted = false;
    for (i, c) in t.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => return (&t[..i], &t[i..]),
            _ => {}
        }
    }
    (t, "")
}

fn exe_name(sh: &Shell) -> Vec<u16> {
    w(sh.self_exe.rsplit('\\').next().unwrap_or("cmd-rs.exe"))
}

// ---- processes -------------------------------------------------------------------------------------

struct Proc {
    pid: u32,
    parent: u32,
    name: String,
    /// when it started, as a file time
    start: u64,
    /// processor time used so far, in units of 100 ns
    cpu: u64,
    /// memory that is its own (what VSZ is closest to: address space reserved is not a useful number here)
    commit: u64,
    rss: u64,
    /// R: a thread of it is on a processor right now. T: suspended. S: waiting.
    state: char,
}

/// Every process, as the system lists them.
fn processes() -> Vec<Proc> {
    let mut size = 1usize << 20;
    let buf = loop {
        let mut buf = vec![0u64; size / 8];
        let mut need = 0u32;
        // 5: SystemProcessInformation
        let status = unsafe { NtQuerySystemInformation(5, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32, &mut need) };
        if status >= 0 {
            break buf;
        }
        // the list did not fit (it grows while we ask): anything else is a real failure
        if status as u32 != 0xC000_0004 || size > (1 << 28) {
            return Vec::new();
        }
        size = (need as usize).max(size) + (1 << 18);
    };
    let base = buf.as_ptr() as usize;
    let total = buf.len() * 8;
    let mut v = Vec::new();
    let mut at = 0usize;
    // NT returns the caller's pointer-width layout, including under WOW64.
    let (header, stride, state_offset) = if cfg!(target_pointer_width = "64") { (256, 80, 68) } else { (184, 64, 52) };
    while at + header <= total {
        let u32_at = |o: usize| unsafe { ((base + at + o) as *const u32).read_unaligned() };
        let u64_at = |o: usize| unsafe { ((base + at + o) as *const u64).read_unaligned() };
        let threads = u32_at(4) as usize;
        let name_len = (u32_at(56) & 0xFFFF) as usize / 2;
        let (name_at, pid, parent, commit, rss) = if cfg!(target_pointer_width = "64") {
            (u64_at(64) as usize, u32_at(80), u32_at(88), u64_at(200), u64_at(144))
        } else {
            (u32_at(60) as usize, u32_at(68), u32_at(72), u32_at(132) as u64, u32_at(104) as u64)
        };
        let name = if name_len > 0 && name_at >= base && name_at.saturating_add(name_len * 2) <= base + total {
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name_at as *const u16, name_len) })
        } else {
            String::new()
        };
        let (mut running, mut suspended) = (false, threads > 0);
        for t in 0..threads {
            let o = header + t * stride;
            if at + o + stride > total {
                break;
            }
            // thread state 2 is running, 5 is waiting; wait reason 5 is suspended
            let (state, reason) = (u32_at(o + state_offset), u32_at(o + state_offset + 4));
            running |= state == 2;
            suspended &= state == 5 && reason == 5;
        }
        v.push(Proc {
            pid,
            parent,
            name,
            start: u64_at(32),
            cpu: u64_at(40) + u64_at(48),
            commit,
            rss,
            state: if running {
                'R'
            } else if suspended {
                'T'
            } else {
                'S'
            },
        });
        let next = u32_at(0) as usize;
        if next == 0 {
            break;
        }
        at += next;
    }
    // pid 0 is not a process: it is where the idle time of the processors is counted
    v.retain(|p| p.pid != 0);
    v.sort_by_key(|p| p.pid);
    v
}

/// The processes attached to this console.
fn console_pids() -> Vec<u32> {
    let mut list = vec![0u32; 64];
    loop {
        let n = unsafe { GetConsoleProcessList(list.as_mut_ptr(), list.len() as u32) } as usize;
        if n <= list.len() {
            list.truncate(n);
            break;
        }
        list = vec![0; n + 16];
    }
    if list.is_empty() {
        list.push(unsafe { GetCurrentProcessId() });
    }
    list
}

/// What the access token of a process says.
struct Tokens {
    open: *const c_void,
    get: *const c_void,
}

impl Tokens {
    fn new() -> Tokens {
        Tokens { open: lazy_fn("advapi32.dll", b"OpenProcessToken\0"), get: lazy_fn("advapi32.dll", b"GetTokenInformation\0") }
    }

    /// One class of information. The buffer is of u64 so that the pointers in it are aligned, and what
    /// they point at is in it too.
    fn info(&self, process: HANDLE, class: u32) -> Option<Vec<u64>> {
        type Open = unsafe extern "system" fn(HANDLE, u32, *mut HANDLE) -> BOOL;
        type Get = unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> BOOL;
        if self.open.is_null() || self.get.is_null() {
            return None;
        }
        unsafe {
            let (open, get): (Open, Get) = (std::mem::transmute(self.open), std::mem::transmute(self.get));
            let mut token = 0;
            // TOKEN_QUERY
            if open(process, 8, &mut token) == 0 {
                return None;
            }
            let mut need = 0u32;
            get(token, class, null_mut(), 0, &mut need);
            let mut buf = vec![0u64; (need as usize).div_ceil(8).max(2)];
            let ok = get(token, class, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32, &mut need) != 0;
            CloseHandle(token);
            ok.then_some(buf)
        }
    }

    /// Whose process it is; `None` for the ones we may not look at.
    fn user(&self, pid: u32, accounts: &mut Accounts) -> Option<String> {
        // PROCESS_QUERY_LIMITED_INFORMATION
        let h = unsafe { OpenProcess(0x1000, 0, pid) };
        if h == 0 {
            return None;
        }
        // 1: TokenUser
        let buf = self.info(h, 1);
        unsafe { CloseHandle(h) };
        buf.map(|b| accounts.name(b[0] as *const c_void))
    }
}

/// The command line a process was started with, where we are allowed to ask.
fn command_line(pid: u32, scratch: &mut Vec<u64>) -> Option<String> {
    // A command line is at most 32767 characters plus an 8- or 16-byte UNICODE_STRING.
    scratch.resize(8200, 0);
    let h = unsafe { OpenProcess(0x1000, 0, pid) };
    if h == 0 {
        return None;
    }
    let mut need = 0u32;
    // 60: ProcessCommandLineInformation
    let status = unsafe { NtQueryInformationProcess(h, 60, scratch.as_mut_ptr() as *mut c_void, (scratch.len() * 8) as u32, &mut need) };
    unsafe { CloseHandle(h) };
    if status < 0 {
        return None;
    }
    let (base, total) = (scratch.as_ptr() as usize, scratch.len() * 8);
    let len = (scratch[0] & 0xFFFF) as usize;
    let at = if cfg!(target_pointer_width = "64") { scratch[1] as usize } else { (scratch[0] >> 32) as usize };
    if len == 0 || at < base || at.saturating_add(len) > base + total {
        return None;
    }
    Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(at as *const u16, len / 2) }).trim().to_string())
}

/// One look at the machine for top: its lines, busiest first.
struct Glance {
    lines: Vec<String>,
}

/// What top remembers between looks: each process's processor time last time, and whose it is.
struct Watch {
    before: std::collections::HashMap<u32, (u64, u64)>,
    stamp: u64,
    owners: std::collections::HashMap<u32, (u64, String)>,
    tokens: Tokens,
    accounts: Accounts,
    by_memory: bool,
}

impl Watch {
    fn precise() -> u64 {
        let mut f = FILETIME::default();
        unsafe { GetSystemTimePreciseAsFileTime(&mut f) };
        f.as_u64()
    }

    fn look(&mut self, rows: usize, width: usize) -> Glance {
        let list = processes();
        let now = Watch::precise();
        let elapsed = now.saturating_sub(self.stamp).max(1) as f64;
        let cores = unsafe { GetActiveProcessorCount(0xFFFF) }.max(1) as f64;
        let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe { GlobalMemoryStatusEx(&mut memory) };
        // how much of one processor each used since the last look (a process seen for the first time: none yet)
        let mut shown: Vec<(f64, &Proc)> = list
            .iter()
            .map(|p| {
                let used = match self.before.get(&p.pid) {
                    Some(&(start, cpu)) if start == p.start => p.cpu.saturating_sub(cpu),
                    _ => 0,
                };
                (used as f64 * 100.0 / elapsed, p)
            })
            .collect();
        let busy: f64 = shown.iter().map(|s| s.0).sum::<f64>() / cores;
        if self.by_memory {
            shown.sort_by(|a, b| b.1.rss.cmp(&a.1.rss).then(a.1.pid.cmp(&b.1.pid)));
        } else {
            shown.sort_by(|a, b| {
                b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(b.1.rss.cmp(&a.1.rss)).then(a.1.pid.cmp(&b.1.pid))
            });
        }
        let up = unsafe { GetTickCount64() } / 1000;
        let st = crate::win::now();
        let mib = |n: u64| n as f64 / 1048576.0;
        let (swap, swap_used) = page_files().unwrap_or((0, 0));
        let running = list.iter().filter(|p| p.state == 'R').count();
        let mut lines = vec![
            format!(
                "top - {:02}:{:02}:{:02} up {} days, {:>2}:{:02}",
                st.wHour,
                st.wMinute,
                st.wSecond,
                up / 86400,
                up / 3600 % 24,
                up / 60 % 60
            ),
            format!("Tasks: {} total, {running} running, {} sleeping", list.len(), list.len() - running),
            format!("%Cpu(s): {:5.1} us, {:5.1} id   ({} processors)", busy.min(100.0), (100.0 - busy).max(0.0), cores as u32),
            format!(
                "MiB Mem : {:9.1} total, {:9.1} avail, {:9.1} used",
                mib(memory.ullTotalPhys),
                mib(memory.ullAvailPhys),
                mib(memory.ullTotalPhys - memory.ullAvailPhys)
            ),
            format!("MiB Swap: {:9.1} total, {:9.1} free, {:9.1} used", mib(swap), mib(swap.saturating_sub(swap_used)), mib(swap_used)),
            String::new(),
            "    PID USER         VIRT     RES S  %CPU  %MEM     TIME+ COMMAND".to_string(),
        ];
        let size = |n: u64| {
            if n >= 100 << 30 {
                format!("{:.0}g", n as f64 / (1u64 << 30) as f64)
            } else if n >= 10 << 30 {
                format!("{:.1}g", n as f64 / (1u64 << 30) as f64)
            } else {
                (n / 1024).to_string()
            }
        };
        for (percent, p) in shown.iter().take(rows) {
            let owner = match self.owners.get(&p.pid) {
                Some((start, name)) if *start == p.start => name.clone(),
                _ => {
                    let name = self.tokens.user(p.pid, &mut self.accounts).unwrap_or_else(|| "?".to_string());
                    self.owners.insert(p.pid, (p.start, name.clone()));
                    name
                }
            };
            let share = if memory.ullTotalPhys == 0 { 0.0 } else { p.rss as f64 * 100.0 / memory.ullTotalPhys as f64 };
            let hundredths = p.cpu / 100_000;
            let time = format!("{}:{:02}.{:02}", hundredths / 6000, hundredths / 100 % 60, hundredths % 100);
            let owner: String = owner.chars().take(9).collect();
            lines.push(format!(
                "{:>7} {owner:<9} {:>7} {:>7} {} {percent:>5.1} {share:>5.1} {time:>9} {}",
                p.pid,
                size(p.commit),
                size(p.rss),
                p.state,
                p.name
            ));
        }
        for line in &mut lines {
            if line.chars().count() > width {
                *line = line.chars().take(width).collect();
            }
        }
        self.before = list.iter().map(|p| (p.pid, (p.start, p.cpu))).collect();
        self.stamp = now;
        self.owners.retain(|pid, _| self.before.contains_key(pid));
        Glance { lines }
    }
}

/// top: the processes that are using the machine, most first, looked at again every few seconds.
/// q or Ctrl+C leaves, M sorts by memory, P by processor, the space bar looks again at once.
pub fn top(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "n", "o", "delay", "iterations"], Numbers::Flags);
    let delay = match o.val(&["d", "delay"]) {
        None => 3.0,
        Some(v) => match v.parse::<f64>() {
            Ok(s) if s.is_finite() && s >= 0.1 => s,
            _ => return fail(cmd, &format!("bad delay interval '{v}'")),
        },
    };
    let turns = match o.num(&["n", "iterations"]) {
        Ok(n) => n,
        Err(e) => return fail(cmd, &e),
    };
    let by_memory =
        o.val(&["o"]).is_some_and(|k| matches!(k.trim_start_matches(['+', '-']).to_ascii_uppercase().as_str(), "%MEM" | "RES" | "MEM"));
    let screen = io::stdout();
    let mut mode = 0u32;
    let vt = io::is_console(screen)
        && unsafe {
            GetConsoleMode(screen, &mut mode) != 0
                && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
                    || SetConsoleMode(screen, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0)
        };
    let live = vt && !o.any(&["b", "batch"]);
    let keys = if live {
        unsafe {
            CreateFileW(w("CONIN$").as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, 0)
        }
    } else {
        INVALID_HANDLE_VALUE
    };
    let mut watch = Watch {
        before: Default::default(),
        stamp: Watch::precise(),
        owners: Default::default(),
        tokens: Tokens::new(),
        accounts: Accounts::new(),
        by_memory,
    };
    // a first look to measure from, a moment before the one that is shown
    watch.look(0, 0);
    if !nap(if live { 400 } else { (delay * 1000.0).min(1000.0) as u64 }) {
        return 130;
    }
    if live {
        io::out("\x1b[?1049h\x1b[?25l");
    }
    let palette = Palette::new(live && crate::dress::colour());
    let mut done = 0;
    let mut r = 0;
    'looks: loop {
        if live {
            let glance = watch.look(io::console_height().saturating_sub(8).max(1), io::console_width().saturating_sub(1).max(20));
            let mut frame = String::from("\x1b[H");
            for (i, line) in glance.lines.iter().enumerate() {
                if i == 0 {
                    frame.push_str(palette.bold);
                } else if i == 6 {
                    frame.push_str(palette.accent);
                }
                frame.push_str(line);
                if i == 0 || i == 6 {
                    frame.push_str(palette.off);
                }
                frame.push_str("\x1b[K\r\n");
            }
            frame.push_str("\x1b[J");
            io::out(&frame);
        } else {
            let glance = watch.look(usize::MAX, usize::MAX);
            let mut out = Out::new();
            if done > 0 {
                out.line("");
            }
            for line in &glance.lines {
                out.line(line);
            }
            out.flush();
            if out.broken {
                break;
            }
        }
        done += 1;
        if turns.is_some_and(|n| done >= n.max(1)) {
            break;
        }
        // wait for the next look, or for a key
        let until = unsafe { GetTickCount64() } + (delay * 1000.0) as u64;
        loop {
            if interrupted() {
                r = 130;
                break 'looks;
            }
            let now = unsafe { GetTickCount64() };
            if now >= until {
                break;
            }
            let slice = (until - now).min(50) as u32;
            if keys == INVALID_HANDLE_VALUE {
                unsafe { Sleep(slice) };
                continue;
            }
            if unsafe { WaitForSingleObject(keys, slice) } != 0 {
                continue;
            }
            match super::pager::key(keys) {
                None | Some(('q' | 'Q' | '\x1b', _)) => break 'looks,
                Some(('M', _)) => watch.by_memory = true,
                Some(('P', _)) => watch.by_memory = false,
                Some((' ' | '\r', _)) => {}
                Some(_) => continue,
            }
            break;
        }
    }
    if live {
        io::out("\x1b[?25h\x1b[?1049l");
    }
    if keys != INVALID_HANDLE_VALUE {
        unsafe { CloseHandle(keys) };
    }
    r
}

/// reboot, poweroff, halt: asked for by name, done by SHUTDOWN, and only after a yes at the keyboard
/// (or with --yes). Everything open on the machine goes with it, so it is never done on a guess.
pub fn power(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let restart = cmd.eq_ignore_ascii_case("reboot");
    if !o.any(&["y", "yes", "f", "force"]) {
        if !io::is_console(io::stdin()) {
            return fail(cmd, "not without a yes: there is no keyboard here to ask at (--yes means it)");
        }
        io::out(&format!(
            "{} this computer now? Everything that is open will be closed. (y/N) ",
            if restart { "Restart" } else { "Shut down" }
        ));
        let answer = io::read_line().unwrap_or_default();
        if !answer.trim_start().starts_with(['y', 'Y']) {
            io::outln("Not done.");
            return 1;
        }
    }
    sh.run_command("shutdown", power_switches(restart))
}

/// What SHUTDOWN is told.
fn power_switches(restart: bool) -> &'static str {
    if restart {
        " /r /t 0"
    } else {
        " /s /t 0"
    }
}

fn cpu_clock(cpu: u64, short: bool) -> String {
    let s = cpu / 10_000_000;
    if short {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

/// When a process started: the time if that was today, else the day, else the year.
fn started(start: u64, now: u64) -> String {
    if start == 0 {
        return "-".to_string();
    }
    let (a, b) = (local_time(start), local_time(now));
    if (a.wYear, a.wMonth, a.wDay) == (b.wYear, b.wMonth, b.wDay) {
        format!("{:02}:{:02}", a.wHour, a.wMinute)
    } else if a.wYear == b.wYear {
        format!("{}{:02}", MONTHS[(a.wMonth.clamp(1, 12) - 1) as usize], a.wDay)
    } else {
        a.wYear.to_string()
    }
}

/// A list of process numbers: `12,34` or `12 34`.
fn pid_list(cmd: &str, text: &str, into: &mut Vec<u32>) -> Result<(), i32> {
    for part in text.split([',', ' ']).filter(|p| !p.is_empty()) {
        into.push(part.parse().map_err(|_| fail(cmd, &format!("process ID list syntax error: '{part}'")))?);
    }
    Ok(())
}

pub fn ps(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let (mut all, mut full, mut user, mut bsd, mut wide) = (false, false, false, false, false);
    let mut pids: Vec<u32> = Vec::new();
    let mut chosen = false;
    let args = split(tail);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let t = a.text.as_str();
        if let Some(long) = t.strip_prefix("--") {
            let value = match long.split_once('=') {
                Some(("pid", v)) => v.to_string(),
                None if long == "pid" => it.next().map(|a| a.text.clone()).unwrap_or_default(),
                _ => return fail(cmd, &format!("unsupported option '--{long}'")),
            };
            if let Err(code) = pid_list(cmd, &value, &mut pids) {
                return code;
            }
            chosen = true;
            continue;
        }
        let (dashed, letters) = match t.strip_prefix('-') {
            Some(l) => (true, l),
            None => (false, t),
        };
        if !dashed && t.chars().all(|c| c.is_ascii_digit() || c == ',') {
            if let Err(code) = pid_list(cmd, t, &mut pids) {
                return code;
            }
            chosen = true;
            continue;
        }
        bsd |= !dashed;
        for (i, c) in letters.char_indices() {
            match c {
                'e' | 'A' if dashed => all = true,
                'a' | 'x' | 'd' => all = true,
                'f' | 'F' | 'l' if dashed => full = true,
                'u' if !dashed => user = true,
                'w' => wide = true,
                'e' | 'h' => {}
                'p' => {
                    let rest = &letters[i + 1..];
                    let value = if rest.is_empty() { it.next().map(|a| a.text.clone()).unwrap_or_default() } else { rest.to_string() };
                    if let Err(code) = pid_list(cmd, &value, &mut pids) {
                        return code;
                    }
                    chosen = true;
                    break;
                }
                _ => {
                    return fail(cmd, &format!("unsupported option '{c}' (ps, ps -e, ps -f, ps -ef, ps aux and ps -p pid are understood)"))
                }
            }
        }
    }
    let mine = console_pids();
    let mut list = processes();
    if list.is_empty() {
        return fail(cmd, "the system would not list its processes");
    }
    if chosen {
        list.retain(|p| pids.contains(&p.pid));
    } else if !all {
        list.retain(|p| mine.contains(&p.pid));
    }
    let now = now_ft();
    let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut memory) };
    let tokens = Tokens::new();
    let mut accounts = Accounts::new();
    let mut scratch = Vec::new();
    let mut out = Out::new();
    let limit = if out.console && !wide { io::console_width().saturating_sub(1).max(20) } else { usize::MAX };
    let emit = |out: &mut Out, line: String| {
        if limit != usize::MAX && terminal::width(&line) > limit {
            out.line(&terminal::fit(&line, limit));
        } else {
            out.line(&line);
        }
    };
    let header = if full {
        "UID          PID    PPID  C STIME TTY          TIME CMD"
    } else if user {
        "USER         PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND"
    } else if bsd {
        "    PID TTY      STAT   TIME COMMAND"
    } else {
        "    PID TTY          TIME CMD"
    };
    let pal = Palette::new(out.colours());
    if pal.accent.is_empty() {
        emit(&mut out, header.to_string());
    } else {
        out.line(&format!("{}{}{}", pal.accent, &header[..header.len().min(limit)], pal.off));
    }
    for p in &list {
        if out.stop() {
            break;
        }
        let tty = if mine.contains(&p.pid) { "con" } else { "?" };
        let elapsed = now.saturating_sub(p.start).max(1);
        let percent = if p.start == 0 { 0.0 } else { p.cpu as f64 * 100.0 / elapsed as f64 };
        let line = if full || user || bsd {
            let command = command_line(p.pid, &mut scratch).filter(|c| !c.is_empty()).unwrap_or_else(|| p.name.clone());
            let owner =
                if bsd && !user && !full { String::new() } else { tokens.user(p.pid, &mut accounts).unwrap_or_else(|| "?".to_string()) };
            if full {
                format!(
                    "{owner:<8} {:>7} {:>7} {:>2} {:>5} {tty:<8} {:>8} {command}",
                    p.pid,
                    p.parent,
                    percent as u64,
                    started(p.start, now),
                    cpu_clock(p.cpu, false)
                )
            } else if user {
                let share = if memory.ullTotalPhys == 0 { 0.0 } else { p.rss as f64 * 100.0 / memory.ullTotalPhys as f64 };
                format!(
                    "{owner:<8} {:>7} {percent:>4.1} {share:>4.1} {:>6} {:>5} {tty:<8} {:<4} {:>5} {:>6} {command}",
                    p.pid,
                    p.commit / 1024,
                    p.rss / 1024,
                    p.state,
                    started(p.start, now),
                    cpu_clock(p.cpu, true)
                )
            } else {
                format!("{:>7} {tty:<8} {:<4} {:>6} {command}", p.pid, p.state, cpu_clock(p.cpu, true))
            }
        } else {
            format!("{:>7} {tty:<8} {:>8} {}", p.pid, cpu_clock(p.cpu, false), p.name)
        };
        emit(&mut out, line);
    }
    i32::from(list.is_empty())
}

fn no_process(code: u32) -> String {
    match code {
        ERROR_INVALID_PARAMETER => "No such process".to_string(),
        ERROR_ACCESS_DENIED => "Operation not permitted".to_string(),
        other => os_error(other),
    }
}

/// The number of a signal as it is written: 9, KILL, SIGKILL.
fn signal_of(text: &str) -> Option<u32> {
    let t = text.to_ascii_uppercase();
    let t = t.strip_prefix("SIG").unwrap_or(&t);
    Some(match t {
        "HUP" => 1,
        "INT" => 2,
        "QUIT" => 3,
        "KILL" => 9,
        "TERM" => 15,
        _ => t.parse().ok().filter(|n| *n < 65)?,
    })
}

/// Ask a process to close, the way the X of its window does: it may save, ask, or refuse.
/// False if it has no window to be asked through.
fn ask_to_close(pid: u32) -> bool {
    type Each = unsafe extern "system" fn(isize, isize) -> BOOL;
    type Enum = unsafe extern "system" fn(Each, isize) -> BOOL;
    type Owner = unsafe extern "system" fn(isize, *mut u32) -> u32;
    type Post = unsafe extern "system" fn(isize, u32, usize, isize) -> BOOL;
    struct Ask {
        pid: u32,
        asked: u32,
        owner: Owner,
        post: Post,
    }
    unsafe extern "system" fn each(window: isize, param: isize) -> BOOL {
        let ask = &mut *(param as *mut Ask);
        let mut pid = 0u32;
        (ask.owner)(window, &mut pid);
        // 0x10: WM_CLOSE
        if pid == ask.pid && (ask.post)(window, 0x10, 0, 0) != 0 {
            ask.asked += 1;
        }
        1
    }
    let (list, owner, post) = (
        lazy_fn("user32.dll", b"EnumWindows "),
        lazy_fn("user32.dll", b"GetWindowThreadProcessId "),
        lazy_fn("user32.dll", b"PostMessageW "),
    );
    if list.is_null() || owner.is_null() || post.is_null() {
        return false;
    }
    unsafe {
        let mut ask = Ask {
            pid,
            asked: 0,
            owner: std::mem::transmute::<*const c_void, Owner>(owner),
            post: std::mem::transmute::<*const c_void, Post>(post),
        };
        std::mem::transmute::<*const c_void, Enum>(list)(each, &mut ask as *mut Ask as isize);
        ask.asked > 0
    }
}

/// Send a signal as far as Windows has one. KILL ends the process there and then. The others (TERM,
/// HUP, INT, QUIT) ask a program with a window to close, as its X would; a program with no window
/// cannot be asked, and is ended.
fn signal(pid: u32, number: u32) -> Result<(), String> {
    if number == 0 {
        return is_alive(pid);
    }
    if number != 9 {
        is_alive(pid)?;
        if ask_to_close(pid) {
            return Ok(());
        }
    }
    end_process(pid)
}

/// End a process, with no asking.
fn end_process(pid: u32) -> Result<(), String> {
    unsafe {
        // PROCESS_TERMINATE
        let h = OpenProcess(1, 0, pid);
        if h == 0 {
            return Err(no_process(last_error()));
        }
        let ok = TerminateProcess(h, 1) != 0;
        let code = last_error();
        CloseHandle(h);
        if ok {
            Ok(())
        } else {
            Err(no_process(code))
        }
    }
}

/// Whether a process is there and is one we may signal: what `kill -0` asks.
fn is_alive(pid: u32) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(0x1000, 0, pid);
        if h == 0 {
            return Err(no_process(last_error()));
        }
        let mut code = 0u32;
        let running = GetExitCodeProcess(h, &mut code) != 0 && code == 259;
        CloseHandle(h);
        if running {
            Ok(())
        } else {
            Err("No such process".to_string())
        }
    }
}

pub fn kill(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let args = split(tail);
    let mut number = 15;
    let mut pids: Vec<u32> = Vec::new();
    let mut r = 0;
    let mut it = args.iter().map(|a| a.text.as_str());
    while let Some(t) = it.next() {
        match t {
            "-l" | "-L" | "--list" => {
                Out::new().line(" 1) SIGHUP	 2) SIGINT	 3) SIGQUIT	 9) SIGKILL	15) SIGTERM");
                return 0;
            }
            "-s" | "-n" | "--signal" => match it.next() {
                Some(name) => match signal_of(name) {
                    Some(n) => number = n,
                    None => return fail(cmd, &format!("{name}: invalid signal specification")),
                },
                None => return fail(cmd, &format!("option '{t}' requires an argument")),
            },
            "--" => {}
            _ if t.starts_with('-') && pids.is_empty() => match signal_of(&t[1..]) {
                Some(n) => number = n,
                None => return fail(cmd, &format!("{}: invalid signal specification", &t[1..])),
            },
            _ => match t.parse() {
                Ok(pid) => pids.push(pid),
                Err(_) => r = fail(cmd, &format!("{t}: arguments must be process IDs")),
            },
        }
    }
    if pids.is_empty() && r == 0 {
        terminal::diagnostic("kill", "usage: kill [-s signal | -signal] pid...");
        return 2;
    }
    for pid in pids {
        if let Err(why) = signal(pid, number) {
            r = fail(cmd, &format!("({pid}) - {why}"));
        }
    }
    r
}

/// A process name as it is typed: without the `.exe`.
fn short_name(name: &str) -> &str {
    let n = name.len();
    if n > 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".exe") {
        &name[..n - 4]
    } else {
        name
    }
}

/// The processes a pattern picks. Names are matched the way file names are: capitals do not matter.
/// `spare_self` leaves this shell out: it is not to end itself because its name fits.
fn pick(pattern: &str, exact: bool, whole_line: bool, spare_self: bool) -> Result<Vec<Proc>, String> {
    let re = Regex::new(pattern, true, true)?;
    let re = if exact { re.anchored() } else { re };
    let me = unsafe { GetCurrentProcessId() };
    let mut scratch = Vec::new();
    Ok(processes()
        .into_iter()
        .filter(|p| !(spare_self && p.pid == me))
        .filter(|p| {
            if whole_line {
                re.is_match(&command_line(p.pid, &mut scratch).unwrap_or_else(|| p.name.clone()))
            } else {
                re.is_match(short_name(&p.name)) || re.is_match(&p.name)
            }
        })
        .collect())
}

/// `-n` and `-o`: only the newest or the oldest of them.
fn newest_or_oldest(mut found: Vec<Proc>, o: &Opts) -> Vec<Proc> {
    if o.any(&["n", "newest"]) {
        found.sort_by_key(|p| std::cmp::Reverse(p.start));
        found.truncate(1);
    } else if o.any(&["o", "oldest"]) {
        found.sort_by_key(|p| p.start);
        found.truncate(1);
    }
    found
}

pub fn pgrep(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "delimiter", "P", "parent"], Numbers::Flags);
    let [pattern] = o.args.as_slice() else {
        terminal::diagnostic("pgrep", "usage: pgrep [-l] [-a] [-x] [-f] [-c] [-n] [-o] pattern");
        return 2;
    };
    let mut found = match pick(&pattern.text, o.any(&["x", "exact"]), o.any(&["f", "full"]), false) {
        Ok(v) => v,
        Err(e) => return fail(cmd, &e).max(2),
    };
    if let Some(parent) = o.val(&["P", "parent"]).and_then(|p| p.parse::<u32>().ok()) {
        found.retain(|p| p.parent == parent);
    }
    let found = newest_or_oldest(found, &o);
    let mut out = Out::new();
    if o.any(&["c", "count"]) {
        out.line(&found.len().to_string());
        return i32::from(found.is_empty());
    }
    let mut scratch = Vec::new();
    let lines: Vec<String> = found
        .iter()
        .map(|p| {
            if o.any(&["a", "list-full"]) {
                format!("{} {}", p.pid, command_line(p.pid, &mut scratch).unwrap_or_else(|| p.name.clone()))
            } else if o.any(&["l", "list-name"]) {
                format!("{} {}", p.pid, short_name(&p.name))
            } else {
                p.pid.to_string()
            }
        })
        .collect();
    match o.val(&["d", "delimiter"]) {
        Some(d) if !lines.is_empty() => out.line(&lines.join(d)),
        _ => lines.iter().for_each(|l| out.line(l)),
    }
    i32::from(found.is_empty())
}

pub fn killall(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "signal", "P", "parent"], Numbers::Flags);
    if o.args.is_empty() {
        terminal::diagnostic(
            cmd,
            &format!("usage: {cmd} {}", if cmd == "pkill" { "[-x] [-f] [-n] [-o] pattern" } else { "[-v] [-q] name..." }),
        );
        return 2;
    }
    let (verbose, quiet) = (o.any(&["v", "verbose", "e", "echo"]), o.any(&["q", "quiet"]));
    // the signal: -9, -KILL, -s KILL
    let number = match o.val(&["s", "signal"]).map(signal_of) {
        Some(Some(n)) => n,
        Some(None) => return fail(cmd, "invalid signal specification").max(2),
        None => {
            let hard = split(tail).iter().any(|a| !a.quoted && matches!(a.text.as_str(), "-9" | "-KILL" | "-SIGKILL"));
            if hard {
                9
            } else {
                15
            }
        }
    };
    let mut out = Out::new();
    let mut r = 0;
    for a in &o.args {
        let found = if cmd == "pkill" {
            match pick(&a.text, o.any(&["x", "exact"]), o.any(&["f", "full"]), true) {
                Ok(v) => newest_or_oldest(v, &o),
                Err(e) => return fail(cmd, &e).max(2),
            }
        } else {
            // killall takes names, not patterns
            let wanted = short_name(&a.text).to_lowercase();
            let me = unsafe { GetCurrentProcessId() };
            processes().into_iter().filter(|p| p.pid != me && short_name(&p.name).to_lowercase() == wanted).collect()
        };
        if found.is_empty() {
            if cmd == "killall" && !quiet {
                out.fail(cmd, &format!("{}: no process found", a.text));
            }
            r = 1;
            continue;
        }
        for p in &found {
            match signal(p.pid, number) {
                Ok(()) if verbose => out.line(&format!("Killed {}({})", short_name(&p.name), p.pid)),
                Ok(()) => {}
                Err(why) => r = out.fail(cmd, &format!("{}({}): {why}", short_name(&p.name), p.pid)),
            }
        }
    }
    r
}

// ---- the environment -------------------------------------------------------------------------------

/// The environment without the hidden `=C:` entries that remember each drive's folder.
pub fn environment() -> Vec<(String, String)> {
    env_entries(&env_block()).into_iter().filter(|(n, _)| !n.starts_with('=')).collect()
}

fn print_environment() {
    let mut out = Out::new();
    for (n, v) in environment() {
        out.line(&format!("{n}={v}"));
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '(' | ')'))
    })
}

pub fn env(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    if cmd == "printenv" {
        let names: Vec<String> = split(tail).into_iter().map(|a| a.text).filter(|t| !t.starts_with('-')).collect();
        if names.is_empty() {
            print_environment();
            return 0;
        }
        let mut out = Out::new();
        let mut r = 0;
        for n in &names {
            match get_env(n) {
                Some(v) => out.line(&v),
                None => r = 1,
            }
        }
        return r;
    }
    let (o, mut rest) = match leading(cmd, tail, &["u", "unset"]) {
        Ok(v) => v,
        Err(code) => return code,
    };
    if o.any(&["i", "ignore-environment"]) {
        return fail(cmd, "-i is not supported: Windows programs do not start without the system's own variables");
    }
    let mut saved: Vec<(String, Option<String>)> = Vec::new();
    let mut change = |name: &str, value: Option<&str>| {
        saved.push((name.to_string(), get_env(name)));
        set_env(name, value);
    };
    for name in o.vals(&["u", "unset"]) {
        change(name, None);
    }
    let assignments = rest.iter().take_while(|a| is_assignment(&a.text)).count();
    for a in rest.drain(..assignments) {
        if let Some((name, value)) = a.text.split_once('=') {
            change(name, Some(value));
        }
    }
    let r = if rest.is_empty() {
        print_environment();
        0
    } else {
        run_words(sh, &rest)
    };
    // what was changed for the command is put back as it was
    for (name, value) in saved.into_iter().rev() {
        set_env(&name, value.as_deref());
    }
    r
}

/// `$NAME` and `${NAME}` replaced by their values, as a Unix shell does before `export` sees them.
fn dollars(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '$' {
            let (name, next): (String, usize) = if c.get(i + 1) == Some(&'{') {
                match c[i + 2..].iter().position(|&x| x == '}') {
                    Some(n) => (c[i + 2..i + 2 + n].iter().collect(), i + 3 + n),
                    None => (String::new(), i),
                }
            } else {
                let n = c[i + 1..].iter().take_while(|x| x.is_ascii_alphanumeric() || **x == '_').count();
                (c[i + 1..i + 1 + n].iter().collect(), i + 1 + n)
            };
            if !name.is_empty() && !name.starts_with(|x: char| x.is_ascii_digit()) {
                match get_env(&name) {
                    Some(v) => out.push_str(&v),
                    None if name == "HOME" => out.push_str(&crate::bridge::home()),
                    None => {}
                }
                i = next;
                continue;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// A Unix path list (`$PATH:/opt/bin:~/bin`) as a Windows one. The colon after a drive letter is not a
/// separator, and a list that already has semicolons is a Windows one already.
fn path_list(value: &str) -> String {
    if value.contains(';') {
        return dollars(value);
    }
    let chars: Vec<char> = value.chars().collect();
    let mut items: Vec<String> = Vec::new();
    let mut cur = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        let drive =
            cur.len() == 1 && cur.starts_with(|c: char| c.is_ascii_alphabetic()) && matches!(chars.get(i + 1), None | Some('\\' | '/'));
        if ch == ':' && !drive {
            items.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    items.push(cur);
    let parts: Vec<String> = items
        .iter()
        .filter(|s| !s.is_empty())
        .map(|item| if item.starts_with(['/', '~', '.']) { to_windows(&dollars(item)) } else { dollars(item) })
        .collect();
    parts.join(";")
}

pub fn export(_sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    let words: Vec<Arg> = split(tail).into_iter().filter(|a| a.quoted || !a.text.starts_with('-')).collect();
    if words.is_empty() {
        print_environment();
        return 0;
    }
    for a in &words {
        // a name alone marks a variable for export, which every variable here already is
        let Some((name, value)) = a.text.split_once('=') else { continue };
        if name.is_empty() {
            return fail("export", &format!("'{}': not a valid identifier", a.text));
        }
        let value = if name.to_ascii_uppercase().ends_with("PATH") {
            path_list(value)
        } else if value == "~" || value.starts_with("~/") {
            to_windows(&dollars(value))
        } else {
            dollars(value)
        };
        set_env(name, Some(&value));
    }
    0
}

pub fn unset(_sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    for a in split(tail) {
        if !a.text.starts_with('-') {
            set_env(&a.text, None);
        }
    }
    0
}

// ---- the system ------------------------------------------------------------------------------------

pub fn uname(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let all = o.any(&["a", "all"]);
    let version = windows_version();
    let release = version.rsplit_once('.').map_or(version.as_str(), |x| x.0).to_string();
    let machine = match get_env("PROCESSOR_ARCHITECTURE").unwrap_or_default().to_ascii_uppercase().as_str() {
        "ARM64" => "aarch64",
        "X86" => "i686",
        _ => "x86_64",
    };
    let fields = [
        (&["s", "kernel-name"][..], "Windows_NT".to_string()),
        (&["n", "nodename"][..], get_env("COMPUTERNAME").unwrap_or_default()),
        (&["r", "kernel-release"][..], release),
        (&["v", "kernel-version"][..], version.clone()),
        (&["m", "machine", "p", "processor", "i", "hardware-platform"][..], machine.to_string()),
        (&["o", "operating-system"][..], "Windows".to_string()),
    ];
    let nothing_asked = !all && !fields.iter().any(|(names, _)| o.any(names));
    let shown: Vec<&str> = fields
        .iter()
        .enumerate()
        .filter(|(i, (names, _))| all || o.any(names) || (nothing_asked && *i == 0))
        .map(|(_, (_, v))| v.as_str())
        .collect();
    Out::new().line(&shown.join(" "));
    0
}

pub fn uptime(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let up = unsafe { GetTickCount64() } / 1000;
    let (days, hours, minutes) = (up / 86400, up / 3600 % 24, up / 60 % 60);
    let plural = |n: u64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let mut out = Out::new();
    if o.any(&["s", "since"]) {
        let st = local_time(now_ft().saturating_sub(up * 10_000_000));
        out.line(&format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond));
    } else if o.any(&["p", "pretty"]) {
        let mut parts = Vec::new();
        if days > 0 {
            parts.push(plural(days, "day"));
        }
        if hours > 0 {
            parts.push(plural(hours, "hour"));
        }
        parts.push(plural(minutes, "minute"));
        out.line(&format!("up {}", parts.join(", ")));
    } else {
        let st = now();
        let mut line = format!(" {:02}:{:02}:{:02} up ", st.wHour, st.wMinute, st.wSecond);
        if days > 0 {
            line.push_str(&format!("{}, ", plural(days, "day")));
        }
        if hours > 0 {
            line.push_str(&format!("{hours:>2}:{minutes:02}"));
        } else {
            line.push_str(&format!("{minutes} min"));
        }
        out.line(&line);
    }
    0
}

/// The page files: how big they are and how much of them is in use, in bytes.
fn page_files() -> Option<(u64, u64)> {
    let mut buf = vec![0u64; 1024];
    let mut need = 0u32;
    // 18: SystemPageFileInformation. Each entry: next offset, size, in use, peak (all in pages), a name.
    if unsafe { NtQuerySystemInformation(18, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32, &mut need) } < 0 {
        return None;
    }
    let (base, total) = (buf.as_ptr() as usize, buf.len() * 8);
    let (mut size, mut used, mut at) = (0u64, 0u64, 0usize);
    while at + 32 <= total {
        let u32_at = |o: usize| unsafe { ((base + at + o) as *const u32).read_unaligned() } as u64;
        size += u32_at(4) * 4096;
        used += u32_at(8) * 4096;
        let next = u32_at(0) as usize;
        if next == 0 {
            break;
        }
        at += next;
    }
    Some((size, used))
}

pub fn free(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return fail(cmd, &os_error(last_error()));
    }
    let unit: u64 = if o.any(&["b", "bytes"]) {
        1
    } else if o.any(&["m", "mebi"]) {
        1 << 20
    } else if o.any(&["g", "gibi"]) {
        1 << 30
    } else {
        1 << 10
    };
    let human_sizes = o.any(&["h", "human"]);
    let show = |n: u64| if human_sizes { human(n) } else { (n / unit).to_string() };
    // what is not in the page files' own count is worked out from the commit limit, as a fallback
    let (swap, swap_used) = page_files().unwrap_or_else(|| {
        let size = m.ullTotalPageFile.saturating_sub(m.ullTotalPhys);
        (size, size.saturating_sub(m.ullAvailPageFile.saturating_sub(m.ullAvailPhys)))
    });
    // The columns of Linux, from what Windows counts: "available" is memory that is free or can be had
    // at once; "buff/cache" is the part of that which holds the file cache (the standby list and the
    // system's own working set) and "free" the rest. Nothing is "shared" in the Linux sense.
    #[repr(C)]
    #[derive(Default)]
    struct Performance {
        size: u32,
        commit_total: usize,
        commit_limit: usize,
        commit_peak: usize,
        physical_total: usize,
        physical_available: usize,
        system_cache: usize,
        kernel_total: usize,
        kernel_paged: usize,
        kernel_nonpaged: usize,
        page_size: usize,
        handles: u32,
        processes: u32,
        threads: u32,
    }
    type Get = unsafe extern "system" fn(*mut Performance, u32) -> BOOL;
    let mut p = Performance { size: std::mem::size_of::<Performance>() as u32, ..Default::default() };
    let get = lazy_fn("kernel32.dll", b"K32GetPerformanceInfo\0");
    let cache = if !get.is_null() && unsafe { std::mem::transmute::<*const c_void, Get>(get)(&mut p, p.size) } != 0 {
        (p.system_cache as u64 * p.page_size as u64).min(m.ullAvailPhys)
    } else {
        0
    };
    let mut out = Out::new();
    if terminal::styled() {
        let used = m.ullTotalPhys - m.ullAvailPhys;
        let free = m.ullAvailPhys - cache;
        let mut rows = vec![
            vec!["Mem:".into(), show(m.ullTotalPhys), show(used), show(free), show(0), show(cache), show(m.ullAvailPhys)],
            vec!["Swap:".into(), show(swap), show(swap_used), show(swap.saturating_sub(swap_used))],
        ];
        if o.any(&["t", "total"]) {
            rows.push(vec![
                "Combined".into(),
                show(m.ullTotalPhys + swap),
                show(used + swap_used),
                show(free + swap.saturating_sub(swap_used)),
            ]);
        }
        let title = if human_sizes {
            "Memory"
        } else {
            match unit {
                1 => "Memory (bytes)",
                1048576 => "Memory (MiB)",
                1073741824 => "Memory (GiB)",
                _ => "Memory (KiB)",
            }
        };
        Grid {
            title,
            labels: &["", "Total", "Used", "Free", "Shared", "Buff/cache", "Available"],
            numeric: &[1, 2, 3, 4, 5, 6],
            accent: 2,
            usage: None,
        }
        .render(&mut out, &rows);
        return 0;
    }
    out.line(&format!("{:<7} {:>11} {:>11} {:>11} {:>11} {:>11} {:>11}", "", "total", "used", "free", "shared", "buff/cache", "available"));
    out.line(&format!(
        "{:<7} {:>11} {:>11} {:>11} {:>11} {:>11} {:>11}",
        "Mem:",
        show(m.ullTotalPhys),
        show(m.ullTotalPhys - m.ullAvailPhys),
        show(m.ullAvailPhys - cache),
        show(0),
        show(cache),
        show(m.ullAvailPhys)
    ));
    out.line(&format!("{:<7} {:>11} {:>11} {:>11}", "Swap:", show(swap), show(swap_used), show(swap.saturating_sub(swap_used))));
    if o.any(&["t", "total"]) {
        out.line(&format!(
            "{:<7} {:>11} {:>11} {:>11}",
            "Total:",
            show(m.ullTotalPhys + swap),
            show(m.ullTotalPhys - m.ullAvailPhys + swap_used),
            show(m.ullAvailPhys - cache + swap.saturating_sub(swap_used))
        ));
    }
    0
}

pub fn nproc(_sh: &mut Shell, _cmd: &str, _tail: &str) -> i32 {
    // every processor group
    Out::new().line(&unsafe { GetActiveProcessorCount(0xFFFF) }.max(1).to_string());
    0
}

/// The last number of a security identifier: what stands in for a Unix user or group number.
fn rid(sid: *const c_void) -> u32 {
    if sid.is_null() {
        return 0;
    }
    unsafe {
        let count = *(sid as *const u8).add(1) as usize;
        if count == 0 {
            return 0;
        }
        ((sid as *const u8).add(8 + 4 * (count - 1)) as *const u32).read_unaligned()
    }
}

pub fn id(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    if !o.args.is_empty() {
        return fail(cmd, "only the user running this shell can be shown");
    }
    let tokens = Tokens::new();
    let mut accounts = Accounts::new();
    let me = unsafe { GetCurrentProcess() };
    // 1: the user, 5: the primary group, 2: every group
    let (Some(user), Some(primary), Some(groups)) = (tokens.info(me, 1), tokens.info(me, 5), tokens.info(me, 2)) else {
        return fail(cmd, "cannot read this process's token");
    };
    let mut entry = |sid: u64| (rid(sid as *const c_void), accounts.name(sid as *const c_void));
    let uid = entry(user[0]);
    let gid = entry(primary[0]);
    let mut all = vec![gid.clone()];
    let count = (groups[0] & 0xFFFF_FFFF) as usize;
    for k in 0..count {
        let (Some(&sid), Some(&attributes)) = (groups.get(1 + 2 * k), groups.get(2 + 2 * k)) else { break };
        // the logon session and the integrity level are in the list too, and are not groups
        if attributes as u32 & 0xC000_0000 == 0xC000_0000 || attributes as u32 & 0x60 != 0 {
            continue;
        }
        let g = entry(sid);
        if !all.contains(&g) {
            all.push(g);
        }
    }
    let names = o.any(&["n", "name"]);
    let one = |e: &(u32, String)| if names { e.1.clone() } else { e.0.to_string() };
    let both = |e: &(u32, String)| format!("{}({})", e.0, e.1);
    let line = if o.any(&["u", "user"]) {
        one(&uid)
    } else if o.any(&["g", "group"]) {
        one(&gid)
    } else if o.any(&["G", "groups"]) {
        all.iter().map(one).collect::<Vec<_>>().join(" ")
    } else {
        format!("uid={} gid={} groups={}", both(&uid), both(&gid), all.iter().map(both).collect::<Vec<_>>().join(","))
    };
    Out::new().line(&line);
    0
}

// ---- time ------------------------------------------------------------------------------------------

pub fn sleep(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let words = split(tail);
    if words.is_empty() {
        return fail(cmd, "missing operand");
    }
    let mut ms = 0f64;
    for a in &words {
        let t = a.text.as_str();
        let (number, unit) = match t.chars().last() {
            Some('s') => (&t[..t.len() - 1], 1.0),
            Some('m') => (&t[..t.len() - 1], 60.0),
            Some('h') => (&t[..t.len() - 1], 3600.0),
            Some('d') => (&t[..t.len() - 1], 86400.0),
            _ => (t, 1.0),
        };
        match number.parse::<f64>() {
            Ok(n) if n >= 0.0 && !n.is_nan() => ms += n * unit * 1000.0,
            _ => return fail(cmd, &format!("invalid time interval '{t}'")),
        }
    }
    // "infinity" is a number too: wait as long as anything waits
    if nap(ms.min((1u64 << 40) as f64) as u64) {
        0
    } else {
        130
    }
}

pub fn truthy(_sh: &mut Shell, _cmd: &str, _tail: &str) -> i32 {
    0
}

pub fn falsy(_sh: &mut Shell, _cmd: &str, _tail: &str) -> i32 {
    1
}

pub fn time(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let (mut name, mut rest) = head_word(tail);
    let posix = name == "-p";
    if posix {
        (name, rest) = head_word(rest);
    }
    if name.is_empty() {
        return fail(cmd, "usage: time command");
    }
    let clock = || {
        let mut f = FILETIME::default();
        unsafe { GetSystemTimePreciseAsFileTime(&mut f) };
        f.as_u64()
    };
    // processor time: what this shell used itself (a built-in command runs in it) and what the programs
    // it started and waited for used. Programs those started in turn are not counted.
    let used = |sh: &Shell| -> (u64, u64) {
        let (mut made, mut ended, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut made, &mut ended, &mut kernel, &mut user) };
        (user.as_u64() + sh.child_times.0, kernel.as_u64() + sh.child_times.1)
    };
    let (user0, sys0) = used(sh);
    let start = clock();
    let r = sh.run_command(name, rest);
    let ms = clock().saturating_sub(start) / 10_000;
    let (user1, sys1) = used(sh);
    let (user, sys) = (user1.saturating_sub(user0) / 10_000, sys1.saturating_sub(sys0) / 10_000);
    if posix {
        let line = |label: &str, ms: u64| format!("{label} {}.{:02}", ms / 1000, ms % 1000 / 10);
        io::errln(&format!("{}\r\n{}\r\n{}", line("real", ms), line("user", user), line("sys", sys)));
    } else {
        let p = Palette::new(terminal::enabled(io::stderr()));
        let line = |label: &str, ms: u64| format!("{}{label}{}\t{}m{}.{:03}s", p.accent, p.off, ms / 60_000, ms / 1000 % 60, ms % 1000);
        io::errln(&format!("\r\n{}\r\n{}\r\n{}", line("real", ms), line("user", user), line("sys", sys)));
    }
    r
}

/// A moment, in the zone it is to be shown in.
struct Moment {
    st: SYSTEMTIME,
    /// seconds east of UTC
    offset: i64,
    unix: i64,
    /// the part of a second, in units of 100 ns
    fraction: u64,
    utc: bool,
}

fn moment(ft: u64, utc: bool) -> Moment {
    let (st, offset) = if utc {
        let mut st = SYSTEMTIME::default();
        unsafe { FileTimeToSystemTime(&FILETIME::from_u64(ft), &mut st) };
        (st, 0)
    } else {
        local(ft)
    };
    Moment { st, offset, unix: unix_secs(ft), fraction: ft % 10_000_000, utc }
}

fn file_time(unix: i64) -> u64 {
    (unix + 11_644_473_600).max(0) as u64 * 10_000_000
}

/// The moment a local wall-clock time names. How far local time is from UTC depends on the date (summer
/// time), so the offset is taken at the answer.
fn from_local(local_secs: i64) -> u64 {
    let mut ft = file_time(local_secs - local(now_ft()).1);
    for _ in 0..2 {
        ft = file_time(local_secs - local(ft).1);
    }
    ft
}

fn civil_secs(y: i64, m: i64, d: i64, h: i64, min: i64, s: i64) -> i64 {
    days_from_civil(y, m, d) * 86400 + h * 3600 + min * 60 + s
}

/// The ISO 8601 week a day is in, and the year that week belongs to.
fn iso_week(y: i64, yday: i64, wday: i64) -> (i64, i64) {
    // the weeks of a year: 53 when it starts on a Thursday, or on a Wednesday in a leap year
    let weeks = |y: i64| {
        let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
        52 + i64::from(p(y) == 4 || p(y - 1) == 3)
    };
    let monday_first = if wday == 0 { 7 } else { wday };
    let week = (yday - monday_first + 10) / 7;
    if week < 1 {
        (weeks(y - 1), y - 1)
    } else if week > weeks(y) {
        (1, y + 1)
    } else {
        (week, y)
    }
}

/// A moment given in seconds since 1970, written by a strftime format.
pub fn time_text(format: &str, unix: i64, utc: bool) -> String {
    strftime(format, &moment(file_time(unix), utc))
}

fn strftime(format: &str, m: &Moment) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const LONG_MONTHS: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let st = &m.st;
    let (y, month, d) = (st.wYear as i64, (st.wMonth as i64).clamp(1, 12), st.wDay as i64);
    let (hour, minute, second) = (st.wHour as i64, st.wMinute as i64, st.wSecond as i64);
    let yday = days_from_civil(y, month, d) - days_from_civil(y, 1, 1) + 1;
    let wday = (st.wDayOfWeek as i64).clamp(0, 6);
    let hour12 = if hour % 12 == 0 { 12 } else { hour % 12 };
    let (week, week_year) = iso_week(y, yday, wday);
    let mut out = String::new();
    let mut it = format.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        // a flag: - for no padding, _ for blanks, 0 for zeros, ^ for capitals
        let flag = it.next_if(|f| matches!(*f, '-' | '_' | '0' | '^'));
        let colon = it.next_if_eq(&':').is_some();
        let Some(spec) = it.next() else {
            out.push('%');
            break;
        };
        let number = |v: i64, width: usize, usual: char| match flag.filter(|f| *f != '^').unwrap_or(usual) {
            '-' => v.to_string(),
            '_' => format!("{v:>width$}"),
            _ => format!("{v:0>width$}"),
        };
        let zone_text = |with_colon: bool| {
            let z = zone(m.offset);
            if with_colon {
                format!("{}:{}", &z[..3], &z[3..])
            } else {
                z
            }
        };
        let piece = match spec {
            'Y' => y.to_string(),
            'C' => number(y / 100, 2, '0'),
            'y' => number(y % 100, 2, '0'),
            'G' => week_year.to_string(),
            'g' => number(week_year % 100, 2, '0'),
            'm' => number(month, 2, '0'),
            'd' => number(d, 2, '0'),
            'e' => number(d, 2, '_'),
            'H' => number(hour, 2, '0'),
            'k' => number(hour, 2, '_'),
            'I' => number(hour12, 2, '0'),
            'l' => number(hour12, 2, '_'),
            'M' => number(minute, 2, '0'),
            'S' => number(second, 2, '0'),
            'N' => format!("{:09}", m.fraction * 100),
            'j' => number(yday, 3, '0'),
            'u' => (if wday == 0 { 7 } else { wday }).to_string(),
            'w' => wday.to_string(),
            'U' => number((yday + 6 - wday) / 7, 2, '0'),
            'W' => number((yday + 6 - (wday + 6) % 7) / 7, 2, '0'),
            'V' => number(week, 2, '0'),
            's' => m.unix.to_string(),
            'p' => if hour < 12 { "AM" } else { "PM" }.to_string(),
            'P' => if hour < 12 { "am" } else { "pm" }.to_string(),
            'a' => DAYS[wday as usize][..3].to_string(),
            'A' => DAYS[wday as usize].to_string(),
            'b' | 'h' => MONTHS[(month - 1) as usize].to_string(),
            'B' => LONG_MONTHS[(month - 1) as usize].to_string(),
            'F' => format!("{y}-{month:02}-{d:02}"),
            'T' | 'X' => format!("{hour:02}:{minute:02}:{second:02}"),
            'R' => format!("{hour:02}:{minute:02}"),
            'r' => format!("{hour12:02}:{minute:02}:{second:02} {}", if hour < 12 { "AM" } else { "PM" }),
            'D' | 'x' => format!("{month:02}/{d:02}/{:02}", y % 100),
            'c' => format!("{} {} {d:>2} {hour:02}:{minute:02}:{second:02} {y}", &DAYS[wday as usize][..3], MONTHS[(month - 1) as usize]),
            'z' => zone_text(colon),
            // Windows knows its zones by long names, not by letters: the offset says the same
            'Z' => {
                if m.utc {
                    "UTC".to_string()
                } else {
                    zone_text(false)
                }
            }
            'n' => "\r\n".to_string(),
            't' => "\t".to_string(),
            '%' => "%".to_string(),
            other => format!("%{other}"),
        };
        if flag == Some('^') {
            out.push_str(&piece.to_uppercase());
        } else {
            out.push_str(&piece);
        }
    }
    out
}

/// The moment a `date -d` text names: `@seconds`, `2026-12-10 14:30`, `yesterday`, `3 days ago`,
/// `next week`.
pub fn when(text: &str, utc: bool) -> Option<u64> {
    const SECOND: i64 = 10_000_000;
    let t = text.trim().to_ascii_lowercase();
    let now = now_ft();
    if let Some(secs) = t.strip_prefix('@') {
        return secs.trim().parse::<i64>().ok().map(file_time);
    }
    let shifted = |seconds: i64| Some((now as i64 + seconds * SECOND).max(0) as u64);
    match t.as_str() {
        "" | "now" | "today" => return Some(now),
        "yesterday" => return shifted(-86400),
        "tomorrow" => return shifted(86400),
        _ => {}
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let relative = match words.as_slice() {
        ["next", unit] => Some((1, *unit, false)),
        ["last", unit] => Some((-1, *unit, false)),
        [n, unit] => n.parse::<i64>().ok().map(|n| (n, *unit, false)),
        [n, unit, "ago"] => n.parse::<i64>().ok().map(|n| (n, *unit, true)),
        _ => None,
    };
    if let Some((n, unit, ago)) = relative {
        let n = if ago { -n } else { n };
        let seconds = match unit.trim_end_matches('s') {
            "sec" | "second" => 1,
            "min" | "minute" => 60,
            "hour" => 3600,
            "day" => 86400,
            "week" => 7 * 86400,
            "fortnight" => 14 * 86400,
            "month" | "year" => {
                // by the calendar: the same day of another month, or its last day when it has no such day
                let (st, _) = local(now);
                let months = st.wYear as i64 * 12 + st.wMonth as i64 - 1 + if unit.starts_with('y') { n * 12 } else { n };
                let (y, m) = (months.div_euclid(12), months.rem_euclid(12) + 1);
                let length =
                    days_from_civil(if m == 12 { y + 1 } else { y }, if m == 12 { 1 } else { m + 1 }, 1) - days_from_civil(y, m, 1);
                return Some(from_local(civil_secs(
                    y,
                    m,
                    (st.wDay as i64).min(length),
                    st.wHour as i64,
                    st.wMinute as i64,
                    st.wSecond as i64,
                )));
            }
            _ => return None,
        };
        return shifted(n * seconds);
    }
    // a date, a time of day after it or not, a Z for UTC or not
    let (body, zulu) = match t.strip_suffix('z') {
        Some(b) => (b, true),
        None => (t.as_str(), false),
    };
    let (day, clock) = match body.split_once(['t', ' ']) {
        Some((d, c)) => (d, c.trim()),
        None => (body, ""),
    };
    let numbers = |s: &str, sep: &[char]| s.split(sep).map(|p| p.trim().parse::<i64>().ok()).collect::<Option<Vec<i64>>>();
    let date = numbers(day, &['-', '/'])?;
    let [y, m, d] = date.as_slice() else { return None };
    let time = if clock.is_empty() { vec![0, 0, 0] } else { numbers(clock.split('.').next().unwrap_or(""), &[':'])? };
    let (h, min, s) = match time.as_slice() {
        [h, min] => (*h, *min, 0),
        [h, min, s] => (*h, *min, *s),
        _ => return None,
    };
    if !(1..=12).contains(m)
        || !(1..=31).contains(d)
        || !(0..24).contains(&h)
        || !(0..60).contains(&min)
        || !(0..62).contains(&s)
        || *y < 1601
    {
        return None;
    }
    let secs = civil_secs(*y, *m, *d, h, min, s);
    Some(if utc || zulu { file_time(secs) } else { from_local(secs) })
}

pub fn date(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "date", "r", "reference", "I?", "rfc-3339"], Numbers::Flags);
    let utc = o.any(&["u", "utc", "universal"]);
    let ft = if let Some(text) = o.val(&["d", "date"]) {
        match when(text, utc) {
            Some(ft) => ft,
            None => return fail(cmd, &format!("invalid date '{text}'")),
        }
    } else if let Some(file) = o.val(&["r", "reference"]) {
        match stat(&to_windows(file)) {
            Some(e) => e.mtime,
            None => return fail(cmd, &format!("{file}: No such file or directory")),
        }
    } else {
        now_ft()
    };
    let mut format = "%a %b %e %H:%M:%S %Z %Y".to_string();
    if o.any(&["I", "iso-8601"]) {
        format = match o.val(&["I", "iso-8601"]).unwrap_or("") {
            "" | "date" => "%F",
            "hours" => "%FT%H%:z",
            "minutes" => "%FT%H:%M%:z",
            "seconds" => "%FT%T%:z",
            "ns" => "%FT%T,%N%:z",
            other => return fail(cmd, &format!("invalid argument '{other}' for '--iso-8601'")),
        }
        .to_string();
    }
    if let Some(kind) = o.val(&["rfc-3339"]) {
        format = match kind {
            "date" => "%F",
            "seconds" => "%F %T%:z",
            "ns" => "%F %T.%N%:z",
            other => return fail(cmd, &format!("invalid argument '{other}' for '--rfc-3339'")),
        }
        .to_string();
    }
    if o.any(&["R", "rfc-email", "rfc-2822"]) {
        format = "%a, %d %b %Y %H:%M:%S %z".to_string();
    }
    match o.args.as_slice() {
        [] => {}
        [one] if one.text.starts_with('+') => format = one.text[1..].to_string(),
        [one, ..] => {
            return fail(cmd, &format!("invalid date '{}' (setting the clock is not done here: use the Windows DATE and TIME)", one.text))
        }
    }
    Out::new().line(&strftime(&format, &moment(ft, utc)));
    0
}

pub fn watch(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let (o, words) = match leading(cmd, tail, &["n", "interval"]) {
        Ok(v) => v,
        Err(code) => return code,
    };
    if words.is_empty() {
        return fail(cmd, "usage: watch [-n seconds] command");
    }
    let seconds = match o.val(&["n", "interval"]) {
        None => 2.0,
        Some(v) => match v.parse::<f64>() {
            Ok(s) if s.is_finite() && s >= 0.1 => s,
            _ => return fail(cmd, &format!("failed to parse argument: '{v}'")),
        },
    };
    let shown = words.iter().map(|a| a.text.as_str()).collect::<Vec<_>>().join(" ");
    let h = io::stdout();
    let console = io::is_console(h);
    let mut mode = 0u32;
    // on its own screen, so that what was there before comes back afterwards
    let own_screen = console
        && unsafe {
            GetConsoleMode(h, &mut mode) != 0
                && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 || SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0)
        };
    if own_screen {
        io::out("\x1b[?1049h");
    }
    let mut r;
    loop {
        if own_screen {
            io::out("\x1b[H\x1b[2J");
        } else if console {
            sh.run_command("cls", "");
        }
        if !o.any(&["t", "no-title"]) {
            let st = now();
            let left = format!("Every {seconds:.1}s: {shown}");
            let right = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
            let width = if console { io::console_width().saturating_sub(1) } else { 79 };
            let pal = Palette::new(console && crate::dress::colour());
            let left = if console { terminal::fit(&left, width.saturating_sub(right.len() + 2)) } else { left };
            let gap = width.saturating_sub(terminal::width(&left) + right.len()).max(2);
            io::outln(&format!("{}{left}{}{}{}{right}{}\r\n", pal.accent, pal.off, " ".repeat(gap), pal.muted, pal.off));
        }
        r = run_words(sh, &words);
        if !nap((seconds * 1000.0) as u64) {
            break;
        }
    }
    if own_screen {
        io::out("\x1b[?1049l");
    }
    r
}

// ---- finding and describing commands ---------------------------------------------------------------

/// A path with its last part spelled as it is on disk (PATHEXT says .EXE, the file is cmd.exe).
fn on_disk(path: &str) -> String {
    let real = Find::new(path).ok().and_then(|mut it| it.next()).map(|e| e.name);
    match (real, path.rfind('\\')) {
        (Some(name), Some(i)) => format!("{}{name}", &path[..=i]),
        _ => path.to_string(),
    }
}

pub fn which(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let all = o.any(&["a", "all"]);
    let mut out = Out::new();
    let mut r = i32::from(o.args.is_empty());
    for a in &o.args {
        let name = a.text.as_str();
        let mut found = false;
        if crate::builtin::find(name).is_some_and(|(_, suffix)| suffix.is_empty()) {
            out.line(&format!("{name}: shell built-in command"));
            found = true;
            if !all {
                continue;
            }
        }
        let mut programs: Vec<String> = Vec::new();
        if all && !name.contains(['\\', '/', ':']) {
            // every folder a command is looked for in, in that order
            let mut folders = Vec::new();
            if get_env("NoDefaultCurrentDirectoryInExePath").is_none() {
                folders.push(cwd());
            }
            folders
                .extend(get_env("PATH").unwrap_or_default().split(';').map(|d| d.trim_matches('"').to_string()).filter(|d| !d.is_empty()));
            for folder in folders {
                if let Some(p) = sh.find_program(&join(&folder, name)) {
                    if !programs.iter().any(|q| q.eq_ignore_ascii_case(&p)) {
                        programs.push(p);
                    }
                }
            }
        } else {
            programs.extend(sh.find_program(name));
        }
        for p in &programs {
            out.line(&on_disk(p));
            found = true;
        }
        // one of the commands of this file runs only when no program has the name
        if !found && COMMANDS.iter().any(|c| c.name == name.to_ascii_lowercase()) {
            out.line(&format!("{name}: shell built-in command"));
            found = true;
        }
        if !found {
            r = 1;
        }
    }
    r
}

pub fn man(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let words: Vec<String> = split(tail).into_iter().map(|a| a.text).filter(|t| !t.starts_with('-')).collect();
    let Some(name) = words.last() else {
        return fail(cmd, "What manual page do you want?\r\nFor example, try 'man ls'.");
    };
    match lookup(&name.to_ascii_lowercase()) {
        Some(c) => {
            crate::terminal::help(c.usage);
            0
        }
        // the commands Windows has explain themselves
        None => sh.run_command("help", &format!(" {name}")),
    }
}

type AliasLength = unsafe extern "system" fn(*const u16) -> u32;
type AliasRead = unsafe extern "system" fn(*mut u16, u32, *const u16) -> u32;

/// A list the console keeps for this program, NUL between its entries: the aliases, or the history.
fn console_list(length: &[u8], read: &[u8], exe: &[u16]) -> Option<Vec<String>> {
    let (length, read) = (lazy_fn("kernel32.dll", length), lazy_fn("kernel32.dll", read));
    if length.is_null() || read.is_null() {
        return None;
    }
    unsafe {
        let (length, read): (AliasLength, AliasRead) = (std::mem::transmute(length), std::mem::transmute(read));
        let bytes = length(exe.as_ptr());
        if bytes == 0 {
            return Some(Vec::new());
        }
        let mut buf = vec![0u16; bytes as usize / 2 + 2];
        let got = read(buf.as_mut_ptr(), bytes, exe.as_ptr()) as usize / 2;
        Some(buf[..got.min(buf.len())].split(|&c| c == 0).filter(|e| !e.is_empty()).map(String::from_utf16_lossy).collect())
    }
}

/// The aliases of this shell, each as `name=what it stands for`.
pub fn alias_list(sh: &Shell) -> Vec<String> {
    console_list(b"GetConsoleAliasesLengthW\0", b"GetConsoleAliasesW\0", &exe_name(sh)).unwrap_or_default()
}

pub fn motd(_sh: &mut Shell, _cmd: &str, _tail: &str) -> i32 {
    io::out(&crate::dress::welcome_text());
    0
}

pub fn alias(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    type Add = unsafe extern "system" fn(*const u16, *const u16, *const u16) -> BOOL;
    let exe = exe_name(sh);
    let add = lazy_fn("kernel32.dll", b"AddConsoleAliasW\0");
    if add.is_null() {
        return fail(cmd, "this system keeps no aliases");
    }
    let add: Add = unsafe { std::mem::transmute(add) };
    let known = || console_list(b"GetConsoleAliasesLengthW\0", b"GetConsoleAliasesW\0", &exe).unwrap_or_default();
    // as an alias is written in a Unix shell: without the "all the arguments" that DOSKEY wants spelled out
    let shown = |entry: &str| match entry.split_once('=') {
        Some((name, target)) => format!("alias {name}='{}'", target.strip_suffix(" $*").unwrap_or(target)),
        None => entry.to_string(),
    };
    let words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    let mut out = Out::new();
    let mut r = 0;
    if cmd == "unalias" {
        if words.is_empty() {
            return fail(cmd, "usage: unalias name...");
        }
        for name in &words {
            let names: Vec<String> = if name == "-a" {
                known().iter().filter_map(|e| e.split_once('=').map(|x| x.0.to_string())).collect()
            } else {
                vec![name.clone()]
            };
            for n in &names {
                let there = known().iter().any(|e| e.split_once('=').is_some_and(|x| x.0.eq_ignore_ascii_case(n)));
                if !there || unsafe { add(w(n).as_ptr(), null(), exe.as_ptr()) } == 0 {
                    r = out.fail(cmd, &format!("{n}: not found"));
                }
            }
        }
        return r;
    }
    if words.is_empty() || words.iter().all(|w| w == "-p") {
        for entry in known() {
            out.line(&shown(&entry));
        }
        return 0;
    }
    for word in words.iter().filter(|w| *w != "-p") {
        match word.split_once('=') {
            Some((name, value)) if !name.is_empty() => {
                // a macro runs with what was typed after it only if it says where that goes
                let target = if value.contains('$') { value.to_string() } else { format!("{value} $*") };
                if unsafe { add(w(name).as_ptr(), w(&target).as_ptr(), exe.as_ptr()) } == 0 {
                    r = out.fail(cmd, "this console does not keep aliases");
                }
            }
            _ => match known().iter().find(|e| e.split_once('=').is_some_and(|x| x.0.eq_ignore_ascii_case(word))) {
                Some(entry) => out.line(&shown(entry)),
                None => r = out.fail(cmd, &format!("{word}: not found")),
            },
        }
    }
    r
}

pub fn history(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let exe = exe_name(sh);
    let words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    if sh.fancy && words.iter().any(|w| w == "-c") {
        crate::edit::forget(sh);
        return 0;
    }
    if words.iter().any(|w| w == "-c") {
        type Expunge = unsafe extern "system" fn(*const u16);
        let f = lazy_fn("kernel32.dll", b"ExpungeConsoleCommandHistoryW\0");
        if f.is_null() {
            return fail(cmd, "this system keeps no history");
        }
        let f: Expunge = unsafe { std::mem::transmute(f) };
        unsafe { f(exe.as_ptr()) };
        return 0;
    }
    let count = match words.first().map(|w| w.parse::<usize>()) {
        None => usize::MAX,
        Some(Ok(n)) => n,
        Some(Err(_)) => return fail(cmd, &format!("{}: numeric argument required", words[0])),
    };
    let theme = Palette::new(crate::dress::colour());
    if !sh.history.is_empty() {
        // the editor here keeps the lines itself, and from one window to the next
        let mut out = Out::new();
        let skip = sh.history.len().saturating_sub(count);
        for (i, line) in sh.history.iter().enumerate().skip(skip) {
            out.line(&format!("{}{:>5}{}  {line}", theme.accent, i + 1, theme.off));
        }
        return 0;
    }
    match console_list(b"GetConsoleCommandHistoryLengthW\0", b"GetConsoleCommandHistoryW\0", &exe) {
        Some(lines) if !lines.is_empty() => {
            let mut out = Out::new();
            let skip = lines.len().saturating_sub(count);
            for (i, line) in lines.iter().enumerate().skip(skip) {
                out.line(&format!("{}{:>5}{}  {line}", theme.accent, i + 1, theme.off));
            }
            0
        }
        // a console that does not hand its history over like that may still tell DOSKEY
        _ => sh.run_command("doskey", " /history"),
    }
}

// ---- requests passed on ----------------------------------------------------------------------------

pub fn sudo(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    type ShellExecuteExW = unsafe extern "system" fn(*mut SHELLEXECUTEINFOW) -> BOOL;
    let f = lazy_fn("shell32.dll", b"ShellExecuteExW\0");
    if f.is_null() {
        return fail(cmd, "cannot ask for elevation on this system");
    }
    let f: ShellExecuteExW = unsafe { std::mem::transmute(f) };
    let mut command = tail.trim();
    while command.starts_with('-') {
        let (option, after) = head_word(command);
        if !matches!(option, "-i" | "-s" | "-E" | "-H" | "--") {
            return fail(cmd, &format!("unsupported option '{option}'"));
        }
        command = after.trim();
    }
    // an administrator's shell of its own, in this folder, that stays open to show what the command said
    let here = cwd();
    let bridge = if sh.bridge { "/BRIDGE " } else { "" };
    let params =
        if command.is_empty() { format!("{bridge}/k cd /d \"{here}\"") } else { format!("{bridge}/k cd /d \"{here}\" & {command}") };
    let (verb, file, wparams, dir) = (w("runas"), w(&sh.self_exe), w(&params), w(&here));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    // no error boxes: what goes wrong is said here
    info.fMask = 0x400;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = wparams.as_ptr();
    info.lpDirectory = dir.as_ptr();
    info.nShow = 1;
    if unsafe { f(&mut info) } == 0 {
        let code = last_error();
        // 1223: the question Windows asked was answered with No
        return fail(
            cmd,
            &if code == 1223 { "a password is required (the elevation prompt was declined)".to_string() } else { os_error(code) },
        );
    }
    0
}

pub fn apt(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    let yes = words.iter().any(|w| matches!(w.as_str(), "-y" | "--yes" | "--assume-yes"));
    let mut plain = words.iter().filter(|w| !w.starts_with('-'));
    let Some(verb) = plain.next() else {
        return fail(cmd, &format!("usage: {cmd} install|remove|search|show|list|update|upgrade [package]"));
    };
    let packages: String = plain.map(|p| format!(" {}", quote(p))).collect();
    // -y answers every question with yes, and winget's questions are its agreements
    let agree = if yes { " --accept-package-agreements --accept-source-agreements" } else { "" };
    let needs_package = matches!(verb.as_str(), "install" | "reinstall" | "remove" | "purge" | "uninstall" | "search" | "show" | "info");
    if needs_package && packages.is_empty() {
        return fail(cmd, &format!("{verb}: which package?"));
    }
    let mapped = match verb.as_str() {
        "install" | "reinstall" => format!(" install{packages}{agree}"),
        "remove" | "purge" | "uninstall" => format!(" uninstall{packages}"),
        "search" => format!(" search{packages}"),
        "show" | "info" => format!(" show{packages}"),
        "list" => format!(" list{packages}"),
        "update" => " source update".to_string(),
        "upgrade" | "full-upgrade" | "dist-upgrade" if packages.is_empty() => format!(" upgrade --all{agree}"),
        "upgrade" | "full-upgrade" | "dist-upgrade" => format!(" upgrade{packages}{agree}"),
        other => {
            return fail(
                cmd,
                &format!("'{other}' has no winget counterpart (install, remove, search, show, list, update and upgrade have)"),
            )
        }
    };
    io::errln(&format!("+ winget{mapped}"));
    sh.run_command("winget", &mapped)
}

pub fn wget(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(
        cmd,
        tail,
        &["O", "output-document", "P", "directory-prefix", "U", "user-agent", "t", "tries", "T", "timeout", "header"],
        Numbers::Flags
    );
    if o.args.is_empty() {
        return fail(cmd, "missing URL");
    }
    let mut common = String::from(" -L");
    if o.any(&["q", "quiet"]) {
        // quiet, but a failure is still said
        common.push_str(" -sS");
    }
    if o.any(&["c", "continue"]) {
        common.push_str(" -C -");
    }
    if o.has("no-check-certificate") {
        common.push_str(" -k");
    }
    if let Some(agent) = o.val(&["U", "user-agent"]) {
        common.push_str(&format!(" -A \"{agent}\""));
    }
    for header in o.vals(&["header"]) {
        common.push_str(&format!(" -H \"{header}\""));
    }
    if let Some(n) = o.val(&["t", "tries"]) {
        common.push_str(&format!(" --retry {n}"));
    }
    if let Some(n) = o.val(&["T", "timeout"]) {
        common.push_str(&format!(" --connect-timeout {n}"));
    }
    if let Some(dir) = o.val(&["P", "directory-prefix"]) {
        common.push_str(&format!(" --create-dirs --output-dir \"{}\"", to_windows(dir)));
    }
    sh.fs_touched = true;
    let mut r = 0;
    for a in &o.args {
        let url = a.text.as_str();
        let target = match o.val(&["O", "output-document"]) {
            Some("-") => String::new(),
            Some(file) => format!(" -o \"{}\"", to_windows(file)),
            None => {
                // the last part of the address is the file's name; an address without one is a page
                let path = url.split(['?', '#']).next().unwrap_or(url);
                let after_host = path.split_once("://").map_or(path, |x| x.1);
                if after_host.contains('/') && !after_host.ends_with('/') {
                    " -O".to_string()
                } else {
                    " -o index.html".to_string()
                }
            }
        };
        let code = sh.run_command("curl", &format!("{common}{target} \"{url}\""));
        if code != 0 {
            r = code;
        }
    }
    r
}

pub fn unzip(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "x"], Numbers::Flags);
    let mut names = o.texts();
    if names.is_empty() {
        return fail(cmd, "usage: unzip [-l] archive [-d folder]");
    }
    let mut archive = to_windows(&names.remove(0));
    if !exists(&archive) && exists(&format!("{archive}.zip")) {
        archive.push_str(".zip");
    }
    if o.any(&["l", "v", "t"]) {
        return sh.run_command("tar", &format!(" -tvf \"{archive}\""));
    }
    let mut args = format!(" -xf \"{archive}\"");
    if let Some(dir) = o.val(&["d"]) {
        let dir = to_windows(dir);
        // tar goes into a folder only if it is there
        if !is_dir(&dir) && super::files::mkdir(sh, cmd, &format!(" -p \"{dir}\"")) != 0 {
            return 1;
        }
        args.push_str(&format!(" -C \"{dir}\""));
    }
    if o.has("n") {
        // never overwrite
        args.push_str(" -k");
    }
    for member in &names {
        args.push_str(&format!(" \"{member}\""));
    }
    sh.fs_touched = true;
    sh.run_command("tar", &args)
}

pub fn zip(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let mut names = operands(&o.args);
    if names.len() < 2 {
        return fail(cmd, "usage: zip [-r] archive file...");
    }
    let mut archive = names.remove(0);
    if !base_name(&archive).contains('.') {
        archive.push_str(".zip");
    }
    // -a: the kind of archive is what its name says. tar takes folders whole, as zip -r does.
    let mut args = format!(" -a -c -f \"{archive}\"");
    for n in &names {
        args.push_str(&format!(" \"{n}\""));
    }
    sh.fs_touched = true;
    sh.run_command("tar", &args)
}

pub fn ifconfig(sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    let all = split(tail).iter().any(|a| a.text == "-a");
    sh.run_command("ipconfig", if all { " /all" } else { "" })
}

pub fn traceroute(sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    sh.run_command("tracert", tail)
}

pub fn editor(sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    // the editor the user has named, as Unix programs look for it; Notepad otherwise
    let program = get_env("EDITOR").or_else(|| get_env("VISUAL")).filter(|e| !e.trim().is_empty()).unwrap_or_else(|| "notepad".to_string());
    let files: String = operands(&split(tail).into_iter().filter(|a| a.quoted || !a.text.starts_with(['-', '+'])).collect::<Vec<_>>())
        .iter()
        .map(|f| format!(" \"{f}\""))
        .collect();
    sh.fs_touched = true;
    let (name, rest) = head_word(&program);
    sh.run_command(name, &format!("{rest}{files}"))
}

pub fn open(sh: &mut Shell, _cmd: &str, tail: &str) -> i32 {
    let targets: Vec<String> = split(tail)
        .into_iter()
        .map(|a| if a.text.contains("://") || a.text.starts_with("mailto:") { a.text } else { to_windows(&a.text) })
        .collect();
    if targets.is_empty() {
        return sh.run_command("start", " \"\" .");
    }
    let mut r = 0;
    for t in &targets {
        r |= sh.run_command("start", &format!(" \"\" \"{t}\""));
    }
    r
}

pub fn clear(sh: &mut Shell, _cmd: &str, _tail: &str) -> i32 {
    sh.run_command("cls", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, m: i64, d: i64, h: i64, min: i64, s: i64) -> Moment {
        let unix = civil_secs(y, m, d, h, min, s);
        moment(file_time(unix), true)
    }

    #[test]
    fn formats() {
        let m = at(2026, 12, 10, 14, 5, 9);
        assert_eq!(strftime("%Y-%m-%d %H:%M:%S", &m), "2026-12-10 14:05:09");
        assert_eq!(strftime("%F %T %s", &m), format!("2026-12-10 14:05:09 {}", m.unix));
        assert_eq!(strftime("%a %A %b %B %e %j", &m), "Thu Thursday Dec December 10 344");
        assert_eq!(strftime("%I:%M %p %-I %_H %u %w", &m), "02:05 PM 2 14 4 4");
        assert_eq!(strftime("%z %:z %Z %%", &m), "+0000 +00:00 UTC %");
        assert_eq!(strftime("%^a %y %C %D %R", &m), "THU 26 20 12/10/26 14:05");
        assert_eq!(strftime("%q %", &m), "%q %");
        let m = at(2026, 3, 5, 0, 0, 0);
        assert_eq!(strftime("%e|%-d|%d|%l", &m), " 5|5|05|12");
    }

    #[test]
    fn weeks() {
        // days whose ISO week belongs to another year
        assert_eq!(strftime("%G-W%V", &at(2021, 1, 3, 0, 0, 0)), "2020-W53");
        assert_eq!(strftime("%G-W%V", &at(2024, 12, 30, 0, 0, 0)), "2025-W01");
        assert_eq!(strftime("%G-W%V %U %W", &at(2026, 12, 10, 0, 0, 0)), "2026-W50 49 49");
        assert_eq!(strftime("%V", &at(2026, 1, 1, 0, 0, 0)), "01");
    }

    #[test]
    fn dates() {
        assert_eq!(when("@0", true), Some(file_time(0)));
        assert_eq!(when("2026-12-10", true), Some(file_time(civil_secs(2026, 12, 10, 0, 0, 0))));
        assert_eq!(when("2026-12-10T14:05:09Z", false), Some(file_time(civil_secs(2026, 12, 10, 14, 5, 9))));
        assert_eq!(when("2026-12-10 14:05", true), Some(file_time(civil_secs(2026, 12, 10, 14, 5, 0))));
        assert_eq!(when("2026-13-10", true), None);
        assert_eq!(when("soon", true), None);
        let now = now_ft();
        let near = |a: Option<u64>, b: i64| a.is_some_and(|a| (a as i64 - (now as i64 + b * 10_000_000)).abs() < 50_000_000);
        assert!(near(when("yesterday", false), -86400));
        assert!(near(when("3 days ago", false), -3 * 86400));
        assert!(near(when("+2 hours", false), 7200));
        assert!(near(when("next week", false), 7 * 86400));
        // a local time goes there and back
        let ft = from_local(civil_secs(2026, 7, 1, 12, 0, 0));
        let (st, _) = local(ft);
        assert_eq!((st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute), (2026, 7, 1, 12, 0));
    }

    #[test]
    fn exports() {
        set_env("CMDRS_T_A", Some("one"));
        assert_eq!(dollars("$CMDRS_T_A/x ${CMDRS_T_A}y $5 $ $CMDRS_T_NONE."), "one/x oney $5 $ .");
        assert_eq!(path_list("C:\\a;D:\\b"), "C:\\a;D:\\b");
        assert_eq!(path_list("$CMDRS_T_A:C:\\x:D:/y:rel"), "one;C:\\x;D:/y;rel");
        assert_eq!(path_list("/mnt/c/tools:./bin"), "C:\\tools;.\\bin");
        set_env("CMDRS_T_A", None);
        assert!(is_assignment("A=1") && is_assignment("ProgramFiles(x86)=x") && is_assignment("A="));
        assert!(!is_assignment("=x") && !is_assignment("a b=1") && !is_assignment("1A=2") && !is_assignment("plain"));
    }

    #[test]
    fn words() {
        assert_eq!(head_word("  dir /s \"a b\""), ("dir", " /s \"a b\""));
        assert_eq!(head_word(" \"my tool\" x"), ("\"my tool\"", " x"));
        assert_eq!(head_word("one"), ("one", ""));
        assert_eq!(head_word("   "), ("", ""));
        assert_eq!(short_name("Notepad.EXE"), "Notepad");
        assert_eq!(short_name("exe"), "exe");
        assert_eq!(cpu_clock(3_725 * 10_000_000, false), "01:02:05");
        assert_eq!(cpu_clock(125 * 10_000_000, true), "2:05");
    }

    #[test]
    fn this_process_is_listed() {
        let me = unsafe { GetCurrentProcessId() };
        let list = processes();
        let mine = list.iter().find(|p| p.pid == me).expect("the test's own process");
        assert!(mine.name.to_ascii_lowercase().ends_with(".exe"));
        assert!(mine.rss > 0 && mine.start > 0);
        let line = command_line(me, &mut Vec::new()).expect("its command line");
        assert!(!line.is_empty());
        assert!(Tokens::new().user(me, &mut Accounts::new()).is_some());
    }
}
