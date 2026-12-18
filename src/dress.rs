//! What a window that is typed into wears, where cmd.exe wears nothing: a welcome when it opens and a
//! prompt in colour, in the manner of a Linux terminal. All of it is off under /D, with CMDRS_BRIDGE=0
//! and with CMDRS_PLAIN set, and then the window looks as cmd.exe's does.

use crate::io;
use crate::shell::Shell;
use crate::win::*;

/// The welcome is printed before the editor configures the console. A fresh
/// console can have VT output disabled even on a system that supports it.
pub fn colour() -> bool {
    crate::terminal::enabled(io::stdout())
}

fn home() -> Option<String> {
    get_env("USERPROFILE").filter(|h| !h.is_empty())
}

/// A file in the user's own folder.
pub fn home_file(name: &str) -> Option<String> {
    home().map(|h| format!("{}\\{name}", h.trim_end_matches('\\')))
}

/// A path with the user's own folder written `~`, and without characters that would move the terminal (a
/// folder may have those of 128 to 159 in its name, and some disks take them all).
fn short(path: &str) -> String {
    if let Some(h) = home() {
        let h = h.trim_end_matches('\\');
        if path.len() >= h.len()
            && path.is_char_boundary(h.len())
            && path[..h.len()].eq_ignore_ascii_case(h)
            && (path.len() == h.len() || path.as_bytes()[h.len()] == b'\\')
        {
            return crate::terminal::safe(&format!("~{}", &path[h.len()..]));
        }
    }
    crate::terminal::safe(path)
}

/// The folder a `gitdir:` file sends to, or None where it leads off this machine. Anyone can write that file
/// (it comes along in an archive or on a stick), and a prompt must not reach for `\\server` because of it:
/// Windows would sign in there.
fn git_folder(at: &str, to: &str) -> Option<String> {
    let to = to.replace('/', "\\");
    let (drive, rest) = match to.as_bytes() {
        [d, b':', b'\\', ..] if d.is_ascii_alphabetic() => to.split_at(2),
        _ => ("", to.as_str()),
    };
    if rest.is_empty() || rest.starts_with("\\\\") || rest.contains([':', '?', '*', '"', '<', '>', '|']) || rest.contains(char::is_control)
    {
        return None;
    }
    if !drive.is_empty() {
        // 4: a drive letter given to a share. The drive the user is on is one they chose.
        let same = at.get(..2).is_some_and(|d| d.eq_ignore_ascii_case(drive));
        if !same && unsafe { GetDriveTypeW(w(&format!("{drive}\\")).as_ptr()) } == 4 {
            return None;
        }
        return Some(to);
    }
    Some(if rest.starts_with('\\') { format!("{}{to}", at.get(..2)?) } else { format!("{at}\\{to}") })
}

/// Whether no link on the way to `path` leads off this machine. `known`: how much of it the user is in already.
fn stays_here(path: &str, known: usize, depth: usize) -> bool {
    let mut end = known;
    loop {
        end = match path[(end + 1).min(path.len())..].find('\\') {
            Some(k) => end + 1 + k,
            None => path.len(),
        };
        let part = &path[..end];
        let attr = unsafe { GetFileAttributesW(w(part).as_ptr()) };
        if attr == u32::MAX {
            return false;
        }
        if attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            // reading where a link leads does not go there
            if let Ok(to) = std::fs::read_link(part) {
                let to = to.to_string_lossy();
                let to = to.strip_prefix("\\\\?\\").unwrap_or(&to);
                let folder = part.rfind('\\').map_or("", |k| &part[..k]);
                // (a disk mounted in a folder has no letter)
                let disk = to.starts_with("Volume{");
                if !disk && (depth == 0 || !git_folder(folder, to).is_some_and(|t| stays_here(&t, 2, depth - 1))) {
                    return false;
                }
            }
        }
        if end == path.len() {
            return true;
        }
    }
}

/// The first line of a small file git wrote.
fn first_line(path: &str, known: usize) -> Option<String> {
    use std::io::Read;
    if !stays_here(path, known, 4) {
        return None;
    }
    let mut start = Vec::new();
    std::fs::File::open(path).ok()?.take(4096).read_to_end(&mut start).ok()?;
    Some(String::from_utf8_lossy(&start).lines().next()?.trim().to_string())
}

/// What HEAD says: the branch, or the start of a commit's number. Nothing that git would not write is shown:
/// it has no control characters in a name, and one here would be for the terminal.
fn head_name(line: &str) -> Option<String> {
    let name = match line.strip_prefix("ref:") {
        Some(name) => {
            let name = name.trim();
            name.strip_prefix("refs/heads/").or(name.strip_prefix("refs/")).unwrap_or(name)
        }
        None if line.len() >= 7 && line.bytes().all(|b| b.is_ascii_hexdigit()) => &line[..7],
        None => return None,
    };
    (!name.is_empty() && crate::terminal::safe(name) == name).then(|| name.to_string())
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
            if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
                return head_name(&first_line(&format!("{dot}\\HEAD"), at.len())?);
            }
            let folder = git_folder(at, first_line(&dot, at.len())?.strip_prefix("gitdir:")?.trim())?;
            let inside = folder.get(..at.len()).is_some_and(|f| f == at);
            return head_name(&first_line(&format!("{}\\HEAD", folder.trim_end_matches('\\')), if inside { at.len() } else { 2 })?);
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
        if st.wHour.is_multiple_of(12) {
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
    let width = io::console_width();
    let prefix = crate::terminal::width(&format!("{user}@{host}:{dir}{branch}"));
    let br = if prefix + 2 + 20 > width { "\r\n" } else { "" };
    Some(if colour() {
        let mark = if sh.errorlevel == 0 { "" } else { "\x1b[31m" };
        format!("\x1b[1;32m{user}@{host}\x1b[0m:\x1b[1;34m{dir}\x1b[0m\x1b[33m{branch}\x1b[0m{br}{mark}>\x1b[0m ")
    } else {
        format!("{user}@{host}:{dir}{branch}{br}> ")
    })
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
    let p = crate::terminal::Palette::new(colour());
    let (bold, dim, key, off) = (p.bold, p.muted, p.accent, p.off);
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
    let single = facts.iter().map(|(k, v)| k.len() + v.len() + 4).sum::<usize>() < io::console_width();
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
    let hint = if get_env("CMDRS_RECOVERY").as_deref() == Some("0") || get_env("CMDRS_EDITOR").as_deref() == Some("0") {
        "Try  ls -l    Help  man grep    Updates  update self --check"
    } else {
        "Try  ls -l    Help  man session    Resume  session restore"
    };
    text.push_str(&format!("\r\n{dim}{hint}{off}\r\n"));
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
        assert!(!ps1("\\w", &sh).is_empty());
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

    #[test]
    fn head_is_shown_only_as_git_writes_it() {
        assert_eq!(head_name("ref: refs/heads/feature/x-1").as_deref(), Some("feature/x-1"));
        assert_eq!(head_name("ref: refs/heads/tär").as_deref(), Some("tär"));
        assert_eq!(head_name("0123456789abcdef0123456789abcdef01234567").as_deref(), Some("0123456"));
        for bad in ["ref: refs/heads/a\x1b]0;T\x07", "ref: refs/heads/a\u{9b}31m", "\x1b[2J\x1b[31m", "ref: refs/heads/", "", "hello world"]
        {
            assert_eq!(head_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_git_folder_is_on_this_machine() {
        let at = "C:\\work\\sub";
        assert_eq!(git_folder(at, "../.git/modules/sub").as_deref(), Some("C:\\work\\sub\\..\\.git\\modules\\sub"));
        assert_eq!(git_folder(at, "C:/repo/.git/worktrees/w").as_deref(), Some("C:\\repo\\.git\\worktrees\\w"));
        assert_eq!(git_folder(at, "/repo/.git").as_deref(), Some("C:\\repo\\.git"));
        for far in [
            "//server/share/x",
            "\\\\server\\share\\x",
            "//?/C:/repo",
            "//./pipe/x",
            "\\??\\UNC\\server\\x",
            "/\\server/x",
            "C:repo",
            "C://server/x",
            "x:stream",
            "a\x1b[2J",
            "",
        ] {
            assert_eq!(git_folder(at, far), None, "{far:?}");
        }
    }
}
