//! START, ASSOC, FTYPE.

use crate::expand::strip_quotes;
use crate::io::{errln, outln};
use crate::shell::Shell;
use crate::win::*;
use std::ptr::{null, null_mut};

/// The next blank-separated token (quotes group and are kept) and what follows it.
fn next_token(s: &str) -> (&str, &str) {
    let s = s.trim_start_matches([' ', '\t']);
    let mut inq = false;
    for (i, c) in s.char_indices() {
        if c == '"' {
            inq = !inq;
        } else if !inq && (c == ' ' || c == '\t') {
            return (&s[..i], &s[i..]);
        }
    }
    (s, "")
}

fn shell_execute(file: &str, params: &str, dir: Option<&str>, show: u16) -> Result<HANDLE, u32> {
    type ShellExecuteExW = unsafe extern "system" fn(*mut SHELLEXECUTEINFOW) -> BOOL;
    let f = lazy_fn("shell32.dll", b"ShellExecuteExW\0");
    if f.is_null() {
        return Err(ERROR_FILE_NOT_FOUND);
    }
    let f: ShellExecuteExW = unsafe { std::mem::transmute(f) };
    let (wfile, wparams, wdir) = (w(file), w(params), dir.map(w));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = 0x40 | 0x400 | 0x100; // keep the process handle, no error dialogs, wait for DDE
    info.lpFile = wfile.as_ptr();
    info.lpParameters = wparams.as_ptr();
    info.lpDirectory = wdir.as_ref().map_or(null(), |d| d.as_ptr());
    info.nShow = show as i32;
    if unsafe { f(&mut info) } == 0 {
        return Err(match last_error() {
            0 => ERROR_FILE_NOT_FOUND,
            code => code,
        });
    }
    Ok(info.hProcess)
}

fn placement_arg(p: &mut Placement, flag: &str, arg: &str, node: &mut GROUP_AFFINITY, mask: &mut Option<usize>) -> Option<()> {
    match flag {
        "machine" => {
            p.machine = Some(match arg.to_ascii_lowercase().as_str() {
                "x86" => 0x014c,
                "amd64" => 0x8664,
                "arm" => 0x01c4,
                "arm64" => 0xaa64,
                _ => return None,
            })
        }
        "node" => {
            let id = u16::try_from(arg.parse::<i32>().ok()?).ok()?;
            if unsafe { GetNumaNodeProcessorMaskEx(id, node) } == 0 || node.mask == 0 {
                return None;
            }
            p.node = Some(id);
        }
        "affinity" => {
            let digits = arg.strip_prefix("0x").or_else(|| arg.strip_prefix("0X")).unwrap_or(arg);
            let bits = usize::from_str_radix(digits, 16).ok()?;
            if bits == 0 || digits.len() > 16 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            *mask = Some(bits);
        }
        _ => return None,
    }
    Some(())
}

pub fn start(sh: &mut Shell, args: &str) -> i32 {
    let mut rest = args.trim_start_matches([' ', '\t']);
    let mut title: Option<String> = None;
    let mut dir: Option<String> = None;
    let (mut wait, mut background) = (false, false);
    let mut show: Option<u16> = None;
    let mut priority = 0u32;
    let mut original = false;
    let mut placement = Placement::default();
    let mut node = GROUP_AFFINITY::default();
    let mut mask = None;
    loop {
        if title.is_none() && rest.starts_with('"') {
            let (t, after) = next_token(rest);
            title = Some(strip_quotes(t));
            rest = after.trim_start_matches([' ', '\t']);
            continue;
        }
        if !rest.starts_with('/') {
            break;
        }
        let (tok, after) = next_token(rest);
        let sw = tok[1..].to_ascii_lowercase();
        let mut after = after;
        match sw.as_str() {
            "wait" | "w" => wait = true,
            "b" => background = true,
            "min" => show = Some(7),
            "max" => show = Some(3),
            "i" => original = true,
            "separate" | "shared" => {}
            "low" => priority = 0x40,
            "normal" => priority = 0x20,
            "high" => priority = 0x80,
            "realtime" => priority = 0x100,
            "abovenormal" => priority = 0x8000,
            "belownormal" => priority = 0x4000,
            "node" | "affinity" | "machine" => {
                let (arg, tail) = next_token(after);
                if placement_arg(&mut placement, &sw, arg, &mut node, &mut mask).is_none() {
                    errln(&format!("The system cannot accept the START command parameter {arg}."));
                    sh.errorlevel = 1;
                    return 1;
                }
                after = tail;
            }
            "d" => {
                let (d, a) = next_token(after);
                dir = Some(strip_quotes(d));
                after = a;
            }
            s if s.starts_with('d') && s.len() > 1 => dir = Some(strip_quotes(&tok[2..])),
            _ => {
                // a Linux-style path, not a switch
                if sh.bridge && exists(&crate::bridge::to_windows(&strip_quotes(tok))) {
                    break;
                }
                errln(&format!("Invalid switch - \"{tok}\"."));
                sh.errorlevel = 1;
                return 1;
            }
        }
        rest = after.trim_start_matches([' ', '\t']);
    }
    if sh.bridge {
        dir = dir.map(|d| crate::bridge::to_windows(&d));
    }
    // an empty folder is not "here": Windows is asked for none, and turns the program down
    if dir.as_deref().is_some_and(|d| d.trim().is_empty()) {
        errln("The system cannot execute the specified program.");
        sh.errorlevel = 9020;
        return 1;
    }
    if dir.as_deref().is_some_and(|d| !is_dir(d)) {
        errln("The current directory is invalid.");
        sh.errorlevel = 9084;
        return 1;
    }
    if let Some(bits) = mask {
        if placement.node.is_none() {
            let mut process_mask = 0;
            if unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process_mask, &mut node.mask) } == 0 {
                errln(&error_text(last_error()));
                sh.errorlevel = 1;
                return 1;
            }
        }
        // With /NODE the mask starts at that node's first logical processor.
        let selected = bits.checked_shl(node.mask.trailing_zeros()).unwrap_or(0) & node.mask;
        if selected != 0 || placement.node.is_some() {
            if selected != 0 {
                node.mask = selected;
            }
            placement.affinity = Some(node);
        }
    }
    let exe = sh.self_exe.clone();
    let new_window = |sh: &mut Shell, app: &str, cmdline: &str, wait: bool| -> i32 {
        let flags = if background { CREATE_NEW_PROCESS_GROUP } else { CREATE_NEW_CONSOLE } | priority;
        match sh.spawn_with_env(Some(app), cmdline, flags, dir.as_deref(), title.as_deref(), show, original, &placement) {
            Ok(pi) => {
                if wait {
                    // The child's exit status sets ERRORLEVEL, but START
                    // itself succeeded. This distinction matters for &&.
                    sh.wait(pi);
                    0
                } else {
                    unsafe {
                        CloseHandle(pi.hThread);
                        CloseHandle(pi.hProcess);
                    }
                    0
                }
            }
            Err(code) => {
                errln(&error_text(code).replace("%1", app));
                sh.errorlevel = 1;
                1
            }
        }
    };
    if rest.is_empty() {
        return new_window(sh, &exe, &format!("\"{exe}\""), wait);
    }
    let (tok, params) = next_token(rest);
    let mut name = strip_quotes(tok);
    if sh.bridge && (name.starts_with('~') || name.contains('/')) && !name.contains("://") {
        name = crate::bridge::to_windows(&name);
    }
    // Never pass an empty verb target to ShellExecute. It can open
    // Explorer on the working directory after the caller has exited.
    if name.trim().is_empty() {
        errln(super::files::SYNTAX);
        sh.errorlevel = 1;
        return 1;
    }
    let found = sh.find_program(&name);
    if sh.ember() {
        use crate::ember::{alias, document, settings_uri, App};
        let plain = params.trim().is_empty();
        if plain && settings_uri(&name) {
            if let Some(path) = App::Settings.path() {
                return new_window(sh, &path, &format!("\"{path}\" --page {name}"), wait);
            }
        }
        // find_program knows when a companion answers to the name
        if let Some(path) = alias(&name).and_then(App::path).filter(|p| found.as_ref() == Some(p)) {
            return new_window(sh, &path, &format!("\"{path}\"{params}"), wait);
        }
        // a program comes before a folder of the same name, as it does without the suite
        if plain && (found.is_none() || !is_dir(&name)) {
            if let Some((path, argument)) = document(&name, dir.as_deref()).and_then(|(app, a)| Some((app.path()?, a))) {
                return new_window(sh, &path, &format!("\"{path}\" {argument}"), wait);
            }
        }
    }
    let lower = found.as_deref().unwrap_or("").to_ascii_lowercase();
    let is_batch = lower.ends_with(".bat") || lower.ends_with(".cmd");
    if (super::find(&name).is_some() && !is_dir(&name)) || is_batch {
        // internal commands and batch files need a shell around them
        return new_window(sh, &exe, &format!("\"{exe}\" /K {rest}"), wait);
    }
    if let Some(path) = found.filter(|_| lower.ends_with(".exe") || lower.ends_with(".com")) {
        return new_window(sh, &path, &format!("\"{name}\"{params}"), wait);
    }
    match shell_execute(&name, params.trim_start(), dir.as_deref(), show.unwrap_or(1)) {
        Ok(h) => {
            if h != 0 {
                if wait {
                    return sh.wait(PROCESS_INFORMATION { hProcess: h, hThread: 0, dwProcessId: 0, dwThreadId: 0 });
                }
                unsafe { CloseHandle(h) };
            }
            0
        }
        Err(code) => {
            if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
                errln(&format!("The system cannot find the file {name}."));
            } else {
                errln(&error_text(code));
            }
            sh.errorlevel = 9059;
            1
        }
    }
}

const CLASSES: &str = "SOFTWARE\\Classes";

fn subkeys(key: &str) -> Vec<String> {
    let mut v = Vec::new();
    unsafe {
        let mut h = 0isize;
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, w(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return v;
        }
        let mut name = [0u16; 300];
        let mut i = 0;
        loop {
            let mut n = name.len() as u32;
            if RegEnumKeyExW(h, i, name.as_mut_ptr(), &mut n, null_mut(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            v.push(String::from_utf16_lossy(&name[..n as usize]));
            i += 1;
        }
        RegCloseKey(h);
    }
    v
}

/// Set (or with `None` remove) a key's default value under HKLM.
fn set_default(key: &str, value: Option<&str>) -> Result<(), u32> {
    unsafe {
        let mut h = 0isize;
        let r = RegCreateKeyExW(HKEY_LOCAL_MACHINE, w(key).as_ptr(), 0, null(), 0, KEY_WRITE, null(), &mut h, null_mut());
        if r != 0 {
            return Err(r as u32);
        }
        let r = match value {
            Some(v) => {
                let wv = w(v);
                RegSetValueExW(h, null(), 0, REG_SZ, wv.as_ptr() as *const u8, (wv.len() * 2) as u32)
            }
            None => RegDeleteValueW(h, null()),
        };
        RegCloseKey(h);
        if r != 0 {
            Err(r as u32)
        } else {
            Ok(())
        }
    }
}

fn write_failed(code: u32, what: &str) -> i32 {
    errln(&error_text(code));
    errln(&format!("Error occurred while processing: {what}."));
    code as i32
}

pub fn assoc(_: &mut Shell, args: &str) -> i32 {
    let t = args.trim();
    let lookup = |ext: &str| reg_string(HKEY_LOCAL_MACHINE, &format!("{CLASSES}\\{ext}"), "").filter(|v| !v.is_empty());
    if t.is_empty() {
        for k in subkeys(CLASSES) {
            if k.starts_with('.') {
                if let Some(v) = lookup(&k) {
                    outln(&format!("{k}={v}"));
                }
            }
        }
        return 0;
    }
    match t.split_once('=') {
        None => {
            let t = t.split([' ', '\t']).next().unwrap_or(""); // one extension, whatever follows it
            match lookup(t) {
                Some(v) => {
                    outln(&format!("{t}={v}"));
                    0
                }
                None => {
                    errln(&format!("File association not found for extension {t}"));
                    1
                }
            }
        }
        Some((ext, kind)) => {
            let ext = ext.trim();
            if kind.is_empty() && lookup(ext).is_none() {
                errln(&format!("File association not found for extension {ext}"));
                return 1;
            }
            match set_default(&format!("{CLASSES}\\{ext}"), if kind.is_empty() { None } else { Some(kind) }) {
                Ok(()) => {
                    if !kind.is_empty() {
                        outln(&format!("{ext}={kind}"));
                    }
                    0
                }
                Err(code) => write_failed(code, ext),
            }
        }
    }
}

pub fn ftype(_: &mut Shell, args: &str) -> i32 {
    let t = args.trim();
    let key = |kind: &str| format!("{CLASSES}\\{kind}\\Shell\\Open\\Command");
    let lookup = |kind: &str| reg_string(HKEY_LOCAL_MACHINE, &key(kind), "").filter(|v| !v.is_empty());
    if t.is_empty() {
        for k in subkeys(CLASSES) {
            if !k.starts_with('.') {
                if let Some(v) = lookup(&k) {
                    outln(&format!("{k}={v}"));
                }
            }
        }
        return 0;
    }
    let missing = |kind: &str| {
        errln(&format!("File type '{kind}' not found or no open command associated with it."));
        2
    };
    match t.split_once('=') {
        None => match lookup(t) {
            Some(v) => {
                outln(&format!("{t}={v}"));
                0
            }
            None => missing(t),
        },
        Some((kind, command)) => {
            let kind = kind.trim();
            if command.is_empty() && lookup(kind).is_none() {
                return missing(kind);
            }
            match set_default(&key(kind), if command.is_empty() { None } else { Some(command) }) {
                Ok(()) => {
                    if !command.is_empty() {
                        outln(&format!("{kind}={command}"));
                    }
                    0
                }
                Err(code) => write_failed(code, kind),
            }
        }
    }
}
