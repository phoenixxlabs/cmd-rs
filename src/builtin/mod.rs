//! The internal commands. Each receives the raw text after its name, exactly as cmd's do.

pub mod dir;
pub mod files;
mod help;
pub(crate) mod network;
pub(crate) mod question;
pub mod set;
pub mod start;

use crate::expand::{date_with_day, strip_quotes, time_hm, time_string, true_case};
use crate::io::{self, errln, out, outln};
use crate::parse::{is_delim, Node, Parser};
use crate::shell::{Local, Shell, Unwind};
use crate::win::*;

/// How a command's result reaches ERRORLEVEL.
#[derive(PartialEq)]
pub enum El {
    /// set on success and on failure
    Always,
    /// set only when the command fails
    OnFail,
    /// the command manages ERRORLEVEL itself (or, like RD, never touches it)
    Never,
}

pub struct Cmd {
    pub name: &'static str,
    pub run: fn(&mut Shell, &str) -> i32,
    pub el: El,
    /// In a `.cmd` script this command sets ERRORLEVEL even on success.
    pub cmd_always: bool,
    pub help: &'static str,
}

macro_rules! cmd {
    ($name:literal, $run:path, $el:ident, $cmd_always:literal, $help:literal) => {
        Cmd { name: $name, run: $run, el: El::$el, cmd_always: $cmd_always, help: $help }
    };
}

pub static TABLE: &[Cmd] = &[
    cmd!("assoc", start::assoc, OnFail, true, "ASSOC [.ext[=[fileType]]]\r\n\r\nDisplays or modifies file extension associations."),
    cmd!("break", nothing, OnFail, false, "BREAK\r\n\r\nDoes nothing. Kept for compatibility with DOS."),
    cmd!("call", call, Never, false, "CALL [drive:][path]filename [parameters]\r\nCALL :label [arguments]\r\n\r\nCalls one batch program, or a label in this one, and returns."),
    cmd!("cd", cd, Always, false, "CD [/D] [drive:][path]\r\nCD [..]\r\n\r\nDisplays the name of or changes the current directory. /D also changes the current drive."),
    cmd!("chdir", cd, Always, false, "CHDIR [/D] [drive:][path]\r\n\r\nDisplays the name of or changes the current directory."),
    cmd!("cls", cls, OnFail, false, "CLS\r\n\r\nClears the screen."),
    cmd!("color", color, OnFail, false, "COLOR [attr]\r\n\r\nSets the console colours: two hex digits, background then foreground (COLOR 0A)."),
    cmd!("copy", files::copy, Always, false, "COPY [/Y | /-Y] [/A | /B] source [+ source [+ ...]] [destination]\r\n\r\nCopies one or more files to another location."),
    cmd!("date", date, Always, false, "DATE [/T | date]\r\n\r\nDisplays or sets the date."),
    cmd!("del", files::del, Always, false, "DEL [/P] [/F] [/S] [/Q] [/A[[:]attributes]] names\r\n\r\nDeletes one or more files."),
    cmd!("dir", dir::dir, Always, false, "DIR [drive:][path][filename] [/A[[:]attributes]] [/B] [/C] [/D] [/L] [/N] [/O[[:]sortorder]] [/P] [/Q] [/R] [/S] [/T[[:]timefield]] [/W] [/X] [/4]\r\n\r\nDisplays a list of files and subdirectories in a directory."),
    cmd!("dpath", dpath, OnFail, true, "DPATH [[drive:]path[;...]]\r\nDPATH ;\r\n\r\nDisplays or sets the DPATH variable. Kept for compatibility with DOS."),
    cmd!("echo", echo, OnFail, false,"ECHO [ON | OFF]\r\nECHO [message]\r\n\r\nDisplays messages, or turns command echoing on or off."),
    cmd!("endlocal", endlocal, OnFail, false, "ENDLOCAL\r\n\r\nEnds localization of environment changes in a batch file."),
    cmd!("erase", files::del, Always, false, "ERASE [/P] [/F] [/S] [/Q] [/A[[:]attributes]] names\r\n\r\nDeletes one or more files."),
    cmd!("exit", exit, Never, false, "EXIT [/B] [exitCode]\r\n\r\nQuits the shell, or with /B the current batch script."),
    cmd!("ftype", start::ftype, OnFail, true, "FTYPE [fileType[=[openCommandString]]]\r\n\r\nDisplays or modifies file types used in file extension associations."),
    cmd!("goto", goto, Never, false, "GOTO label\r\n\r\nDirects the shell to a labelled line in a batch program. GOTO :EOF ends the script."),
    cmd!("keys", keys, OnFail, false, "KEYS [ON | OFF]\r\n\r\nKept for compatibility with DOS. Command line editing is always on."),
    cmd!("md", files::md, Always, false,"MD [drive:]path\r\n\r\nCreates a directory, with any missing parent directories."),
    cmd!("mkdir", files::md, Always, false, "MKDIR [drive:]path\r\n\r\nCreates a directory, with any missing parent directories."),
    cmd!("mklink", files::mklink, Always, false, "MKLINK [[/D] | [/H] | [/J]] Link Target\r\n\r\nCreates a symbolic link, hard link (/H) or directory junction (/J)."),
    cmd!("move", files::mv, Always, false, "MOVE [/Y | /-Y] source destination\r\n\r\nMoves files and renames files and directories."),
    cmd!("path", path, OnFail, true, "PATH [[drive:]path[;...][;%PATH%]]\r\nPATH ;\r\n\r\nDisplays or sets the search path for executable files."),
    cmd!("pause", pause, OnFail, false, "PAUSE\r\n\r\nSuspends processing and waits for a key."),
    cmd!("popd", popd, OnFail, false, "POPD\r\n\r\nChanges to the directory stored by PUSHD."),
    cmd!("prompt", prompt, OnFail, true, "PROMPT [text]\r\n\r\nChanges the command prompt. $P path, $G >, $T time, $D date, $_ new line..."),
    cmd!("pushd", pushd, Always, false, "PUSHD [path | ..]\r\n\r\nStores the current directory for POPD, then changes to the given one."),
    cmd!("rd", files::rd, Never, false, "RD [/S] [/Q] [drive:]path\r\n\r\nRemoves a directory. /S removes its whole tree, /Q does not ask."),
    cmd!("rem", nothing, OnFail, false, "REM [comment]\r\n\r\nRecords comments in a batch file."),
    cmd!("ren", files::ren, Always, false, "REN [drive:][path]filename1 filename2\r\n\r\nRenames a file or files."),
    cmd!("rename", files::ren, Always, false, "RENAME [drive:][path]filename1 filename2\r\n\r\nRenames a file or files."),
    cmd!("rmdir", files::rd, Never, false, "RMDIR [/S] [/Q] [drive:]path\r\n\r\nRemoves a directory."),
    cmd!("set", set::set, OnFail, true, "SET [variable=[string]]\r\nSET /A expression\r\nSET /P variable=[promptString]\r\n\r\nDisplays, sets, or removes environment variables."),
    cmd!("setlocal", setlocal, Always, false, "SETLOCAL [ENABLEEXTENSIONS | DISABLEEXTENSIONS] [ENABLEDELAYEDEXPANSION | DISABLEDELAYEDEXPANSION]\r\n\r\nBegins localization of environment changes in a batch file."),
    cmd!("shift", shift, OnFail, false, "SHIFT [/n]\r\n\r\nChanges the position of replaceable parameters in a batch file."),
    cmd!("start", start::start, Never, false, "START [\"title\"] [/D path] [/I] [/MIN | /MAX] [/WAIT] [/B]\r\n      [/NODE number] [/AFFINITY hexmask] [/MACHINE x86|amd64|arm|arm64]\r\n      [command/program] [parameters]\r\n\r\nStarts a program or command. /B uses the current console."),
    cmd!("time", time, Always, false, "TIME [/T | time]\r\n\r\nDisplays or sets the system time."),
    cmd!("title", title, OnFail, false, "TITLE [string]\r\n\r\nSets the window title for the console."),
    cmd!("type", files::type_, Always, false, "TYPE [drive:][path]filename\r\n\r\nDisplays the contents of a text file or files."),
    cmd!("ver", ver, Always, false, "VER\r\n\r\nDisplays the Windows version."),
    cmd!("verify", verify, Always, false, "VERIFY [ON | OFF]\r\n\r\nTells the shell whether to verify that files are written correctly."),
    cmd!("vol", vol, Always, false, "VOL [drive:]\r\n\r\nDisplays the disk volume label and serial number."),
];

/// Is this command token an internal command? Returns it with whatever was glued to its name
/// (`cd..`, `dir/w`, `echo.`).
pub fn find(name: &str) -> Option<(&'static Cmd, &str)> {
    let n = name.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    if n == 0 || n > 8 {
        return None;
    }
    let mut lower = [0u8; 8];
    for (i, b) in name.bytes().take(n).enumerate() {
        lower[i] = b.to_ascii_lowercase();
    }
    let cmd = TABLE.iter().find(|c| c.name.as_bytes() == &lower[..n])?;
    if n == name.len() {
        return Some((cmd, ""));
    }
    let next = name.as_bytes()[n];
    if !b".\\/:+[](\"".contains(&next) {
        return None;
    }
    // `echo.` is the file "echo" when one exists: cmd's well-known quirk
    if matches!(next, b'.' | b'\\' | b':') && exists(&strip_quotes(name)) {
        return None;
    }
    Some((cmd, &name[n..]))
}

pub fn wants_help(args: &str) -> bool {
    args.split([' ', '\t']).any(|t| t.starts_with("/?"))
}

pub fn control_help(name: &str, tail: &str, ext: bool, rich: bool) -> bool {
    let keyword = name.strip_suffix("/?").unwrap_or(name);
    if keyword == name && !tail.trim_start_matches(is_delim).starts_with("/?") {
        return false;
    }
    let (key, fallback) = if keyword.eq_ignore_ascii_case("if") {
        ("if", "IF [NOT] condition command [ELSE command]")
    } else if keyword.eq_ignore_ascii_case("for") {
        ("for", "FOR %variable IN (set) DO command")
    } else {
        return false;
    };
    match help::localized(key, ext) {
        Some(text) => crate::terminal::windows_help(key, &text, false, rich),
        None => crate::terminal::windows_help(key, fallback, true, rich),
    }
    true
}

pub fn run(sh: &mut Shell, cmd: &Cmd, args: &str) -> i32 {
    if wants_help(args) {
        let rich = sh.fancy && sh.interactive && sh.batch.is_empty();
        if let Some(text) = help::localized(cmd.name, sh.ext) {
            crate::terminal::windows_help(cmd.name, &text, false, rich);
        } else {
            crate::terminal::windows_help(cmd.name, cmd.help, true, rich);
        }
        // The help dispatch result drives && and || without changing the
        // saved ERRORLEVEL. REM, IF and FOR use the parser's success path.
        return i32::from(cmd.name != "rem");
    }
    let ret = (cmd.run)(sh, args);
    // the script that was started first decides: a .bat called from a .cmd behaves like a .cmd
    let always = cmd.el == El::Always || (cmd.cmd_always && sh.batch.first().is_some_and(|b| b.cmd_ext));
    if cmd.el != El::Never && (always || ret != 0) {
        sh.errorlevel = ret;
    }
    ret
}

/// A command line split the way cmd's file commands see it: blanks, `,` `;` `=` separate; a `/` starts a
/// switch even in the middle of a word; quotes group.
pub struct Args {
    /// lower-case, without the slash: "s", "a:-h", "-y"
    pub switches: Vec<String>,
    /// the same switches as they were typed, for messages that quote them
    pub raw: Vec<String>,
    pub operands: Vec<String>,
}

impl Args {
    pub fn has(&self, s: &str) -> bool {
        self.switches.iter().any(|x| x == s)
    }
}

pub fn parse_args(sh: &Shell, s: &str, valid: &str) -> Args {
    let mut a = Args { switches: Vec::new(), raw: Vec::new(), operands: Vec::new() };
    // words first (quotes respected), so a Linux-style path can be recognised whole
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut inq = false;
    for c in s.chars() {
        if c == '"' {
            inq = !inq;
            cur.push(c);
        } else if !inq && is_delim(c) {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    for word in words {
        if sh.bridge {
            if let Some(p) = crate::bridge::path_word(&word, valid) {
                a.operands.push(p);
                continue;
            }
        }
        // cmd's rule: an unquoted slash ends the word and begins a switch
        let mut piece = String::new();
        let mut is_switch = false;
        let mut inq = false;
        let mut flush = |piece: &mut String, is_switch: bool| {
            if is_switch {
                a.switches.push(piece.to_ascii_lowercase());
                a.raw.push(piece.clone());
            } else if !piece.is_empty() {
                a.operands.push(std::mem::take(piece));
            }
            piece.clear();
        };
        for c in word.chars() {
            if c == '"' {
                inq = !inq;
            } else if c == '/' && !inq {
                flush(&mut piece, is_switch);
                is_switch = true;
            } else {
                piece.push(c);
            }
        }
        flush(&mut piece, is_switch);
    }
    a
}

/// "Invalid switch" for anything not in `valid`; returns true when all are fine.
pub fn check_switches(a: &Args, valid: &str) -> bool {
    for s in &a.switches {
        let first = s.chars().next().unwrap_or(' ');
        if !valid.contains(first) {
            errln(&format!("Invalid switch - \"{s}\"."));
            return false;
        }
    }
    true
}

fn nothing(_: &mut Shell, _: &str) -> i32 {
    0
}

// ECHO and VER report a closed pipe without changing the command status.
fn print_line(sh: &Shell, text: &str) {
    if !io::write(io::stdout(), &format!("{text}\r\n"))
        && sh.pipe_to_rem
        && matches!(last_error(), ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
    {
        errln("The process tried to write to a nonexistent pipe.");
    }
}

fn echo(sh: &mut Shell, args: &str) -> i32 {
    // only blanks count as "nothing": `echo;` and `echo.` print an empty line
    let t = args.trim_matches([' ', '\t']);
    if t.is_empty() {
        print_line(sh, if sh.echo { "ECHO is on." } else { "ECHO is off." });
    } else if t.eq_ignore_ascii_case("on") {
        sh.echo = true;
    } else if t.eq_ignore_ascii_case("off") {
        sh.echo = false;
    } else {
        // the first character is the separator; everything after it is printed as it stands
        let first = args.chars().next().map_or(0, char::len_utf8);
        let text = &args[first..];
        // ECHO's output buffer includes the CRLF in its 8191 UTF-16 units.
        if text.len() > 8189 {
            let units: Vec<u16> = text.encode_utf16().chain([13, 10]).take(8191).collect();
            out(&String::from_utf16_lossy(&units));
        } else {
            print_line(sh, text);
        }
    }
    0
}

fn drive_of(p: &str) -> &str {
    if p.len() >= 2 && p.as_bytes()[1] == b':' {
        &p[..2]
    } else {
        ""
    }
}

/// Is the path on a drive letter that nothing is behind?
pub fn no_such_drive(path: &str) -> bool {
    path.as_bytes().get(1) == Some(&b':') && unsafe { GetDriveTypeW(w(&format!("{}\\", drive_of(path))).as_ptr()) } == 1
}

fn path_error() -> i32 {
    let code = last_error();
    errln(&error_text(match code {
        ERROR_INVALID_DRIVE | ERROR_NOT_READY | ERROR_ACCESS_DENIED | ERROR_DIRECTORY => code,
        _ => ERROR_PATH_NOT_FOUND,
    }));
    1
}

/// Change directory. Without `change_drive`, a path on another drive only sets that drive's remembered
/// directory, as cmd does.
pub fn do_cd(sh: &mut Shell, path: &str, change_drive: bool) -> i32 {
    let mut full = full_path(path);
    if full.starts_with("\\\\") {
        errln(&format!("'{full}'\r\nCMD does not support UNC paths as current directories."));
        return 1;
    }
    if !path.is_empty() && no_such_drive(&full) {
        errln(&error_text(ERROR_INVALID_DRIVE));
        return 1;
    }
    // `cd su*` goes to the first thing that matches, if that is a folder
    if files::has_wild(&full) {
        let mut found = String::new();
        for (i, part) in full.split('\\').enumerate() {
            if i > 0 {
                found.push('\\');
            }
            if !files::has_wild(part) {
                found.push_str(part);
                continue;
            }
            match Find::new(&format!("{found}{part}")).and_then(|mut matches| matches.next().ok_or(ERROR_FILE_NOT_FOUND)) {
                Ok(first) => found.push_str(&first.name),
                Err(code) => {
                    let code = if code == ERROR_FILE_NOT_FOUND { ERROR_INVALID_NAME } else { ERROR_PATH_NOT_FOUND };
                    errln(&error_text(code));
                    return 1;
                }
            }
        }
        full = full_path(&found);
    }
    match attrs(&full) {
        Some(a) if a & FILE_ATTRIBUTE_DIRECTORY != 0 => {}
        Some(_) => {
            errln(&error_text(ERROR_DIRECTORY));
            return 1;
        }
        None => return path_error(),
    }
    let full = true_case(&full);
    let cur = cwd();
    let drive = drive_of(&full).to_string();
    if drive.eq_ignore_ascii_case(drive_of(&cur)) || change_drive {
        if unsafe { SetCurrentDirectoryW(w(&full).as_ptr()) } == 0 {
            return path_error();
        }
        if !cur.eq_ignore_ascii_case(&full) {
            sh.prev_dir = Some(cur);
        }
    }
    if !drive.is_empty() {
        set_env(&format!("={}", drive.to_ascii_uppercase()), Some(&full));
    }
    0
}

fn cd(sh: &mut Shell, args: &str) -> i32 {
    let mut a = args.trim_start_matches(is_delim);
    let mut change_drive = false;
    if !sh.ext {
        // without command extensions there is no /D, and a name ends at its first blank
        if a.starts_with('/') {
            errln("The filename, directory name, or volume label syntax is incorrect.");
            return 1;
        }
        if !a.starts_with('"') {
            a = a.split([' ', '\t']).next().unwrap_or("");
        }
    }
    if a.as_bytes().get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"/d")) && a[2..].chars().next().is_none_or(|c| c == ' ' || c == '\t') {
        change_drive = true;
        a = a[2..].trim_start();
    }
    let mut path = strip_quotes(a).trim_end().to_string();
    if path.is_empty() {
        if change_drive {
            errln(&error_text(ERROR_INVALID_NAME));
            return 1;
        }
        outln(&cwd());
        return 0;
    }
    if sh.bridge {
        if path == "-" {
            match sh.prev_dir.clone() {
                Some(p) => {
                    outln(&p);
                    return do_cd(sh, &p, true);
                }
                None => {
                    errln("There is no previous directory yet.");
                    return 1;
                }
            }
        }
        path = crate::bridge::to_windows(&path);
        change_drive = true;
    }
    // "D:" alone shows that drive's current directory
    if path.len() == 2 && path.ends_with(':') {
        if no_such_drive(&path) {
            errln(&error_text(ERROR_INVALID_DRIVE));
            return 1;
        }
        outln(&full_path(&path));
        return 0;
    }
    do_cd(sh, &path, change_drive)
}

pub fn change_drive(sh: &mut Shell, letter: char) -> i32 {
    let up = letter.to_ascii_uppercase();
    let cur = cwd();
    let remembered = get_env(&format!("={up}:"));
    let root = format!("{up}:\\");
    let ok = remembered.as_deref().is_some_and(|d| unsafe { SetCurrentDirectoryW(w(d).as_ptr()) } != 0)
        || unsafe { SetCurrentDirectoryW(w(&root).as_ptr()) } != 0;
    if !ok {
        let code = last_error();
        errln(&error_text(if code == ERROR_NOT_READY { code } else { ERROR_INVALID_DRIVE }));
        if sh.calling {
            sh.errorlevel = 1;
        }
        return 1;
    }
    sh.prev_dir = Some(cur);
    0
}

fn pushd(sh: &mut Shell, args: &str) -> i32 {
    let args = args.trim();
    let mut quoted = false;
    let mut end = args.len();
    for (i, c) in args.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '/' if !quoted && !sh.bridge => {
                errln(files::SYNTAX);
                return 1;
            }
            ' ' | '\t' if !quoted && !sh.ext && end == args.len() => end = i,
            _ => {}
        }
    }
    let mut path = strip_quotes(&args[..end]);
    if path.is_empty() {
        for (d, _) in sh.dir_stack.iter().rev() {
            outln(d);
        }
        return 0;
    }
    if sh.bridge {
        path = crate::bridge::to_windows(&path);
    }
    let here = cwd();
    let mapping = if path.starts_with(r"\\") {
        if !sh.ext {
            errln("' '\r\nCMD does not support UNC paths as current directories.");
            return 1;
        }
        match network::Drive::connect(&path) {
            Ok((drive, mapped)) => {
                path = mapped;
                Some(drive)
            }
            Err(code) => {
                errln(&error_text(code));
                return 1;
            }
        }
    } else {
        None
    };
    let r = do_cd(sh, &path, true);
    if r == 0 {
        sh.dir_stack.push((here, mapping));
    }
    r
}

fn popd(sh: &mut Shell, args: &str) -> i32 {
    if args.contains('/') {
        errln(files::SYNTAX);
        return 1;
    }
    match sh.dir_stack.pop() {
        Some((d, _mapping)) => do_cd(sh, &d, true),
        None => 0,
    }
}

fn cls(sh: &mut Shell, _: &str) -> i32 {
    let h = io::stdout();
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(h, &mut info) } == 0 {
        out("\x0C");
        return 0;
    }
    let cells = info.dwSize.x as u32 * info.dwSize.y as u32;
    let home = COORD { x: 0, y: 0 };
    let mut n = 0u32;
    unsafe {
        FillConsoleOutputCharacterW(h, b' ' as u16, cells, home, &mut n);
        FillConsoleOutputAttribute(h, info.wAttributes, cells, home, &mut n);
        SetConsoleCursorPosition(h, home);
    }
    sh.no_newline = true;
    0
}

fn color(sh: &mut Shell, args: &str) -> i32 {
    let t = args.trim();
    let attr = if t.is_empty() {
        sh.default_attr
    } else {
        match u16::from_str_radix(t, 16) {
            Ok(v) if t.len() <= 2 => v,
            _ => {
                // not a colour: cmd shows the help and reports no error
                outln(TABLE.iter().find(|c| c.name == "color").map_or("", |c| c.help));
                return 0;
            }
        }
    };
    if !t.is_empty() && (attr & 0xF) == (attr >> 4) {
        return 1; // same foreground and background
    }
    let h = io::stdout();
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(h, &mut info) } == 0 {
        return 1;
    }
    let mut n = 0u32;
    unsafe {
        SetConsoleTextAttribute(h, attr);
        FillConsoleOutputAttribute(h, attr, info.dwSize.x as u32 * info.dwSize.y as u32, COORD { x: 0, y: 0 }, &mut n);
    }
    0
}

fn title(_: &mut Shell, args: &str) -> i32 {
    let t = args.strip_prefix([' ', '\t']).unwrap_or(args);
    unsafe { SetConsoleTitleW(w(t).as_ptr()) };
    0
}

fn ver(sh: &mut Shell, _: &str) -> i32 {
    print_line(sh, "");
    print_line(sh, &format!("Microsoft Windows [Version {}]", windows_version()));
    0
}

/// " Volume in drive C is Label" and the serial number line. False if the drive cannot be read.
pub fn volume_lines(root: &str) -> Option<String> {
    let mut name = [0u16; 261];
    let mut serial = 0u32;
    let ok = unsafe {
        GetVolumeInformationW(
            w(root).as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let letter = root.chars().next().unwrap_or('C').to_ascii_uppercase();
    let label = from_w(&name);
    let first =
        if label.is_empty() { format!(" Volume in drive {letter} has no label.") } else { format!(" Volume in drive {letter} is {label}") };
    Some(format!("{first}\r\n Volume Serial Number is {:04X}-{:04X}\r\n", serial >> 16, serial & 0xFFFF))
}

fn vol(_: &mut Shell, args: &str) -> i32 {
    let words: Vec<&str> = args.split(is_delim).filter(|w| !w.is_empty()).collect();
    if words.iter().any(|w| w.starts_with('/')) {
        errln(files::SYNTAX);
        return 1;
    }
    let here = drive_of(&cwd()).to_string();
    let drives: Vec<String> = if words.is_empty() { vec![here] } else { words.iter().map(|w| strip_quotes(w)).collect() };
    let mut ret = 0;
    for d in &drives {
        // only `X:` names a drive; anything longer is refused before the disk is asked
        let b = d.as_bytes();
        let lines = if b.len() == 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
            volume_lines(&format!("{d}\\")).ok_or_else(last_error)
        } else {
            Err(ERROR_INVALID_DRIVE)
        };
        match lines {
            Ok(s) => out(&s),
            Err(code) => {
                out("\r\n");
                // cmd asks whether its output is a console before it writes that line; when the output is
                // a device that is not one (NUL), the failed question replaces the error it meant to report
                let h = io::stdout();
                let code = if unsafe { GetFileType(h) } == FILE_TYPE_CHAR && !io::is_console(h) { 6 } else { code };
                errln(&error_text(code));
                if drives.len() > 1 {
                    errln(&format!("Error occurred while processing: {d}."));
                }
                ret = 1;
            }
        }
    }
    ret
}

static KEYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// KEYS does nothing but remember what it was told. It never touches ERRORLEVEL.
fn keys(_: &mut Shell, args: &str) -> i32 {
    use std::sync::atomic::Ordering::Relaxed;
    let mut words = args.split(is_delim).filter(|w| !w.is_empty());
    match (words.next(), words.next()) {
        (None, _) => outln(if KEYS.load(Relaxed) { "KEYS is on." } else { "KEYS is off." }),
        (Some(w), None) if w.eq_ignore_ascii_case("on") => KEYS.store(true, Relaxed),
        (Some(w), None) if w.eq_ignore_ascii_case("off") => KEYS.store(false, Relaxed),
        (Some(w), None) if !w.starts_with('/') => errln("An incorrect parameter was\r\nentered for the command."),
        _ => errln(files::SYNTAX),
    }
    0
}

fn verify(sh: &mut Shell, args: &str) -> i32 {
    let t = args.trim();
    let mut words = t.split_whitespace();
    if t.is_empty() {
        outln(if sh.verify { "VERIFY is on." } else { "VERIFY is off." });
    } else if t.eq_ignore_ascii_case("on") {
        sh.verify = true;
    } else if t.eq_ignore_ascii_case("off") {
        sh.verify = false;
    } else if t.contains('/') {
        errln(files::SYNTAX);
        return 1;
    } else if !words.next().is_some_and(|word| word.eq_ignore_ascii_case("on") || word.eq_ignore_ascii_case("off")) {
        // (with more words after it ON or OFF does nothing at all)
        errln("An incorrect parameter was\r\nentered for the command.");
        return 1;
    }
    0
}

fn pause(_: &mut Shell, _: &str) -> i32 {
    out("Press any key to continue . . . ");
    io::read_key();
    out("\r\n");
    0
}

fn path(_: &mut Shell, args: &str) -> i32 {
    path_variable("PATH", args)
}

fn dpath(_: &mut Shell, args: &str) -> i32 {
    path_variable("DPATH", args)
}

fn path_variable(name: &str, args: &str) -> i32 {
    let t = args.trim_start_matches(is_delim).trim_end();
    if t.is_empty() && !args.contains(';') {
        match get_env(name) {
            Some(p) => outln(&format!("{name}={p}")),
            None => outln(&format!("{name}=(null)")),
        }
        return 0;
    }
    set_env(name, if t.is_empty() { None } else { Some(t) });
    0
}

fn prompt(_: &mut Shell, args: &str) -> i32 {
    let t = args.strip_prefix(is_delim).unwrap_or(args);
    set_env("PROMPT", if t.trim().is_empty() { None } else { Some(t) });
    0
}

fn exit(sh: &mut Shell, args: &str) -> i32 {
    let mut t = args.trim();
    let mut batch_only = false;
    if t.as_bytes().get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"/b")) {
        batch_only = true;
        t = t[2..].trim();
        if !sh.ext && sh.in_batch() {
            // EXIT /B is GOTO :EOF, and without command extensions there is no such label
            errln("The system cannot find the batch label specified - EOF");
        }
    }
    // EXIT consumes a signed decimal prefix. SET /A's hex and octal rules
    // do not apply. An omitted value differs from an explicit zero.
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    let code = if !digits.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        None
    } else {
        let mut value = 0i32;
        for c in digits.bytes().take_while(u8::is_ascii_digit) {
            value = value.wrapping_mul(10).wrapping_add((c - b'0') as i32);
        }
        Some(if t.starts_with('-') { value.wrapping_neg() } else { value })
    };
    if batch_only {
        if let Some(c) = code {
            sh.errorlevel = c;
        }
        if sh.in_batch() {
            sh.unwind = Some(Unwind::EndBatch);
            // without a code ERRORLEVEL is kept, but the command itself reports success
            return code.unwrap_or(0);
        }
        // outside a batch file EXIT /B is EXIT
    }
    let code = code.unwrap_or(sh.errorlevel);
    sh.unwind = Some(Unwind::Exit(code));
    code
}

fn goto(sh: &mut Shell, args: &str) -> i32 {
    if sh.batch.last().is_some_and(|b| b.jump_failed) {
        return 1;
    }
    if !sh.in_batch() {
        return 1; // nowhere to go, and nothing is said about it
    }
    let label = args.trim_start_matches(is_delim).split(is_delim).next().unwrap_or("");
    if label.is_empty() {
        errln("No batch label specified to GOTO command.");
        sh.errorlevel = 1;
        sh.unwind = Some(Unwind::EndBatch);
        return 1;
    }
    if sh.ext && label.eq_ignore_ascii_case(":eof") {
        sh.unwind = Some(Unwind::EndBatch);
    } else if sh.goto(label) {
        sh.unwind = Some(Unwind::Goto);
    } else {
        // A failed jump exhausts the file but leaves the current compound
        // command running. Emit the error while GOTO's redirects still apply.
        errln(&format!("The system cannot find the batch label specified - {}", label.trim_start_matches(':')));
        if let Some(batch) = sh.batch.last_mut() {
            batch.jump_failed = true;
            if let Some(first) = std::mem::take(&mut batch.locals).into_iter().next() {
                sh.restore_local(first);
            }
        }
        sh.errorlevel = 1;
        return 1;
    }
    0
}

fn call(sh: &mut Shell, args: &str) -> i32 {
    if args.is_empty() {
        // `(call)`: the idiom for "set ERRORLEVEL to 1"
        sh.errorlevel = 1;
        return 1;
    }
    // CALL reads its command a second time. Every caret is doubled first, then the variables are expanded
    // again and the text is parsed again, which halves the carets that stand outside quotes.
    let doubled;
    let src = if args.contains('^') {
        doubled = args.replace('^', "^^");
        doubled.as_str()
    } else {
        args
    };
    let text = match sh.expand_line(src) {
        Ok(text) => text,
        Err(rest) => {
            errln(&crate::shell::bad_operator(&rest.replace("^^", "^")));
            sh.errorlevel = 1;
            return 1;
        }
    };
    let t = text.trim_start_matches(is_delim);
    if t.is_empty() {
        // `(call )`: the idiom for "set ERRORLEVEL to 0"
        sh.errorlevel = 0;
        return 0;
    }
    // A label keeps its spelling; what follows it is read like the arguments of any command.
    let label = if sh.ext && t.starts_with(':') { Some(&t[..t.find(|c| is_delim(c) || c == '(').unwrap_or(t.len())]) } else { None };
    let line;
    let to_parse = match label {
        Some(l) => {
            // Keep an adjacent opening parenthesis in the argument tail.
            line = format!("x {}", &t[l.len()..]);
            line.as_str()
        }
        None => t,
    };
    let mut none = || None;
    match Parser::new(to_parse, &mut none).for_call().extensions(sh.ext).parse() {
        Ok(Some(p)) if !p.quiet => {
            if let Node::Simple(mut s) = p.node {
                s.redirs.clear(); // a redirection found in the second reading is dropped, not carried out
                if let Some(l) = label {
                    return sh.call_label(l, &s.tail);
                }
                // what an internal command returns becomes ERRORLEVEL here, even for ECHO and REM
                let internal = find(&s.name).is_some_and(|(c, _)| !matches!(c.el, El::Never));
                sh.calling = true;
                let r = sh.exec(&Node::Simple(s));
                sh.calling = false;
                if internal {
                    sh.errorlevel = r;
                }
                return r;
            }
        }
        _ => {}
    }
    // operators, blocks and `@` do not work through CALL: nothing runs, and that counts as success
    sh.errorlevel = 0;
    0
}

fn shift(sh: &mut Shell, args: &str) -> i32 {
    // SHIFT reads only the first digit after '/' and ignores any suffix.
    let t = if sh.ext { args.trim_start_matches(is_delim) } else { "" };
    let from = match t.as_bytes() {
        [] => 0,
        [b'/', digit @ b'0'..=b'8', ..] => (digit - b'0') as usize,
        _ => {
            errln("Invalid parameter to SHIFT command");
            return 1;
        }
    };
    if let Some(b) = sh.batch.last_mut() {
        if from < b.args.len() {
            b.shifted_zero |= from == 0;
            b.args.remove(from);
        }
    }
    0
}

fn setlocal(sh: &mut Shell, args: &str) -> i32 {
    let (ext, delayed) = (sh.ext, sh.delayed);
    let Some(b) = sh.batch.last_mut() else { return 0 };
    if b.locals.len() >= 32 {
        errln("Maximum setlocal recursion level reached.");
        return 1;
    }
    b.locals.push(Local { env: env_block(), cwd: cwd(), ext, delayed });
    for word in args.split(is_delim).filter(|s| !s.is_empty()) {
        match word.to_ascii_lowercase().as_str() {
            "enableextensions" => sh.ext = true,
            "disableextensions" => sh.ext = false,
            "enabledelayedexpansion" => sh.delayed = true,
            "disabledelayedexpansion" => sh.delayed = false,
            _ => {
                errln("Invalid parameter to SETLOCAL command");
                return 1;
            }
        }
    }
    0
}

fn endlocal(sh: &mut Shell, _: &str) -> i32 {
    if let Some(l) = sh.batch.last_mut().and_then(|b| b.locals.pop()) {
        sh.restore_local(l);
    }
    0
}

fn set_clock(st: &SYSTEMTIME) -> i32 {
    if unsafe { SetLocalTime(st) } == 0 {
        errln(&error_text(last_error()));
        return 1;
    }
    0
}

/// Day, month and year of a date typed in the order the region uses (0 = month first, 1 = day, 2 = year),
/// if there is such a day. What follows the year is ignored.
fn parse_date(text: &str, order: u8) -> Option<(u16, u16, u16)> {
    let mut nums = text.split(['/', '-', '.']).map(|p| p.trim().parse::<u16>().ok());
    let (a, b, c) = (nums.next()??, nums.next()??, nums.next()??);
    let (d, m, y) = match order {
        0 => (b, a, c),
        2 => (c, b, a),
        _ => (a, b, c),
    };
    let y = match y {
        0..=79 => y + 2000,
        80..=99 => y + 1900,
        1980.. => y,
        _ => return None,
    };
    let days = match m {
        2 => 28 + u16::from(y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    (1..=days).contains(&d).then_some((d, m, y))
}

fn date(sh: &mut Shell, args: &str) -> i32 {
    let t = args.trim();
    if sh.ext && t.split(is_delim).next().is_some_and(|word| word.eq_ignore_ascii_case("/t")) {
        outln(&format!("{} ", date_with_day(&now())));
        return 0;
    }
    let order = locale_str(LOCALE_IDATE).trim().parse::<u8>().unwrap_or(1);
    let mut input = t.to_string();
    if input.is_empty() {
        outln(&format!("The current date is: {} ", date_with_day(&now())));
        out(&format!("Enter the new date: ({}) ", ["mm-dd-yy", "dd-mm-yy", "yy-mm-dd"][order.min(2) as usize]));
        let Some(answer) = io::read_reply() else {
            return io::is_console(io::stdin()) as i32; // Ctrl+C at the question
        };
        input = answer.trim().to_string();
        if input.is_empty() {
            return 0;
        }
    }
    // a date that cannot be one is asked for again, until there is one or nothing more to read
    let (d, m, y) = loop {
        if let Some(date) = parse_date(&input, order) {
            break date;
        }
        outln("The system cannot accept the date entered.");
        out(&format!("Enter the new date: ({}) ", ["mm-dd-yy", "dd-mm-yy", "yy-mm-dd"][order.min(2) as usize]));
        match io::read_reply().map(|a| a.trim().to_string()) {
            Some(answer) if !answer.is_empty() => input = answer,
            _ => return 1,
        }
    };
    let mut st = now();
    st.wDay = d;
    st.wMonth = m;
    st.wYear = y;
    set_clock(&st)
}

fn time(sh: &mut Shell, args: &str) -> i32 {
    let t = args.trim();
    if sh.ext && t.split(is_delim).next().is_some_and(|word| word.eq_ignore_ascii_case("/t")) {
        outln(&time_hm(&now()));
        return 0;
    }
    let mut input = t.to_string();
    if input.is_empty() {
        outln(&format!("The current time is: {}", time_string(&now())));
        out("Enter the new time: ");
        let Some(answer) = io::read_reply() else {
            return io::is_console(io::stdin()) as i32;
        };
        input = answer.trim().to_string();
        if input.is_empty() {
            return 0;
        }
    }
    let nums = loop {
        let nums: Vec<u16> = input.split([':', '.', ',']).filter_map(|p| p.trim().parse().ok()).collect();
        if !nums.is_empty() && nums[0] <= 23 {
            break nums;
        }
        outln("The system cannot accept the time entered.");
        out("Enter the new time: ");
        match io::read_reply().map(|a| a.trim().to_string()) {
            Some(answer) if !answer.is_empty() => input = answer,
            _ => return 1,
        }
    };
    let mut st = now();
    st.wHour = nums[0];
    st.wMinute = nums.get(1).copied().unwrap_or(0);
    st.wSecond = nums.get(2).copied().unwrap_or(0);
    st.wMilliseconds = nums.get(3).copied().unwrap_or(0) * 10;
    set_clock(&st)
}

/// The directory part of a path, and its last component (which may hold wildcards).
pub fn split_dir(p: &str) -> (String, String) {
    match p.rfind(['\\', '/', ':']) {
        Some(i) => (p[..=i].to_string(), p[i + 1..].to_string()),
        None => (String::new(), p.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_checked_before_the_clock_is_set() {
        assert_eq!(parse_date("17/12/2026", 1), Some((17, 12, 2026)));
        assert_eq!(parse_date("12-17-26", 0), Some((17, 12, 2026)));
        assert_eq!(parse_date("2026.12.17", 2), Some((17, 12, 2026)));
        assert_eq!(parse_date("1/1/85", 1), Some((1, 1, 1985)));
        assert_eq!(parse_date("29/2/2028", 1), Some((29, 2, 2028)));
        for wrong in ["", "1", "1/2", "99/99/99", "0/1/24", "1/0/24", "31/4/24", "29/2/2027", "29/2/2100", "1/1/1979", "a/b/c"] {
            assert_eq!(parse_date(wrong, 1), None, "{wrong}");
        }
    }
}
