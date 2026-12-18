//! cmd-rs: a command interpreter that behaves like cmd.exe, written in Rust.

mod bridge;
mod builtin;
mod complete;
mod dress;
mod edit;
mod ember;
mod expand;
mod io;
mod parse;
mod recovery;
mod session;
mod shell;
mod terminal;
mod unix;
mod win;

use complete::{Completer, Input};
use shell::{Shell, Unwind, CTRL_C};
use std::sync::atomic::Ordering;
use win::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "Starts a new instance of the cmd-rs command interpreter.

CMD-RS [/A | /U] [/Q] [/D] [/E:ON | /E:OFF] [/F:ON | /F:OFF] [/V:ON | /V:OFF]
       [/T:fg] [[/S] [/C | /K] string]

/C      Carries out the command specified by string and then terminates
/K      Carries out the command specified by string but remains
/S      Strips the first and last quote of the string after /C or /K
/Q      Turns echo off
/D      Does not run AutoRun commands from the registry
/SESSION  Use a private cmd.exe for ComSpec, PATH and .NET SDK MSBuild Exec
/SESSION:BASIC  Set only ComSpec and PATH in this process and its children
/SESSION:REDIRECT  Also use cmd-rs for System32 cmd.exe in shell commands and SDK Exec
/A      Output to pipes and files uses the console code page (default)
/U      Output to pipes and files is Unicode (UTF-16)
/T:fg   Sets the foreground/background colours (see COLOR /?)
/E:ON   Enables command extensions (default); /E:OFF disables them
/F:ON   Ctrl+F completes file names and Ctrl+D folder names
/V:ON   Enables delayed environment variable expansion using !

Batch files use CMD syntax. At the prompt, Linux-style input
also works: cd /Users, ~/src, ./tool, /mnt/c/x, /dev/null, and Tab completes
all of them. CMDRS_BRIDGE=2 has that inside batch files as well.

The usual Unix commands are built in and run wherever no program of that name
is found: ls cp mv rm cat head tail grep sed awk sort uniq wc cut tr find xargs
diff less ps top kill env date and some eighty more. \"man name\" or \"name --help\"
describes one. CMDRS_BRIDGE=0 turns all of this off.

Use update to check Windows, apps, the Store and Steam. See man update.
Use update self --check to preview a cmd-rs update, or update self to review
and confirm it. Press Enter to decline. Only an interactive prompt can install.
The standalone form cmd-rs.exe --self-update [--check] also works in strict mode.
Other utilities include sysinfo, battery and restartneeded.
At the enhanced prompt, session restore returns to your last closed session.
Use session save work for a named checkpoint. See man session.
Start a new enhanced window with cmd-rs.exe --restore [NAME].

A window that is typed into opens with a welcome, shows a prompt in colour
(PS1 is understood), colours the command as it is typed, offers the rest of a
line from history (Right takes it), searches history with Ctrl+R and keeps it
from one window to the next. /D or CMDRS_PLAIN=1 gives the plain cmd window.";

fn setting(name: &str) -> Option<u32> {
    const KEY: &str = "Software\\Microsoft\\Command Processor";
    reg_dword(HKEY_CURRENT_USER, KEY, name).or_else(|| reg_dword(HKEY_LOCAL_MACHINE, KEY, name))
}

/// The command line after the program's own name.
fn after_program<'a>(cmdline: &'a str, exe: &str) -> &'a str {
    let t = cmdline.trim_start();
    // When CreateProcess receives an explicit image path, argv[0] can be an
    // unquoted full path with spaces. Only consume an exact image-name prefix.
    if let Some(prefix) = t.get(..exe.len()) {
        let rest = &t[exe.len()..];
        if !exe.is_empty() && (rest.is_empty() || rest.starts_with([' ', '\t'])) && prefix.replace('/', "\\").eq_ignore_ascii_case(exe) {
            return rest;
        }
    }
    match t.strip_prefix('"') {
        Some(r) => r.find('"').map_or("", |i| &r[i + 1..]),
        None => t.find([' ', '\t']).map_or("", |i| &t[i..]),
    }
}

/// cmd's rule for the text after /C or /K: a single quoted program name keeps its quotes; otherwise a
/// leading quote and the last quote on the line are removed.
fn command_text(sh: &Shell, rest: &str, strip: bool) -> String {
    let t = rest.trim_start_matches([' ', '\t']);
    let Some(body) = t.strip_prefix('"') else { return t.to_string() };
    if !strip && t.matches('"').count() == 2 {
        let inner = &body[..body.find('"').unwrap_or(body.len())];
        if !inner.contains(['&', '<', '>', '(', ')', '@', '^', '|']) && inner.contains([' ', '\t']) && sh.find_program(inner).is_some() {
            return t.to_string();
        }
    }
    match body.rfind('"') {
        Some(i) => format!("{}{}", &body[..i], &body[i + 1..]),
        None => body.to_string(),
    }
}

#[derive(Default)]
struct Start {
    session: Option<session::Mode>,
    command: Option<String>,
    keep: bool,
    strip: bool,
    no_autorun: bool,
    adapter: bool,
    bridge: bool,
    color: Option<String>,
    help: bool,
    ctrl_keys: bool,
}

/// npm treats an alternate shell name as a POSIX shell. Its lifecycle script
/// is still Windows command text. Only the arguments npm appended use sh quotes.
fn npm_command(text: &str, script: &str) -> Option<String> {
    if script.is_empty() || !text.contains('\'') && !text.contains('^') {
        return None;
    }
    let suffix = text.strip_prefix(script)?.strip_prefix(' ')?;
    let mut line = script.to_owned();
    let mut chars = suffix.chars().peekable();
    while chars.peek().is_some() {
        let mut word = String::new();
        let mut quoted = false;
        while let Some(c) = chars.next() {
            match c {
                '\r' | '\n' => return None,
                '\'' => quoted = !quoted,
                '\\' if !quoted => word.push(chars.next()?),
                ' ' if !quoted => break,
                '&' | '|' | '<' | '>' | '(' | ')' | '"' if !quoted => return None,
                _ => word.push(c),
            }
        }
        if quoted {
            return None;
        }
        line.push(' ');
        // Preserve CRT argument boundaries, including trailing backslashes.
        // Carets keep the command parser from interpreting literal metacharacters.
        let wrap = word.is_empty() || word.contains([' ', '\t', '"']);
        if wrap {
            line.push_str("^\"");
        }
        let mut slashes = 0;
        for c in word.chars() {
            if c == '"' {
                line.extend(std::iter::repeat_n('\\', slashes + 1));
            }
            if matches!(c, '&' | '|' | '<' | '>' | '^' | '(' | ')' | '"') {
                line.push('^');
            }
            line.push(c);
            slashes = if c == '\\' { slashes + 1 } else { 0 };
        }
        if wrap {
            line.extend(std::iter::repeat_n('\\', slashes));
            line.push_str("^\"");
        }
    }
    Some(line)
}

#[cfg(test)]
#[test]
fn npm_only_requotes_forwarded_arguments() {
    let script = "node build.js && node 'own.js'";
    assert_eq!(npm_command(script, script), None);
    assert_eq!(npm_command("echo other 'arg'", script), None);
    assert_eq!(npm_command("node foo && echo 'arg'", "node foo"), None);
    let line = format!(r"{script} 'a b' 'x&y' 'O'\''Brien' ''");
    assert_eq!(npm_command(&line, script), Some(format!("{script} ^\"a b^\" x^&y O'Brien ^\"^\"")));
}

fn parse_switches(sh: &mut Shell, mut rest: &str) -> Start {
    let mut s = Start::default();
    // Node and npm send -c when the shell filename differs from cmd.exe.
    // Decode a single CRT-quoted command only in that adapter mode.
    if let Some(tail) = rest.trim_start().strip_prefix("-c").filter(|t| t.starts_with([' ', '\t'])) {
        let mut args = std::env::args_os().skip(2);
        let text = match (args.next(), args.next()) {
            (Some(arg), None) => arg.to_string_lossy().into_owned(),
            _ => tail.trim_start().to_string(),
        };
        s.command = Some(get_env("npm_lifecycle_script").and_then(|script| npm_command(&text, &script)).unwrap_or(text));
        s.adapter = true;
        s.no_autorun = true;
        return s;
    }
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        let Some(body) = rest.strip_prefix('/') else { break };
        let end = body.find([' ', '\t', '/']).unwrap_or(body.len());
        let switch = &body[..end];
        // Internal pipeline context. An ordinary reader that exits early
        // must not make ECHO diagnostics depend on scheduling.
        if switch == "SCRIPT" {
            sh.scripted = true;
            rest = &body[end..];
            continue;
        }
        if switch == "PIPE:REM" {
            sh.pipe_to_rem = true;
            rest = &body[end..];
            continue;
        }
        if let Some(mode) = session::Mode::parse(switch) {
            s.session = Some(mode);
            rest = &body[end..];
            continue;
        }
        if body.get(..6).is_some_and(|b| b.eq_ignore_ascii_case("bridge")) {
            s.bridge = true;
            rest = &body[6..];
            continue;
        }
        let Some(letter) = body.chars().next() else { break };
        let mut after = &body[letter.len_utf8()..];
        let mut value = "";
        let letter = letter.to_ascii_lowercase();
        if matches!(letter, 't' | 'e' | 'f' | 'v') {
            if let Some(v) = after.strip_prefix(':') {
                let end = v.find([' ', '\t', '/']).unwrap_or(v.len());
                value = &v[..end];
                after = &v[end..];
            }
        }
        let on = !value.eq_ignore_ascii_case("off");
        match letter {
            'c' | 'r' | 'k' => {
                s.command = Some(after.to_string());
                s.keep = letter == 'k';
                break;
            }
            's' => s.strip = true,
            'q' => sh.quiet = true,
            'd' => s.no_autorun = true,
            'a' => io::UNICODE_OUT.store(false, Ordering::Relaxed),
            'u' => io::UNICODE_OUT.store(true, Ordering::Relaxed),
            'x' => sh.ext = true,
            'y' => sh.ext = false,
            'e' => sh.ext = on,
            'v' => sh.delayed = on,
            'f' => s.ctrl_keys = on,
            't' => s.color = Some(value.to_string()),
            '?' => s.help = true,
            _ => {}
        }
        rest = after;
    }
    s
}

/// What a full-screen program that was killed never took back: the alternate screen, where a terminal turns the
/// wheel into Up and Down and there is nothing to scroll back to, mouse reports and bracketed paste. The cursor
/// is saved first (each screen has its own), so that on the main screen nothing moves.
const LEAVE_FULL_SCREEN: &str = "\x1b7\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l";

fn interactive(sh: &mut Shell, keys: (u16, u16), mut blank: bool, restore: Option<&str>) -> i32 {
    let (hin, hout) = (io::stdin(), io::stdout());
    let console_in = io::is_console(hin);
    let (mut in_mode, mut out_mode) = (0u32, 0u32);
    let have_in = unsafe { GetConsoleMode(hin, &mut in_mode) } != 0;
    let have_out = unsafe { GetConsoleMode(hout, &mut out_mode) } != 0;
    // a program that left the console in raw or VT-input mode must not break the prompt
    in_mode = (in_mode | ENABLE_PROCESSED_INPUT | ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT) & !0x200;
    out_mode |= 0x1 | 0x2 | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
    sh.interactive = true;
    // Commands from a file or pipe: cmd shows each line it reads (unless /Q) so the output reads like a
    // console session, says nothing about syntax errors, and stops when the input ends in mid-command.
    sh.silent_syntax = !console_in;
    let show_lines = !console_in && !sh.quiet;
    let ended = std::cell::Cell::new(false);
    let mut comp = Completer::default();
    // a dressed window reads its keys itself; CMDRS_EDITOR=0 leaves that to the console, as cmd.exe does
    let own_keys = sh.fancy && console_in && io::is_console(hout) && !get_env("CMDRS_EDITOR").is_some_and(|v| v.trim() == "0");
    let mut editor = edit::Editor::default();
    if own_keys {
        edit::load(sh);
        sh.recovery.init();
    }
    if let Some(name) = restore {
        if !own_keys {
            io::errln("session: --restore requires the enhanced interactive editor");
            return 1;
        }
        sh.errorlevel = recovery::command(sh, "session", &format!("restore {name}"));
    }
    let mut ran = false;
    loop {
        unsafe {
            if have_in {
                SetConsoleMode(hin, in_mode);
            }
            if have_out {
                SetConsoleMode(hout, out_mode);
            }
        }
        // (only after a command: a shell opened from a full-screen program leaves that program's screen alone)
        if own_keys && std::mem::take(&mut ran) {
            // (a console hands the mouse modes on to its terminal only while its input is in VT mode)
            unsafe { SetConsoleMode(hin, in_mode | 0x200) };
            io::out(LEAVE_FULL_SCREEN);
            unsafe { SetConsoleMode(hin, in_mode) };
        }
        let mut shown = String::new();
        if sh.echo {
            shown = dress::prompt(sh).unwrap_or_else(|| sh.prompt());
            let mut text = String::with_capacity(shown.len() + 2);
            if blank {
                text.push_str("\r\n");
            }
            text.push_str(&shown);
            io::out(&text);
        }
        let read = if own_keys { editor.read(sh, &mut comp, &shown) } else { complete::read_command(sh, &mut comp, keys) };
        sh.recovery.begin_line("");
        let (line, eol) = match read {
            Input::Line(l, true) => (l, "\r\n"),
            Input::Lf(l) => (l, "\n"),
            Input::Line(_, false) => {
                // the last line has no line ending: cmd waits for the rest, which never comes
                io::out("More? ");
                return 0;
            }
            Input::Interrupted => {
                io::out("\r\n");
                blank = true;
                continue;
            }
            Input::Eof => return 0,
        };
        if show_lines {
            io::out(&format!("{line}{eol}"));
        }
        if line.trim().is_empty() {
            blank = false;
            continue;
        }
        let line = if own_keys {
            // `!!`: shown in full before it is run, as bash shows it
            let line = match edit::recall(sh, &line) {
                Some(full) => {
                    io::out(&format!("{full}\r\n"));
                    full
                }
                None => line,
            };
            edit::remember(sh, &line);
            sh.recovery.begin_line(&line);
            edit::expand_alias(sh, &line)
        } else {
            line
        };
        sh.bridge = sh.bridge_mode >= 1;
        sh.no_newline = false;
        io::use_code_page(shell::console_cp());
        // a Ctrl+C pressed at the prompt was for the prompt, not for this command
        CTRL_C.store(false, Ordering::SeqCst);
        ran = true;
        sh.run_line(&line, &mut || {
            io::out("More? ");
            editor.feed();
            match io::read_line_full() {
                Some((l, true, crlf)) => {
                    if show_lines {
                        io::out(&l);
                        io::out(if crlf { "\r\n" } else { "\n" });
                    }
                    Some(l)
                }
                Some((_, false, _)) => {
                    io::out("More? ");
                    ended.set(true);
                    None
                }
                None => {
                    if console_in {
                        io::out("\r\n"); // Ctrl+C at "More?"
                    }
                    ended.set(!console_in);
                    None
                }
            }
        });
        CTRL_C.store(false, Ordering::SeqCst);
        sh.interrupted = false;
        if let Some(Unwind::Exit(code)) = sh.unwind {
            return code;
        }
        if own_keys {
            recovery::checkpoint(sh, &line);
        }
        if ended.get() {
            return 0;
        }
        blank = !sh.no_newline;
    }
}

fn run() -> i32 {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // Route scanner requests before loading any shell state or processing /C.
    if args.first().is_some_and(|a| a == "--scanner-v1") {
        return unix::largest::scanner(&args[1..]);
    }
    if args.len() == 1 && args[0] == "--cmd-rs-version" {
        println!("cmd-rs {VERSION} {}", std::env::consts::ARCH);
        return 0;
    }
    if args.first().is_some_and(|a| a == "--self-update") {
        return match args.len() {
            1 => unix::maintenance::update_self(false),
            2 if args[1] == "--check" => unix::maintenance::update_self(true),
            _ => {
                io::errln("Usage: cmd-rs.exe --self-update [--check]");
                2
            }
        };
    }
    let restore = if args.first().is_some_and(|s| s == "--restore") {
        match args.get(1).and_then(|s| s.to_str()) {
            None if args.len() == 1 => Some(""),
            Some(name) if args.len() == 2 && recovery::valid_name(name) => Some(name),
            _ => {
                io::errln("Usage: cmd-rs.exe --restore [NAME]");
                return 2;
            }
        }
    } else {
        None
    };
    let mut sh = Shell::new();
    let cmdline = sh.cmdline.clone();
    if cmdline.encode_utf16().count() > 8191 {
        io::errln("The command line is too long.");
        return 1;
    }
    if let Some(v) = setting("EnableExtensions") {
        sh.ext = v != 0;
    }
    if let Some(v) = setting("DelayedExpansion") {
        sh.delayed = v != 0;
    }
    let switches = after_program(&cmdline, &sh.self_exe);
    let start = parse_switches(&mut sh, if restore.is_some() { "" } else { switches });
    if start.help {
        io::outln(USAGE);
        return 0;
    }
    if let Some(mode) = start.session {
        if let Err(error) = session::activate(&sh.self_exe, mode) {
            io::errln(&format!("cmd-rs session: {error}"));
            return 1;
        }
        sh.startup_environment = env_block();
    }
    // A private cmd.exe or an explicitly selected ComSpec should not
    // silently run Unix fallbacks when a Windows command is absent.
    let replacement = sh.self_exe.rsplit('\\').next().is_some_and(|s| s.eq_ignore_ascii_case("cmd.exe"))
        || session::redirect_enabled()
        || (start.command.is_some() && get_env("ComSpec").is_some_and(|s| s.replace('/', "\\").eq_ignore_ascii_case(&sh.self_exe)));
    sh.bridge_mode = match get_env("CMDRS_BRIDGE").as_deref().map(str::trim) {
        Some("0") => 0,
        Some("2") => 2,
        Some("1") => 1,
        _ if replacement => 0,
        _ => 1,
    };
    shell::install_ctrl_handler();
    // what cmd.exe makes sure its children can rely on
    if get_env("PROMPT").is_none() {
        set_env("PROMPT", Some("$P$G"));
    }
    if get_env("PATHEXT").is_none() {
        set_env("PATHEXT", Some(".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC"));
    }
    if get_env("COMSPEC").is_none() {
        let root = get_env("SystemRoot").unwrap_or_else(|| "C:\\Windows".to_string());
        set_env("COMSPEC", Some(&format!("{root}\\system32\\cmd.exe")));
    }
    let mut here = cwd();
    // Native CMD applies its UNC startup check to extended local paths too.
    // Only mirror that directory change when running in compatibility mode.
    if sh.bridge_mode == 0 && here.starts_with("\\\\") && setting("DisableUNCCheck").unwrap_or(0) == 0 {
        io::errln(&format!("'{here}'\r\nCMD.EXE was started with the above path as the current directory.\r\nUNC paths are not supported.  Defaulting to Windows directory."));
        let mut buf = [0u16; 261];
        let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return 1;
        }
        let mut path = String::from_utf16_lossy(&buf[..n]);
        if sh.ext {
            path = expand::true_case(&path);
        }
        if unsafe { SetCurrentDirectoryW(w(&path).as_ptr()) } == 0 {
            io::errln(&error_text(last_error()));
            return 1;
        }
        here = cwd();
    } else if here.as_bytes().get(1) == Some(&b':') {
        // CMD fixes the spelling of the inherited directory before AutoRun,
        // even with /E:OFF. Children inherit the same spelling as CD.
        let actual = expand::true_case(&here);
        if actual != here && unsafe { SetCurrentDirectoryW(w(&actual).as_ptr()) } != 0 {
            here = cwd();
        }
    }
    if here.as_bytes().get(1) == Some(&b':') {
        set_env(&format!("={}", here[..2].to_ascii_uppercase()), Some(&here));
    }
    if let Some(c) = &start.color {
        sh.run_command("color", &format!(" {c}"));
    }
    if !start.no_autorun {
        const KEY: &str = "Software\\Microsoft\\Command Processor";
        for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            if let Some(line) = reg_string(root, KEY, "AutoRun").filter(|l| !l.trim().is_empty()) {
                sh.run_line(&line, &mut || None);
            }
        }
    }
    if let Some(Unwind::Exit(code)) = sh.unwind {
        return code;
    }
    if let Some(command) = &start.command {
        let text = if start.adapter { command.clone() } else { command_text(&sh, command, start.strip) };
        sh.bridge = start.bridge || sh.bridge_mode >= 2;
        // /C exits with what the command returned, which is not always ERRORLEVEL
        let ret = sh.run_line(&text, &mut || None);
        if let Some(Unwind::Exit(code)) = sh.unwind {
            return code;
        }
        if !start.keep {
            return ret;
        }
        CTRL_C.store(false, Ordering::SeqCst);
    }
    // A window that is typed into reads the user's own start-up file, a line at a time, as if typed:
    // the place for aliases that are to outlive the window. /D leaves it out, like AutoRun.
    sh.fancy = start.command.is_none()
        && !start.no_autorun
        && sh.bridge_mode >= 1
        && get_env("CMDRS_PLAIN").is_none()
        && io::is_console(io::stdin())
        && io::is_console(io::stdout());
    if sh.fancy {
        unsafe { SetConsoleTitleW(w("cmd-rs").as_ptr()) };
        io::out(&format!("cmd-rs {VERSION}  |  Windows {}\r\n", windows_version()));
        if dress::greets() {
            io::out(&dress::welcome_text());
        }
    } else if start.command.is_none() {
        io::out(&format!("cmd-rs [Version {VERSION}]\r\nMicrosoft Windows [Version {}]\r\n", windows_version()));
    }
    if start.command.is_none() && !start.no_autorun && sh.bridge_mode >= 1 && io::is_console(io::stdin()) {
        if let Some(text) =
            std::env::var_os("USERPROFILE").and_then(|home| std::fs::read(std::path::Path::new(&home).join(".cmdrsrc")).ok())
        {
            let was = sh.bridge;
            sh.bridge = true;
            for line in String::from_utf8_lossy(&text).lines() {
                let line = line.trim_start_matches('\u{feff}').trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                sh.run_line(line, &mut || None);
                if let Some(Unwind::Exit(code)) = sh.unwind {
                    return code;
                }
            }
            sh.bridge = was;
            sh.errorlevel = 0;
        }
    }
    let tab = |name: &str| match setting(name) {
        Some(v) if (1..32).contains(&v) => v as u16,
        Some(_) => 0,
        None => 9,
    };
    let keys = if start.ctrl_keys { (6, 4) } else { (tab("CompletionChar"), tab("PathCompletionChar")) };
    interactive(&mut sh, keys, !start.keep || start.command.as_deref().is_some_and(|s| !s.trim().is_empty()), restore)
}

fn main() {
    mark_stack();
    io::use_code_page(shell::console_cp());
    let code = run();
    unsafe { ExitProcess(code as u32) }
}
