//! What a window that is typed into wears, where cmd.exe wears nothing: a welcome when it opens and a
//! prompt in colour, in the manner of a Linux terminal. All of it is off under /D, with CMDRS_BRIDGE=0
//! and with CMDRS_PLAIN set, and then the window looks as cmd.exe's does.

use crate::io;
use crate::shell::Shell;
use crate::win::*;

/// The welcome is printed before the editor configures the console. A fresh
/// console can have VT output disabled even on a system that supports it.
pub fn colour() -> bool {
    if get_env("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    let out = io::stdout();
    let mut mode = 0;
    unsafe {
        GetConsoleMode(out, &mut mode) != 0
            && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 || SetConsoleMode(out, mode | 1 | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0)
    }
}

fn home() -> Option<String> {
    get_env("USERPROFILE").filter(|h| !h.is_empty())
}

/// A file in the user's own folder.
pub fn home_file(name: &str) -> Option<String> {
    home().map(|h| format!("{}\\{name}", h.trim_end_matches('\\')))
}

/// A path with the user's own folder written `~`.
fn short(path: &str) -> String {
    if let Some(h) = home() {
        let h = h.trim_end_matches('\\');
        if path.len() >= h.len()
            && path.is_char_boundary(h.len())
            && path[..h.len()].eq_ignore_ascii_case(h)
            && (path.len() == h.len() || path.as_bytes()[h.len()] == b'\\')
        {
            return format!("~{}", &path[h.len()..]);
        }
    }
    path.to_string()
}

/// The branch of the git repository a folder is in: looked for in `.git` here and in the folders above.
pub fn branch(dir: &str) -> Option<String> {
    // a folder on another machine is not walked at every prompt
    if dir.starts_with("\\\\") {
        return None;
    }
    let mut at = dir.trim_end_matches('\\');
    for _ in 0..32 {
        let dot = format!("{at}\\.git");
        let attr = unsafe { GetFileAttributesW(w(&dot).as_ptr()) };
        if attr != u32::MAX {
            // a folder, or (in a worktree or submodule) a file that says where the folder is
            let head = if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                format!("{dot}\\HEAD")
            } else {
                let text = String::from_utf8_lossy(&io::read_file(&dot).ok()?).into_owned();
                let to = text.trim().strip_prefix("gitdir:")?.trim().replace('/', "\\");
                if to.contains(':') || to.starts_with('\\') {
                    format!("{to}\\HEAD")
                } else {
                    format!("{at}\\{to}\\HEAD")
                }
            };
            let text = String::from_utf8_lossy(&io::read_file(&head).ok()?).into_owned();
            let text = text.trim();
            return Some(match text.strip_prefix("ref: refs/heads/") {
                Some(name) => name.to_string(),
                None => text.chars().take(7).collect(),
            });
        }
        at = &at[..at.rfind('\\')?];
        if at.len() < 2 {
            return None;
        }
    }
    None
}

fn clock(st: &SYSTEMTIME, seconds: bool, twelve: bool) -> String {
    let hour = if twelve {
        if st.wHour % 12 == 0 {
            12
        } else {
            st.wHour % 12
        }
    } else {
        st.wHour
    };
    if seconds {
        format!("{hour:02}:{:02}:{:02}", st.wMinute, st.wSecond)
    } else {
        format!("{hour:02}:{:02}", st.wMinute)
    }
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A prompt written the way bash's PS1 is: \u user, \h host, \w folder, \W its last part, \$ the mark,
/// \t \T \@ \A the time, \d the date, \n a new line, \e escape, \[ \] around what takes no room.
/// Of our own: \g the git branch, \? the last exit code.
pub fn ps1(format: &str, sh: &Shell) -> String {
    let mut out = String::with_capacity(96);
    let st = now();
    let mut it = format.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(code) = it.next() else {
            out.push('\\');
            break;
        };
        match code {
            'u' => out.push_str(&get_env("USERNAME").unwrap_or_default()),
            'h' | 'H' => out.push_str(&get_env("COMPUTERNAME").unwrap_or_default()),
            'w' => out.push_str(&short(&cwd())),
            'W' => {
                let dir = short(&cwd());
                let last = dir.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_string();
                out.push_str(if last.is_empty() { &dir } else { &last });
            }
            '$' => out.push('$'),
            't' => out.push_str(&clock(&st, true, false)),
            'T' => out.push_str(&clock(&st, true, true)),
            'A' => out.push_str(&clock(&st, false, false)),
            '@' => out.push_str(&format!("{} {}", clock(&st, false, true), if st.wHour < 12 { "AM" } else { "PM" })),
            'd' => out.push_str(&format!(
                "{} {} {:02}",
                &DAYS[st.wDayOfWeek as usize % 7][..3],
                &MONTHS[(st.wMonth as usize + 11) % 12][..3],
                st.wDay
            )),
            'n' => out.push_str("\r\n"),
            'r' => out.push('\r'),
            'e' => out.push('\x1b'),
            'a' => out.push('\x07'),
            's' => out.push_str("cmd-rs"),
            'v' | 'V' => out.push_str(env!("CARGO_PKG_VERSION")),
            'g' => {
                if let Some(b) = branch(&cwd()) {
                    out.push_str(&format!(" ({b})"));
                }
            }
            '?' => out.push_str(&sh.errorlevel.to_string()),
            '[' | ']' => {}
            '\\' => out.push('\\'),
            '0' => {
                // \033: a character by its octal number
                let mut n = 0u32;
                let mut digits = 0;
                while digits < 2 {
                    match it.peek().and_then(|d| d.to_digit(8)) {
                        Some(d) => {
                            n = n * 8 + d;
                            digits += 1;
                            it.next();
                        }
                        None => break,
                    }
                }
                out.push(char::from_u32(n).unwrap_or('?'));
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// The prompt of a dressed window, or None where cmd's own PROMPT is to be shown: PS1 if there is one,
/// and where PROMPT was left as it comes, user@machine, the folder, the git branch, and a `>` that
/// turns red after a command that failed.
pub fn prompt(sh: &Shell) -> Option<String> {
    if !sh.fancy {
        return None;
    }
    if let Some(format) = get_env("PS1").filter(|p| !p.is_empty()) {
        return Some(ps1(&format, sh));
    }
    if get_env("PROMPT").is_some_and(|p| !p.eq_ignore_ascii_case("$P$G")) {
        return None;
    }
    let (user, host) = (get_env("USERNAME").unwrap_or_default(), get_env("COMPUTERNAME").unwrap_or_default());
    let dir = short(&cwd());
    let branch = branch(&cwd()).map(|b| format!(" ({b})")).unwrap_or_default();
    let width = console_width();
    let prefix = crate::complete::cells(&format!("{user}@{host}:{dir}{branch}"));
    let br = if prefix + 2 + 20 > width { "\r\n" } else { "" };
    Some(if colour() {
        let mark = if sh.errorlevel == 0 { "" } else { "\x1b[31m" };
        format!("\x1b[1;32m{user}@{host}\x1b[0m:\x1b[1;34m{dir}\x1b[0m\x1b[33m{branch}\x1b[0m{br}{mark}>\x1b[0m ")
    } else {
        format!("{user}@{host}:{dir}{branch}{br}> ")
    })
}

fn console_width() -> usize {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(io::stdout(), &mut info) } != 0 && info.dwSize.x > 0 {
        info.dwSize.x as usize
    } else {
        80
    }
}

fn amount(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut k = 0;
    while v >= 1024.0 && k < 4 {
        v /= 1024.0;
        k += 1;
    }
    if v >= 100.0 || k == 0 {
        format!("{v:.0} {}", UNITS[k])
    } else {
        format!("{v:.1} {}", UNITS[k])
    }
}

/// The lines of the welcome: who, when, and how the machine is. Then the user's own words, if a file
/// `.cmdrs_motd` in their folder has any.
pub fn welcome_text() -> String {
    let st = now();
    let (bold, dim, key, off) = if colour() { ("\x1b[1m", "\x1b[90m", "\x1b[36m", "\x1b[0m") } else { ("", "", "", "") };
    let mut text = String::with_capacity(512);
    text.push_str(&format!(
        "\r\nWelcome back, {bold}{}{off}.  {dim}{} {} {} {}, {}{off}\r\n\r\n",
        get_env("USERNAME").unwrap_or_default(),
        DAYS[st.wDayOfWeek as usize % 7],
        st.wDay,
        MONTHS[(st.wMonth as usize + 11) % 12],
        st.wYear,
        clock(&st, false, false)
    ));
    let up = unsafe { GetTickCount64() } / 1000;
    let up = if up >= 86400 {
        format!("{} days, {}:{:02}", up / 86400, up / 3600 % 24, up / 60 % 60)
    } else {
        format!("{}:{:02}", up / 3600, up / 60 % 60)
    };
    let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut memory) };
    let used = memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys);
    let percent = |part: u64, whole: u64| if whole == 0 { 0 } else { (part as f64 * 100.0 / whole as f64).round() as u64 };
    let mut facts = vec![("Uptime", up), ("Memory", format!("{}% of {}", percent(used, memory.ullTotalPhys), amount(memory.ullTotalPhys)))];
    let dir = cwd();
    if dir.as_bytes().get(1) == Some(&b':') {
        let root = format!("{}\\", &dir[..2]);
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(w(&root).as_ptr(), &mut avail, &mut total, &mut free) } != 0 && total > 0 {
            facts.push(("Disk", format!("{} {}% of {}", &dir[..2], percent(total - free, total), amount(total))));
        }
    }
    let single = facts.iter().map(|(k, v)| k.len() + v.len() + 4).sum::<usize>() < console_width();
    for (i, (name, value)) in facts.iter().enumerate() {
        if single {
            if i != 0 {
                text.push_str("   ");
            }
            text.push_str(&format!("{key}{name}{off} {value}"));
        } else {
            text.push_str(&format!("{key}{name:<8}{off}{value}\r\n"));
        }
    }
    if single {
        text.push_str("\r\n");
    }
    text.push_str(&format!("\r\n{dim}Try  ls -l    Help  man grep    Updates  update self --check{off}\r\n"));
    if let Some(own) = home_file(".cmdrs_motd").and_then(|f| io::read_file(&f).ok()) {
        let own = String::from_utf8_lossy(&own);
        let own = own.trim_start_matches('\u{feff}').trim_end();
        if !own.is_empty() {
            text.push_str("\r\n");
            for line in own.lines() {
                text.push_str(line);
                text.push_str("\r\n");
            }
        }
    }
    text
}

/// Whether the welcome is wanted: not with CMDRS_WELCOME=0, and not where a file `.hushlogin` says so,
/// as it does on Linux.
pub fn greets() -> bool {
    if get_env("CMDRS_WELCOME").is_some_and(|v| v.trim() == "0") {
        return false;
    }
    !home_file(".hushlogin").is_some_and(|f| unsafe { GetFileAttributesW(w(&f).as_ptr()) } != u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts() {
        let sh = Shell::new();
        assert_eq!(ps1("a\\\\b\\$ ", &sh), "a\\b$ ");
        assert_eq!(ps1("\\[\\e[1m\\]x\\[\\033[0m\\]", &sh), "\x1b[1mx\x1b[0m");
        assert_eq!(ps1("\\s-\\?", &sh), "cmd-rs-0");
        assert!(ps1("\\w", &sh).len() > 0);
        assert_eq!(ps1("\\q", &sh), "\\q");
    }

    #[test]
    fn sizes() {
        assert_eq!(amount(512), "512 B");
        assert_eq!(amount(1536), "1.5 KiB");
        assert_eq!(amount(34 << 30), "34.0 GiB");
        assert_eq!(amount(2000u64 << 30), "2.0 TiB");
    }

    #[test]
    fn this_repository_has_no_branch_or_one() {
        // only that looking does not fail, wherever the tests are run
        let _ = branch(&cwd());
        assert_eq!(branch("\\\\server\\share\\x"), None);
    }
}
