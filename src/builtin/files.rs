//! TYPE, COPY, MOVE, DEL, REN, MD, RD, MKLINK.

use super::question::{Answer, Question};
use super::{check_switches, parse_args, split_dir};
use crate::expand::strip_quotes;
use crate::io::{self, errln, out, outln};
use crate::parse::is_delim;
use crate::shell::Shell;
use crate::win::*;
use std::ptr::{null, null_mut};

pub const SYNTAX: &str = "The syntax of the command is incorrect.";

pub fn has_wild(s: &str) -> bool {
    s.contains(['*', '?'])
}

/// The words of an argument list, without their quotes. `""` is a word too.
fn words(sh: &Shell, s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut inq = false;
    for c in s.chars() {
        if !inq && is_delim(c) {
            out.extend(cur.take());
            continue;
        }
        let word = cur.get_or_insert_default();
        if c == '"' {
            inq = !inq;
        } else {
            word.push(c);
        }
    }
    out.extend(cur);
    if sh.bridge {
        for p in &mut out {
            *p = crate::bridge::to_windows(p);
        }
    }
    out
}

/// Files matching a wildcard, with the folder part as typed in front.
fn expand_files(pattern: &str) -> Vec<String> {
    let (dir, _) = split_dir(pattern);
    match Find::new(pattern) {
        Ok(it) => it.filter(|e| !e.is_dir()).map(|e| format!("{dir}{}", e.name)).collect(),
        Err(_) => Vec::new(),
    }
}

fn file_name(p: &str) -> &str {
    p.rsplit(['\\', '/', ':']).next().unwrap_or(p)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir.ends_with(['\\', '/', ':']) {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

fn same_file(a: &str, b: &str) -> bool {
    full_path(a).eq_ignore_ascii_case(&full_path(b))
}

/// How many trailing bytes begin a UTF-8 sequence that is not finished yet.
fn utf8_incomplete(b: &[u8]) -> usize {
    for back in 1..=b.len().min(3) {
        let c = b[b.len() - back];
        if c & 0xC0 == 0x80 {
            continue;
        }
        let need = match c {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        return if need > back { back } else { 0 };
    }
    0
}

/// Print a file. It is read in blocks (never the whole file). On a console the text stops at Ctrl+Z as in
/// cmd; into a file or pipe every byte goes through. Unlike cmd, a multi-byte character that straddles two
/// blocks is not broken. With `header` the name is announced on stderr once the file is open.
fn type_file(sh: &Shell, path: &str, header: bool) -> Result<(), u32> {
    let h = unsafe {
        CreateFileW(w(path).as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), OPEN_EXISTING, 0, 0)
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    if header {
        io::err(&format!("\r\n{path}\r\n\r\n\r\n"));
    }
    let stdout = io::stdout();
    let to_text = io::is_console(stdout) || io::UNICODE_OUT.load(std::sync::atomic::Ordering::Relaxed);
    let mut buf = vec![0u8; 64 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let mut first = true;
    let mut utf16 = false;
    loop {
        let mut n = 0u32;
        if unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) } == 0 || n == 0 {
            break;
        }
        let mut chunk = &buf[..n as usize];
        if first {
            first = false;
            if chunk.starts_with(&[0xFF, 0xFE]) {
                utf16 = true;
                chunk = &chunk[2..];
            }
        }
        if utf16 {
            carry.extend_from_slice(chunk);
            let even = carry.len() & !1;
            let units: Vec<u16> = carry[..even].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            carry.drain(..even);
            io::write(stdout, &String::from_utf16_lossy(&units));
            continue;
        }
        let (chunk, eof) = match chunk.iter().position(|&b| b == 0x1A).filter(|_| to_text) {
            Some(i) => (&chunk[..i], true),
            None => (chunk, false),
        };
        if to_text {
            carry.extend_from_slice(chunk);
            let hold = if sh.cp == CP_UTF8 && !eof { utf8_incomplete(&carry) } else { 0 };
            let cut = carry.len() - hold;
            io::write(stdout, &io::decode(&carry[..cut], sh.cp));
            carry.drain(..cut);
        } else if !io::write_bytes(stdout, chunk) {
            break;
        }
        if eof {
            break;
        }
    }
    unsafe { CloseHandle(h) };
    Ok(())
}

pub fn type_(sh: &mut Shell, args: &str) -> i32 {
    let ops = words(sh, args);
    if ops.is_empty() || (!sh.bridge && has_switch(args)) {
        errln(SYNTAX);
        return 1;
    }
    // several files: each is announced by name
    let multi = ops.len() > 1 || ops.iter().any(|o| has_wild(o));
    let mut ret = 0;
    for op in &ops {
        if op.is_empty() {
            errln(&error_text(ERROR_PATH_NOT_FOUND));
            return 1;
        }
        if has_wild(op) {
            let files = expand_files(op);
            if files.is_empty() {
                errln(&error_text(ERROR_FILE_NOT_FOUND));
                ret = 1;
            }
            for f in files {
                if let Err(code) = type_file(sh, &f, true) {
                    errln(&error_text(code));
                    ret = 1;
                }
            }
        } else if let Err(code) = type_file(sh, op, multi) {
            errln(&error_text(code));
            if ops.len() > 1 {
                errln(&format!("Error occurred while processing: {op}."));
            }
            ret = 1;
        }
    }
    ret
}

fn create_dirs(full: &str) -> Result<(), u32> {
    if unsafe { CreateDirectoryW(w(full).as_ptr(), null()) } != 0 {
        return Ok(());
    }
    let code = last_error();
    if code == ERROR_PATH_NOT_FOUND {
        if let Some(i) = full.trim_end_matches('\\').rfind('\\') {
            let parent = &full[..i];
            if parent.len() > 2 && !is_dir(parent) {
                create_dirs(parent)?;
                if unsafe { CreateDirectoryW(w(full).as_ptr(), null()) } != 0 {
                    return Ok(());
                }
                return Err(last_error());
            }
        }
    }
    Err(code)
}

/// To cmd a slash outside quotes begins a switch, and MD and TYPE have none: `md a/b` is an error there.
fn has_switch(args: &str) -> bool {
    args.split('"').step_by(2).any(|outside| outside.contains('/'))
}

pub fn md(sh: &mut Shell, args: &str) -> i32 {
    if !sh.bridge && has_switch(args) {
        errln(SYNTAX);
        return 1;
    }
    let mut ops = words(sh, args);
    if sh.bridge {
        ops.retain(|o| o != "-p"); // parents are always created
    }
    if ops.is_empty() {
        errln(SYNTAX);
        return 1;
    }
    let multi = ops.len() > 1;
    let mut ret = 0;
    sh.fs_touched = true;
    for op in &ops {
        let full = full_path(op);
        let wrong = match op.as_str() {
            "" => Some(ERROR_INVALID_NAME),
            _ if super::no_such_drive(&full) => Some(ERROR_INVALID_DRIVE),
            _ if full.eq_ignore_ascii_case(r"\\.\nul") => continue, // always there, as far as MD is concerned
            _ if full.starts_with(r"\\.\") => Some(ERROR_DIRECTORY), // CON and the other devices
            _ => None,
        };
        let failed = if let Some(code) = wrong {
            errln(&error_text(code));
            true
        } else if exists(&full) {
            errln(&format!("A subdirectory or file {op} already exists."));
            true
        } else if !sh.ext {
            // without command extensions only the last folder of the path is made
            let made = unsafe { CreateDirectoryW(w(&full).as_ptr(), std::ptr::null()) } != 0;
            if !made {
                errln("The directory or file cannot be created.");
            }
            !made
        } else if let Err(code) = create_dirs(&full) {
            errln(&error_text(code));
            true
        } else {
            false
        };
        if failed {
            if multi {
                errln(&format!("Error occurred while processing: {op}."));
            }
            ret = 1;
        }
    }
    ret
}

fn remove_tree(dir: &str) -> Result<(), u32> {
    let a = attrs(dir).ok_or_else(last_error)?;
    if a & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(ERROR_DIRECTORY);
    }
    // a junction or directory link is removed, never followed
    if a & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        let entries: Vec<Entry> = match Find::new(&format!("{dir}\\*")) {
            Ok(it) => it.filter(|e| !e.is_dots()).collect(),
            Err(_) => Vec::new(),
        };
        for e in entries {
            let p = format!("{dir}\\{}", e.name);
            if e.is_dir() {
                remove_tree(&p)?;
            } else {
                let wp = w(&p);
                unsafe {
                    if e.attr & FILE_ATTRIBUTE_READONLY != 0 {
                        SetFileAttributesW(wp.as_ptr(), FILE_ATTRIBUTE_NORMAL);
                    }
                    if DeleteFileW(wp.as_ptr()) == 0 {
                        return Err(last_error());
                    }
                }
            }
        }
    }
    if unsafe { RemoveDirectoryW(w(dir).as_ptr()) } == 0 {
        return Err(last_error());
    }
    Ok(())
}

pub fn rd(sh: &mut Shell, args: &str) -> i32 {
    let a = parse_args(sh, args, "sq?");
    if !check_switches(&a, "sq?") {
        return 1;
    }
    if a.operands.is_empty() {
        errln(SYNTAX);
        return 1;
    }
    let (tree, quiet) = (a.has("s"), a.has("q"));
    let mut ret = 0;
    sh.fs_touched = true;
    for op in &a.operands {
        let r = if tree {
            if !quiet && !Question::Sure.ask(op).approved() {
                ret = 1;
                continue;
            }
            remove_tree(op.trim_end_matches('\\'))
        } else if unsafe { RemoveDirectoryW(w(op).as_ptr()) } == 0 {
            Err(last_error())
        } else {
            Ok(())
        };
        if let Err(code) = r {
            errln(&error_text(code));
            ret = code as i32;
        }
    }
    ret
}

/// What DIR and DEL say about a list of attributes (`/A:HS`) with something else in it.
pub fn bad_attributes(spec: &str) -> Option<String> {
    let at = spec.find(|c: char| !"drhsailovx-".contains(c))?;
    Some(format!("Parameter format not correct - \"{}\".", &spec[at..]))
}

/// `/A` attribute filter: letters to require, `-letter` to exclude. (must-have bits, must-not bits)
pub fn attr_filter(spec: &str) -> (u32, u32) {
    let (mut want, mut not) = (0u32, 0u32);
    let mut neg = false;
    for c in spec.chars() {
        let bit = match c.to_ascii_lowercase() {
            '-' => {
                neg = true;
                continue;
            }
            'd' => FILE_ATTRIBUTE_DIRECTORY,
            'r' => FILE_ATTRIBUTE_READONLY,
            'h' => FILE_ATTRIBUTE_HIDDEN,
            's' => FILE_ATTRIBUTE_SYSTEM,
            'a' => FILE_ATTRIBUTE_ARCHIVE,
            'i' => FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            'l' => FILE_ATTRIBUTE_REPARSE_POINT,
            'o' => FILE_ATTRIBUTE_OFFLINE,
            'v' => FILE_ATTRIBUTE_INTEGRITY_STREAM,
            'x' => FILE_ATTRIBUTE_NO_SCRUB_DATA,
            _ => 0,
        };
        if neg {
            not |= bit;
        } else {
            want |= bit;
        }
        neg = false;
    }
    (want, not)
}

struct DelOpts {
    prompt: bool,
    force: bool,
    recurse: bool,
    filter: Option<(u32, u32)>,
}

fn del_in(dir: &str, mask: &str, o: &DelOpts) -> u32 {
    let mut n = 0;
    let entries: Vec<Entry> = match Find::new(&format!("{dir}{mask}")) {
        Ok(it) => it.filter(|e| !e.is_dir()).collect(),
        Err(_) => Vec::new(),
    };
    for e in entries {
        match o.filter {
            Some((want, not)) => {
                if e.attr & want != want || e.attr & not != 0 {
                    continue;
                }
            }
            None => {
                if e.attr & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
                    continue;
                }
            }
        }
        let p = full_path(&format!("{dir}{}", e.name));
        n += 1;
        if o.prompt && !Question::Delete.ask(&p).approved() {
            continue;
        }
        let wp = w(&p);
        unsafe {
            if e.attr & FILE_ATTRIBUTE_READONLY != 0 {
                if !o.force {
                    outln(&p);
                    errln(&error_text(ERROR_ACCESS_DENIED));
                    continue;
                }
                SetFileAttributesW(wp.as_ptr(), e.attr & !FILE_ATTRIBUTE_READONLY);
            }
            if DeleteFileW(wp.as_ptr()) == 0 {
                let code = last_error();
                outln(&p);
                errln(&error_text(code));
            } else if o.recurse {
                outln(&format!("Deleted file - {p}"));
            }
        }
    }
    if o.recurse {
        let subs: Vec<String> = match Find::new(&format!("{dir}*")) {
            Ok(it) => it.filter(|e| e.is_dir() && !e.is_dots() && e.attr & FILE_ATTRIBUTE_REPARSE_POINT == 0).map(|e| e.name).collect(),
            Err(_) => Vec::new(),
        };
        for s in subs {
            n += del_in(&format!("{dir}{s}\\"), mask, o);
        }
    }
    n
}

/// DEL's switches, read in order as cmd reads them. One `-` after the slash is passed over (`/-s` is `/s`,
/// and `/-a` takes back an earlier `/a`). A switch with more after its letter is refused whole, as anything
/// ignored here could widen what is deleted: `/sq` is neither `/s` nor `/q`, and deletes nothing.
fn del_switches(a: &super::Args) -> Option<(DelOpts, bool)> {
    let mut o = DelOpts { prompt: false, force: false, recurse: false, filter: None };
    let mut quiet = false;
    for raw in &a.raw {
        let (dash, body) = raw.strip_prefix('-').map_or((false, raw.as_str()), |b| (true, b));
        let letter = body.chars().next().map(|c| c.to_ascii_lowercase());
        // only `/a` takes something after its letter, and not after a `-`
        if matches!(letter, Some('p' | 'f' | 's' | 'q' | 'a')) && body.len() > 1 && (dash || letter != Some('a')) {
            errln(&format!("Parameter format not correct - \"{body}\"."));
            return None;
        }
        match letter {
            Some('p') => o.prompt = true,
            Some('f') => o.force = true,
            Some('s') => o.recurse = true,
            Some('q') => quiet = true,
            Some('a') if dash => o.filter = None,
            Some('a') => {
                // A letter that names no attribute must stop the command: ignored, `del /a:z *` would delete everything.
                let spec = body[1..].trim_start_matches(':').to_ascii_lowercase();
                if let Some(message) = bad_attributes(&spec) {
                    errln(&message);
                    return None;
                }
                o.filter = Some(attr_filter(&spec));
            }
            _ => {
                errln(&format!("Invalid switch - \"{body}\"."));
                return None;
            }
        }
    }
    Some((o, quiet))
}

pub fn del(sh: &mut Shell, args: &str) -> i32 {
    let a = parse_args(sh, args, "pfsqa?");
    let Some((o, quiet)) = del_switches(&a) else {
        return 1;
    };
    if a.operands.is_empty() {
        errln(SYNTAX);
        return 1;
    }
    let mut ret = 0;
    sh.fs_touched = true;
    for op in &a.operands {
        let mut pat = op.clone();
        if !has_wild(&pat) && is_dir(&pat) {
            pat = join(&pat, "*");
        }
        let (dir, mask) = split_dir(&pat);
        if (mask == "*" || mask == "*.*") && !quiet && !o.prompt && !Question::Sure.ask(&full_path(&pat)).approved() {
            ret = 1; // declined
            continue;
        }
        if del_in(&dir, &mask, &o) == 0 {
            errln(&format!("Could Not Find {}", full_path(&pat)));
        }
    }
    ret
}

/// The DOS wildcard rename: `*.bak` applied to `report.txt` gives `report.bak`.
pub fn wild_rename(src: &str, pat: &str) -> String {
    if !has_wild(pat) {
        return pat.to_string();
    }
    // Work across the complete filename. A literal dot advances to the
    // next extension, whereas a star consumes up to the LAST occurrence
    // of the following character. Question marks stop at a dot.
    let mut pattern = pat.chars().peekable();
    let mut rest = src;
    let mut result = String::new();
    while let Some(c) = pattern.next() {
        match c {
            '*' => {
                let stop = pattern.peek().and_then(|&next| rest.rfind(next)).unwrap_or(rest.len());
                result.push_str(&rest[..stop]);
                rest = &rest[stop..];
            }
            '.' => {
                result.push('.');
                rest = rest.split_once('.').map_or("", |(_, tail)| tail);
            }
            _ => {
                let source = rest.chars().next().filter(|&v| v != '.');
                if let Some(v) = source {
                    rest = &rest[v.len_utf8()..];
                }
                if c != '?' {
                    result.push(c);
                } else if let Some(v) = source {
                    result.push(v);
                }
            }
        }
    }
    result.truncate(result.trim_end_matches('.').len());
    result
}

pub fn ren(sh: &mut Shell, args: &str) -> i32 {
    let a = parse_args(sh, args, "?");
    if a.operands.len() != 2 || a.operands[1].contains(['\\', '/', ':']) {
        errln(SYNTAX);
        return 1;
    }
    let (mut src, dst) = (a.operands[0].as_str(), &a.operands[1]);
    if src.ends_with('\\') && is_dir(src) {
        src = src.trim_end_matches('\\');
    }
    let (dir, _) = split_dir(src);
    // A folder is renamed when it is named in full. A wildcard is for files: `ren *.* *.bak` leaves the
    // folders alone.
    let wild = has_wild(src);
    let mut folders = false;
    let names: Vec<String> = match Find::new(src) {
        Ok(it) => it
            .filter(|e| {
                folders |= wild && e.is_dir() && !e.is_dots();
                !e.is_dots() && !(wild && e.is_dir())
            })
            .map(|e| e.name)
            .collect(),
        Err(_) => Vec::new(),
    };
    if names.is_empty() {
        errln(if folders { SYNTAX.to_string() } else { error_text(ERROR_FILE_NOT_FOUND) }.as_str());
        return 1;
    }
    sh.fs_touched = true;
    let mut ret = 0;
    for name in names {
        let new = wild_rename(&name, dst);
        if unsafe { MoveFileExW(w(&format!("{dir}{name}")).as_ptr(), w(&format!("{dir}{new}")).as_ptr(), 0) } == 0 {
            match last_error() {
                ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS => errln("A duplicate file name exists, or the file\r\ncannot be found."),
                code => errln(&error_text(code)),
            }
            ret = 1;
        }
    }
    ret
}

/// Should an existing destination be confirmed? `/-Y` asks, `/Y` does not, on the command line or else in
/// COPYCMD. Without either the prompt asks and a batch file does not.
fn must_ask(sh: &Shell, a: &super::Args) -> bool {
    for switch in a.switches.iter().rev() {
        match switch.as_str() {
            "-y" => return true,
            "y" => return false,
            _ => {}
        }
    }
    let preset = get_env("COPYCMD").unwrap_or_default().to_ascii_lowercase();
    match (preset.rfind("/y"), preset.rfind("/-y")) {
        (None, None) => !sh.in_batch(),
        (quiet, asks) => asks > quiet,
    }
}

pub fn mv(sh: &mut Shell, args: &str) -> i32 {
    let a = parse_args(sh, args, "y-?");
    // MOVE accepts a single leading overwrite switch. Reject misplaced
    // switches before resolving either operand or touching a file.
    let valid = match a.switches.as_slice() {
        [] => true,
        [flag] if matches!(flag.as_str(), "y" | "-y") => {
            args.trim_start_matches(is_delim).split(is_delim).next().is_some_and(|s| s.eq_ignore_ascii_case(&format!("/{flag}")))
        }
        _ => false,
    };
    if !valid || a.operands.is_empty() || a.operands.len() > 2 {
        errln(SYNTAX);
        return 1;
    }
    let src = &a.operands[0];
    let dst = a.operands.get(1).cloned().unwrap_or_else(|| ".".to_string());
    let mut ask = must_ask(sh, &a);
    let wild = has_wild(src);
    let sources: Vec<String> = if wild {
        expand_files(src)
    } else if exists(src) {
        vec![src.clone()]
    } else {
        Vec::new()
    };
    // Validate the whole operation before moving the first match. /Y
    // suppresses confirmation, but never permits merging multiple files.
    let (parent, _) = split_dir(src);
    if wild && !parent.is_empty() && !is_dir(&parent) {
        errln(&error_text(ERROR_FILE_NOT_FOUND));
        return 1;
    }
    if has_wild(&dst) {
        errln(&error_text(ERROR_INVALID_NAME));
        return 1;
    }
    if sources.is_empty() {
        if wild {
            errln("A duplicate file name exists, or the file\r\ncannot be found.");
        } else {
            errln(&error_text(ERROR_FILE_NOT_FOUND));
        }
        return 1;
    }
    let into_dir = is_dir(&dst);
    if sources.len() > 1 && !into_dir {
        errln("Cannot move multiple files to a single file.");
        return 1;
    }
    let mut moved_dir = false;
    let (mut n, mut ret) = (0u32, 0);
    sh.fs_touched = true;
    for s in &sources {
        let is_directory = is_dir(s);
        let target =
            if into_dir && !(is_directory && same_file(s, &dst)) { join(&dst, file_name(s.trim_end_matches('\\'))) } else { dst.clone() };
        if is_file(&target) && !same_file(s, &target) && ask {
            match Question::Overwrite.ask(&full_path(&target)) {
                Answer::No => continue,
                Answer::All => ask = false,
                Answer::Yes => {}
            }
        }
        if wild {
            outln(&full_path(s));
        }
        if unsafe { MoveFileExW(w(s).as_ptr(), w(&target).as_ptr(), MOVEFILE_COPY_ALLOWED | MOVEFILE_REPLACE_EXISTING) } == 0 {
            errln(&error_text(last_error()));
            ret = 1;
        } else {
            n += 1;
            moved_dir |= is_directory;
        }
    }
    outln(&format!("{n:>9} {} moved.", if moved_dir { "dir(s)" } else { "file(s)" }));
    ret
}

fn read_until_eof(path: &str, text_mode: bool) -> Result<Vec<u8>, u32> {
    let mut data = io::read_file(path)?;
    if text_mode {
        if let Some(i) = data.iter().position(|&b| b == 0x1A) {
            data.truncate(i);
        }
    }
    Ok(data)
}

fn write_new(path: &str, data: &[u8]) -> Result<(), u32> {
    unsafe {
        let h = CreateFileW(w(path).as_ptr(), GENERIC_WRITE, 0, null(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let ok = io::write_bytes(h, data);
        let code = last_error();
        CloseHandle(h);
        if ok {
            Ok(())
        } else {
            Err(code)
        }
    }
}

/// One name on COPY's command line, with the /A or /B that governs it (`None`: whatever the operation
/// defaults to, text when files are joined and binary otherwise).
struct CopyName {
    name: String,
    ascii: Option<bool>,
}

struct CopyLine {
    sources: Vec<CopyName>,
    dest: Option<CopyName>,
    /// a `+` joined two names
    joined: bool,
    /// one name and a `+` with nothing after it (`copy file+,,`): a plain copy that may land on the file
    /// itself, which is how a file is given today's date
    touch: bool,
    switches: Vec<String>,
}

/// Split COPY's arguments. `+` joins sources wherever the blanks are; `/A` and `/B` apply to the name
/// before them and to every name after.
fn copy_line(sh: &Shell, args: &str) -> Option<CopyLine> {
    let c: Vec<char> = args.chars().collect();
    let mut l = CopyLine { sources: Vec::new(), dest: None, joined: false, touch: false, switches: Vec::new() };
    let mut mode: Option<bool> = None;
    let (mut after_plus, mut plus_empty) = (false, false);
    let mut last = 0u8; // what a following /A or /B sticks to: 1 the last source, 2 the destination
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == ' ' || ch == '\t' {
            i += 1;
        } else if is_delim(ch) {
            // `name+,`: nothing follows the plus, and the list of sources is over
            if after_plus {
                after_plus = false;
                plus_empty = true;
            }
            i += 1;
        } else if ch == '+' {
            if l.sources.is_empty() || after_plus || plus_empty || l.dest.is_some() {
                return None;
            }
            after_plus = true;
            i += 1;
        } else {
            let start = i;
            let mut inq = false;
            while i < c.len() && (inq || !(is_delim(c[i]) || c[i] == '+')) {
                inq ^= c[i] == '"';
                i += 1;
            }
            let word: String = c[start..i].iter().collect();
            // a Linux-style path is one name; otherwise an unquoted slash begins a switch
            let mut pieces: Vec<(String, bool)> = Vec::new();
            match if sh.bridge { crate::bridge::path_word(&word, "abvynzdl-?") } else { None } {
                Some(p) => pieces.push((p, false)),
                None => {
                    let (mut piece, mut is_switch, mut inq) = (String::new(), false, false);
                    for ch in word.chars() {
                        if ch == '"' {
                            inq = !inq;
                        } else if ch == '/' && !inq {
                            if is_switch || !piece.is_empty() {
                                pieces.push((std::mem::take(&mut piece), is_switch));
                            }
                            is_switch = true;
                        } else {
                            piece.push(ch);
                        }
                    }
                    if is_switch || !piece.is_empty() {
                        pieces.push((piece, is_switch));
                    }
                }
            }
            for (piece, is_switch) in pieces {
                if is_switch {
                    let s = piece.to_ascii_lowercase();
                    if s == "a" || s == "b" {
                        mode = Some(s == "a");
                        match last {
                            1 => l.sources.last_mut()?.ascii = mode,
                            2 => l.dest.as_mut()?.ascii = mode,
                            _ => {}
                        }
                    }
                    l.switches.push(s);
                } else if l.sources.is_empty() || after_plus {
                    l.joined |= after_plus;
                    after_plus = false;
                    l.sources.push(CopyName { name: piece, ascii: mode });
                    last = 1;
                } else if l.dest.is_none() {
                    l.dest = Some(CopyName { name: piece, ascii: mode });
                    last = 2;
                } else {
                    return None;
                }
            }
        }
    }
    l.touch = (after_plus || plus_empty) && !l.joined && l.sources.len() == 1;
    Some(l)
}

fn is_device(name: &str) -> bool {
    name.eq_ignore_ascii_case("nul") || name.eq_ignore_ascii_case("con")
}

/// What `copy con file` reads: everything typed until Ctrl+Z.
fn read_console_text(sh: &Shell) -> Vec<u8> {
    let mut text = String::new();
    while let Some(l) = io::read_line() {
        if let Some(i) = l.find('\x1A') {
            text.push_str(&l[..i]);
            break;
        }
        text.push_str(&l);
        text.push_str("\r\n");
    }
    io::encode(&text, sh.cp)
}

/// The bytes one source contributes: a text source ends at its first Ctrl+Z.
fn read_source(sh: &Shell, name: &str, ascii: bool) -> Result<Vec<u8>, u32> {
    if name.eq_ignore_ascii_case("nul") {
        Ok(Vec::new())
    } else if name.eq_ignore_ascii_case("con") {
        Ok(read_console_text(sh))
    } else {
        read_until_eof(name, ascii)
    }
}

fn append_to(path: &str, data: &[u8]) -> Result<(), u32> {
    unsafe {
        let h = CreateFileW(w(path).as_ptr(), FILE_APPEND_DATA, FILE_SHARE_READ, null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let ok = io::write_bytes(h, data);
        let code = last_error();
        CloseHandle(h);
        if ok {
            Ok(())
        } else {
            Err(code)
        }
    }
}

fn now_stamp(path: &str) -> Result<(), u32> {
    unsafe {
        let h = CreateFileW(
            w(path).as_ptr(),
            0x100,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let mut now = FILETIME::default();
        GetSystemTimeAsFileTime(&mut now);
        let ok = SetFileTime(h, null(), null(), &now);
        let code = last_error();
        CloseHandle(h);
        if ok == 0 {
            return Err(code);
        }
    }
    Ok(())
}

/// /Z shows how far the copy has got.
unsafe extern "system" fn copy_progress(
    total: i64,
    done: i64,
    _: i64,
    _: i64,
    _: u32,
    _: u32,
    _: HANDLE,
    _: HANDLE,
    _: *const core::ffi::c_void,
) -> u32 {
    let percent = if total > 0 { done * 100 / total } else { 100 };
    out(&format!("\r{percent:3}% copied "));
    0
}

// COPY excludes hidden and system sources, even when explicitly named.
// Other commands have their own visibility rules.
fn copy_excluded(name: &str) -> bool {
    attrs(name).is_some_and(|a| a & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0)
}

fn copy_matches(pattern: &str) -> Vec<String> {
    let (dir, _) = split_dir(pattern);
    let Ok(entries) = Find::new(pattern) else { return Vec::new() };
    entries
        .filter(|e| !e.is_dir() && e.attr & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) == 0)
        .map(|e| format!("{dir}{}", e.name))
        .collect()
}

fn copy_file(from: &str, to: &str, restartable: bool) -> Result<(), u32> {
    let ok = unsafe {
        if restartable {
            CopyFileExW(w(from).as_ptr(), w(to).as_ptr(), Some(copy_progress), null(), null_mut(), 2)
        } else {
            CopyFileW(w(from).as_ptr(), w(to).as_ptr(), 0)
        }
    };
    if ok != 0 {
        // CopyFileW preserves the source's read-only bit. CMD makes the new
        // copy writable. An existing read-only destination still fails above.
        if let Some(a) = attrs(to).filter(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
            if unsafe { SetFileAttributesW(w(to).as_ptr(), a & !FILE_ATTRIBUTE_READONLY) } == 0 {
                return Err(last_error());
            }
        }
        return Ok(());
    }
    // a destination whose folder does not exist is "path not found", however it was spelled
    Err(match last_error() {
        ERROR_DIRECTORY | 123 if to.ends_with(['\\', '/']) => ERROR_PATH_NOT_FOUND,
        code => code,
    })
}

fn copied(n: u32) {
    outln(&format!("{n:>9} file(s) copied."));
}

pub fn copy(sh: &mut Shell, args: &str) -> i32 {
    let Some(mut l) = copy_line(sh, args) else {
        outln(SYNTAX);
        return 1;
    };
    if l.sources.is_empty() || l.switches.iter().any(|s| !"abvynzdl-".contains(s.chars().next().unwrap_or(' '))) {
        outln(SYNTAX);
        return 1;
    }
    let switches = super::Args { raw: l.switches.clone(), switches: std::mem::take(&mut l.switches), operands: Vec::new() };
    let mut ask = must_ask(sh, &switches);
    let restartable = switches.has("z");
    sh.fs_touched = true;
    // a folder as the source means every file in it
    if l.sources.len() == 1 {
        let s = &mut l.sources[0];
        if !has_wild(&s.name) && !s.name.ends_with(['\\', '/']) && !is_device(&s.name) && is_dir(&s.name) {
            s.name = join(&s.name, "*");
        }
    }
    let one_wild = l.sources.len() == 1 && has_wild(&l.sources[0].name);
    let dest = l.dest.as_ref().map_or(".", |d| d.name.as_str()).to_string();
    let dest_ascii = l.dest.as_ref().and_then(|d| d.ascii);
    let into_dir = is_dir(&dest);
    let place = |source: &str| -> String {
        let base = file_name(source);
        if into_dir {
            join(&dest, base)
        } else if has_wild(&dest) {
            let (d, mask) = split_dir(&dest);
            format!("{d}{}", wild_rename(base, &mask))
        } else {
            dest.clone()
        }
    };

    if l.joined || (one_wild && !into_dir && !has_wild(&dest)) {
        // Joining. Text is the default: each source ends at its first Ctrl+Z and the result gets one.
        let mut files: Vec<(String, bool)> = Vec::new();
        for (k, s) in l.sources.iter().enumerate() {
            let ascii = s.ascii.unwrap_or(true);
            if has_wild(&s.name) || (!is_device(&s.name) && copy_excluded(&s.name)) {
                let found = copy_matches(&s.name);
                if k == 0 && found.is_empty() {
                    out(&format!("{} \r\n", s.name));
                    errln(&error_text(ERROR_FILE_NOT_FOUND));
                    copied(0);
                    return 1;
                }
                files.extend(found.into_iter().map(|f| (f, ascii)));
            } else if is_file(&s.name) || is_device(&s.name) {
                files.push((s.name.clone(), ascii));
            } else if k == 0 {
                outln(&error_text(ERROR_FILE_NOT_FOUND));
                return 1;
            }
            // a later source that is not there is passed over without a word
        }
        // without a destination the result takes the first file's name, here
        let target = if l.dest.is_some() { place(&files[0].0) } else { file_name(&files[0].0).to_string() };
        if target.ends_with(['\\', '/']) {
            outln(&files[0].0);
            errln(&error_text(ERROR_PATH_NOT_FOUND));
            copied(0);
            return 1;
        }
        // The destination may be the first source, which is then kept and added to. Anywhere else in the
        // list it would be read after being overwritten, so it is left out.
        let onto_first = !is_device(&target) && same_file(&files[0].0, &target);
        let mut all: Vec<u8> = Vec::new();
        for (k, (f, ascii)) in files.iter().enumerate() {
            let is_target = !is_device(f) && same_file(f, &target);
            if is_target && k > 0 {
                continue;
            }
            outln(f);
            if is_target {
                continue;
            }
            match read_source(sh, f, *ascii) {
                Ok(d) => all.extend_from_slice(&d),
                Err(code) => errln(&error_text(code)),
            }
        }
        if dest_ascii.unwrap_or(l.sources.last().and_then(|s| s.ascii).unwrap_or(true)) {
            all.push(0x1A);
        }
        let written = if target.eq_ignore_ascii_case("nul") {
            Ok(())
        } else if onto_first {
            append_to(&target, &all)
        } else {
            if ask && is_file(&target) && matches!(Question::Overwrite.ask(&target), Answer::No) {
                copied(0);
                return 0;
            }
            write_new(&target, &all)
        };
        return match written {
            Ok(()) => {
                copied(1);
                0
            }
            Err(code) => {
                errln(&error_text(code));
                copied(0);
                1
            }
        };
    }

    let src = &l.sources[0];
    let src_ascii = src.ascii.unwrap_or(false);
    let excluded = !one_wild && !is_device(&src.name) && copy_excluded(&src.name);
    let files: Vec<String> = if one_wild {
        copy_matches(&src.name)
    } else if excluded {
        Vec::new()
    } else if is_file(&src.name) || is_device(&src.name) {
        vec![src.name.clone()]
    } else {
        Vec::new()
    };
    if files.is_empty() {
        if one_wild || excluded {
            out(&format!("{} \r\n", src.name));
            errln(&error_text(ERROR_FILE_NOT_FOUND));
            copied(0);
        } else {
            outln(&error_text(ERROR_FILE_NOT_FOUND));
        }
        return 1;
    }
    let (mut n, mut ret) = (0u32, 0);
    for f in &files {
        let target = place(f);
        if one_wild {
            outln(f);
        }
        if target.eq_ignore_ascii_case("nul") {
            n += 1;
            continue;
        }
        if !is_device(f) && same_file(f, &target) {
            if l.touch {
                // `copy file+,,`: the file stays as it is and gets today's date
                match now_stamp(f) {
                    Ok(()) => n += 1,
                    Err(code) => {
                        errln(&error_text(code));
                        ret = 1;
                    }
                }
            } else {
                outln("The file cannot be copied onto itself.");
                ret = 1;
                break;
            }
            continue;
        }
        if ask && is_file(&target) {
            match Question::Overwrite.ask(&target) {
                Answer::No => continue,
                Answer::All => ask = false,
                Answer::Yes => {}
            }
        }
        // An existing directory already had the source name appended by place().
        // CopyFileW may strip a trailing separator and create a file instead.
        let done = if target.ends_with(['\\', '/']) {
            Err(ERROR_PATH_NOT_FOUND)
        } else if is_device(f) || src_ascii {
            // read as text (to the first Ctrl+Z) and, unless the destination is binary, end with one
            read_source(sh, f, src_ascii).and_then(|mut d| {
                if src_ascii && dest_ascii.unwrap_or(true) {
                    d.push(0x1A);
                }
                write_new(&target, &d)
            })
        } else {
            copy_file(f, &target, restartable)
        };
        match done {
            Ok(()) => n += 1,
            Err(code) => {
                errln(&error_text(code));
                ret = 1;
            }
        }
    }
    copied(n);
    ret
}

pub fn make_junction(link: &str, target: &str) -> Result<(), u32> {
    let target_full = full_path(target);
    unsafe {
        if CreateDirectoryW(w(link).as_ptr(), null()) == 0 {
            return Err(last_error());
        }
        let h = CreateFileW(
            w(link).as_ptr(),
            GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            let code = last_error();
            RemoveDirectoryW(w(link).as_ptr());
            return Err(code);
        }
        let subst: Vec<u16> = format!("\\??\\{target_full}").encode_utf16().collect();
        let print: Vec<u16> = target_full.encode_utf16().collect();
        let (sl, pl) = (subst.len() * 2, print.len() * 2);
        // REPARSE_DATA_BUFFER for a mount point
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&0xA000_0003u32.to_le_bytes());
        buf.extend_from_slice(&((8 + sl + 2 + pl + 2) as u16).to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&(sl as u16).to_le_bytes());
        buf.extend_from_slice(&((sl + 2) as u16).to_le_bytes());
        buf.extend_from_slice(&(pl as u16).to_le_bytes());
        for u in subst.iter().chain([0u16].iter()).chain(print.iter()).chain([0u16].iter()) {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 0x000900A4, buf.as_ptr() as *const _, buf.len() as u32, null_mut(), 0, &mut ret, null_mut());
        let code = last_error();
        CloseHandle(h);
        if ok == 0 {
            RemoveDirectoryW(w(link).as_ptr());
            return Err(code);
        }
    }
    Ok(())
}

pub fn mklink(sh: &mut Shell, args: &str) -> i32 {
    let a = parse_args(sh, args, "dhj?");
    if !check_switches(&a, "dhj?") {
        return 1;
    }
    if a.operands.len() != 2 {
        if !args.trim().is_empty() {
            errln(SYNTAX);
        }
        if a.operands.len() < 2 {
            // with too little to go on, cmd adds the command's help, on standard error
            if let Some(c) = super::TABLE.iter().find(|c| c.name == "mklink") {
                errln(c.help);
            }
        }
        return 1;
    }
    let (link, target) = (strip_quotes(&a.operands[0]), strip_quotes(&a.operands[1]));
    sh.fs_touched = true;
    let last = a.switches.iter().rev().find(|s| ["h", "j"].contains(&s.as_str())).map_or("", |s| s.as_str());
    let (kind, r) = if last == "h" {
        (
            "Hardlink",
            if unsafe { CreateHardLinkW(w(&link).as_ptr(), w(&target).as_ptr(), null_mut()) } == 0 { Err(last_error()) } else { Ok(()) },
        )
    } else if last == "j" {
        ("Junction", make_junction(&link, &target))
    } else {
        // 2 = allowed without elevation when Developer Mode is on
        let flags = if a.has("d") { 1 } else { 0 } | 2;
        (
            "symbolic link",
            if unsafe { CreateSymbolicLinkW(w(&link).as_ptr(), w(&target).as_ptr(), flags) } == 0 { Err(last_error()) } else { Ok(()) },
        )
    };
    match r {
        Ok(()) => {
            outln(&format!("{kind} created for {link} <<===>> {target}"));
            0
        }
        Err(ERROR_PRIVILEGE_NOT_HELD) => {
            errln("You do not have sufficient privilege to perform this operation.");
            1
        }
        Err(code) => {
            errln(&error_text(code));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_rename() {
        assert_eq!(wild_rename("report.txt", "*.bak"), "report.bak");
        assert_eq!(wild_rename("report.txt", "new.*"), "new.txt");
        assert_eq!(wild_rename("report.txt", "final.doc"), "final.doc");
        assert_eq!(wild_rename("abc.txt", "x??.*"), "xbc.txt");
        assert_eq!(wild_rename("a.txt", "*_old.*"), "a.txt_old");
        assert_eq!(wild_rename("long.name.dat", "copy.*"), "copy.name.dat");
        assert_eq!(wild_rename("ab1b2.dat", "*b.*"), "ab1b.dat");
        assert_eq!(wild_rename("aa.b.c.txt", "???.???"), "aa.b");
    }

    #[test]
    fn split_utf8() {
        assert_eq!(utf8_incomplete("abc".as_bytes()), 0);
        assert_eq!(utf8_incomplete(&"é".as_bytes()[..1]), 1);
        assert_eq!(utf8_incomplete(&"漢".as_bytes()[..2]), 2);
        assert_eq!(utf8_incomplete(&"👍".as_bytes()[..3]), 3);
        assert_eq!(utf8_incomplete("漢".as_bytes()), 0);
    }

    #[test]
    fn attribute_filters() {
        assert_eq!(attr_filter("h-s"), (FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM));
        assert_eq!(attr_filter(":d"), (FILE_ATTRIBUTE_DIRECTORY, 0));
    }
}
