//! DIR, and the short column listing behind the `ls` alias.

use super::files::{attr_filter, bad_attributes};
use super::{parse_args, split_dir, volume_lines};
use crate::expand::{date_string, group, time_hm};
use crate::io::{self, errln};
use crate::shell::{Shell, CTRL_C};
use crate::win::*;
use std::cmp::Ordering as Ord;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

const HIDDEN: u32 = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;

struct Opts {
    bare: bool,
    wide: bool,
    by_column: bool,
    lower: bool,
    recurse: bool,
    short: bool,
    legacy: bool,
    owner: bool,
    streams: bool,
    separators: bool,
    page: bool,
    /// attribute bits an entry must have, and bits it must not have
    filter: (u32, u32),
    /// sort keys: letter and "reversed"
    order: Vec<(char, bool)>,
    time: char,
}

#[derive(Default)]
struct Totals {
    files: u64,
    dirs: u64,
    bytes: u64,
}

/// Output that can stop for a key at every screenful (`/P`).
struct Out {
    palette: crate::terminal::Palette,
    page: usize,
    lines: usize,
    buf: String,
    failed: bool,
}

impl Out {
    fn new(paged: bool, rich: bool) -> Out {
        let page = if paged && io::is_console(io::stdout()) { io::console_height().saturating_sub(1).max(1) } else { 0 };
        Out {
            palette: crate::terminal::Palette::new(rich && crate::dress::colour()),
            page,
            lines: 0,
            buf: String::with_capacity(4096),
            failed: false,
        }
    }
    fn put(&mut self, s: &str) {
        if self.page == 0 {
            self.buf.push_str(s);
            if self.buf.len() >= 32 * 1024 {
                self.flush();
            }
            return;
        }
        for line in s.split_inclusive('\n') {
            io::out(line);
            if line.ends_with('\n') {
                self.lines += 1;
                if self.lines >= self.page {
                    io::out("Press any key to continue . . . ");
                    io::read_key();
                    io::out("\r\n");
                    self.lines = 0;
                }
            }
        }
    }
    fn flush(&mut self) {
        if !self.buf.is_empty() {
            self.failed |= !io::write(io::stdout(), &self.buf);
            self.buf.clear();
        }
    }
}

/// Apply one switch. `Err` is the message cmd prints for it.
fn apply(o: &mut Opts, s: &str) -> Result<(), String> {
    let invalid = || format!("Invalid switch - \"{s}\".");
    let (off, body) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let mut cs = body.chars();
    let Some(letter) = cs.next() else { return Err(invalid()) };
    let rest = cs.as_str().trim_start_matches(':');
    let known = |valid: &str| b"abcdlnopqrstwx4".contains(&(letter as u8)) && rest.chars().all(|c| valid.contains(c));
    match letter {
        'a' => {
            if let Some(message) = bad_attributes(rest) {
                return Err(message);
            }
            o.filter = if off {
                (0, HIDDEN)
            } else if rest.is_empty() {
                (0, 0)
            } else {
                attr_filter(rest)
            }
        }
        'o' => {
            o.order.clear();
            if !off {
                let mut rev = false;
                for (i, c) in rest.char_indices() {
                    match c {
                        '-' => rev = true,
                        k @ ('n' | 'e' | 's' | 'd' | 'g') => {
                            o.order.push((k, rev));
                            rev = false;
                        }
                        _ => return Err(format!("Parameter format not correct - \"{}\".", &rest[i..])),
                    }
                }
                if o.order.is_empty() {
                    o.order = vec![('g', false), ('n', false)];
                }
            }
        }
        't' => match rest.chars().next() {
            None => o.time = 'w',
            Some(c @ ('c' | 'a' | 'w')) => o.time = c,
            Some(_) => return Err(format!("Parameter format not correct - \"{rest}\".")),
        },
        _ if !known("") => return Err(invalid()),
        'b' => o.bare = !off,
        'c' => o.separators = !off,
        'd' => {
            o.wide = !off;
            o.by_column = !off;
        }
        'l' => o.lower = !off,
        'n' => o.legacy = off,
        '4' => {}
        'p' => o.page = !off,
        'q' => o.owner = !off,
        'r' => o.streams = !off,
        's' => o.recurse = !off,
        'w' => o.wide = !off,
        'x' => o.short = !off,
        _ => return Err(invalid()),
    }
    Ok(())
}

fn cmp_name(a: &str, b: &str) -> Ord {
    unsafe { lstrcmpiW(w(a).as_ptr(), w(b).as_ptr()) }.cmp(&0)
}

/// The part DIR /OE sorts by. `.` and `..` have none.
fn extension(name: &str) -> &str {
    if name == "." || name == ".." {
        return "";
    }
    name.rfind('.').map_or("", |i| &name[i..])
}

fn stamp(e: &Entry, field: char) -> u64 {
    match field {
        'c' => e.ctime,
        'a' => e.atime,
        _ => e.mtime,
    }
}

fn compare(a: &Entry, b: &Entry, o: &Opts) -> Ord {
    for &(key, rev) in &o.order {
        let c = match key {
            'n' => cmp_name(&a.name, &b.name),
            'e' => cmp_name(extension(&a.name), extension(&b.name)),
            's' => a.size.cmp(&b.size),
            'd' => stamp(a, o.time).cmp(&stamp(b, o.time)),
            _ => b.is_dir().cmp(&a.is_dir()),
        };
        let c = if rev { c.reverse() } else { c };
        if c != Ord::Equal {
            return c;
        }
    }
    Ord::Equal
}

/// The C runtime's `qsort`, step for step. DIR's sort is not stable, and the order cmd.exe gives entries
/// that compare equal (every file under /OG, same-size files under /OS, even `.` and `..`) is whatever
/// this algorithm leaves behind. A stable sort would be tidier and would not match.
fn crt_qsort<T>(v: &mut [T], cmp: &dyn Fn(&T, &T) -> Ord) {
    const CUTOFF: isize = 8;
    if v.len() < 2 {
        return;
    }
    let greater = |v: &[T], a: isize, b: isize| cmp(&v[a as usize], &v[b as usize]) == Ord::Greater;
    let equal = |v: &[T], a: isize, b: isize| cmp(&v[a as usize], &v[b as usize]) == Ord::Equal;
    let mut stack: Vec<(isize, isize)> = Vec::new();
    let (mut lo, mut hi) = (0isize, v.len() as isize - 1);
    loop {
        let size = hi - lo + 1;
        if size <= CUTOFF {
            // short runs: move the largest to the end, shrink, repeat
            let mut h = hi;
            while h > lo {
                let mut max = lo;
                let mut p = lo + 1;
                while p <= h {
                    if greater(v, p, max) {
                        max = p;
                    }
                    p += 1;
                }
                v.swap(max as usize, h as usize);
                h -= 1;
            }
        } else {
            // median of three, then partition around it
            let mut mid = lo + size / 2;
            if greater(v, lo, mid) {
                v.swap(lo as usize, mid as usize);
            }
            if greater(v, lo, hi) {
                v.swap(lo as usize, hi as usize);
            }
            if greater(v, mid, hi) {
                v.swap(mid as usize, hi as usize);
            }
            let (mut loguy, mut higuy) = (lo, hi);
            loop {
                if mid > loguy {
                    loop {
                        loguy += 1;
                        if !(loguy < mid && !greater(v, loguy, mid)) {
                            break;
                        }
                    }
                }
                if mid <= loguy {
                    loop {
                        loguy += 1;
                        if !(loguy <= hi && !greater(v, loguy, mid)) {
                            break;
                        }
                    }
                }
                loop {
                    higuy -= 1;
                    if !(higuy > mid && greater(v, higuy, mid)) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                v.swap(loguy as usize, higuy as usize);
                if mid == higuy {
                    mid = loguy;
                }
            }
            higuy += 1;
            if mid < higuy {
                loop {
                    higuy -= 1;
                    if !(higuy > mid && equal(v, higuy, mid)) {
                        break;
                    }
                }
            }
            if mid >= higuy {
                loop {
                    higuy -= 1;
                    if !(higuy > lo && equal(v, higuy, mid)) {
                        break;
                    }
                }
            }
            // the larger part waits on the stack, the smaller is done next
            if higuy - lo >= hi - loguy {
                if lo < higuy {
                    stack.push((lo, higuy));
                }
                if loguy < hi {
                    lo = loguy;
                    continue;
                }
            } else {
                if loguy < hi {
                    stack.push((loguy, hi));
                }
                if lo < higuy {
                    hi = higuy;
                    continue;
                }
            }
        }
        match stack.pop() {
            Some((l, h)) => {
                lo = l;
                hi = h;
            }
            None => return,
        }
    }
}

/// Everything in `dir` that matches the masks and the attribute filter, `.` and `..` included (a bare
/// listing leaves them out when printing, but they still count as "something was found").
fn collect(dir: &str, masks: &[String], o: &Opts) -> Vec<Entry> {
    let mut v: Vec<Entry> = Vec::new();
    for m in masks {
        let Ok(it) = Find::new(&format!("{dir}{m}")) else { continue };
        for e in it {
            if e.attr & o.filter.0 != o.filter.0 || e.attr & o.filter.1 != 0 {
                continue;
            }
            v.push(e);
        }
    }
    if !o.order.is_empty() {
        crt_qsort(&mut v, &|a, b| compare(a, b, o));
    }
    v
}

/// Where a junction or symbolic link points: (reparse tag, target).
pub fn reparse_target(path: &str) -> Option<(u32, String)> {
    unsafe {
        let h = CreateFileW(
            w(path).as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut buf = vec![0u8; 16 * 1024];
        let mut n = 0u32;
        let ok = DeviceIoControl(h, 0x0009_00A8, null(), 0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n, null_mut());
        CloseHandle(h);
        let n = n as usize;
        if ok == 0 || n < 20 {
            return None;
        }
        let tag = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        let base = match tag {
            0xA000_0003 => 16,
            0xA000_000C => 20,
            _ => return None,
        };
        let at = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]) as usize;
        let text = |off: usize, len: usize| -> String {
            let s = base + off;
            if s + len > n {
                return String::new();
            }
            let units: Vec<u16> = buf[s..s + len].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            String::from_utf16_lossy(&units)
        };
        let mut t = text(at(12), at(14));
        if t.is_empty() {
            t = text(at(8), at(10));
            if let Some(r) = t.strip_prefix("\\??\\") {
                t = r.to_string();
            }
        }
        Some((tag, t))
    }
}

/// `DOMAIN\user` owning a file, or `...` when it cannot be read.
fn owner(path: &str) -> String {
    type GetFileSecurityW = unsafe extern "system" fn(*const u16, u32, *mut u8, u32, *mut u32) -> BOOL;
    type GetOwner = unsafe extern "system" fn(*const u8, *mut *mut c_void, *mut BOOL) -> BOOL;
    type LookupSid = unsafe extern "system" fn(*const u16, *mut c_void, *mut u16, *mut u32, *mut u16, *mut u32, *mut u32) -> BOOL;
    static FNS: OnceLock<[usize; 3]> = OnceLock::new();
    let f = FNS.get_or_init(|| {
        [
            lazy_fn("advapi32.dll", b"GetFileSecurityW\0") as usize,
            lazy_fn("advapi32.dll", b"GetSecurityDescriptorOwner\0") as usize,
            lazy_fn("advapi32.dll", b"LookupAccountSidW\0") as usize,
        ]
    });
    let unknown = || "...".to_string();
    if f.contains(&0) {
        return unknown();
    }
    unsafe {
        let get: GetFileSecurityW = std::mem::transmute(f[0]);
        let get_owner: GetOwner = std::mem::transmute(f[1]);
        let lookup: LookupSid = std::mem::transmute(f[2]);
        let mut sd = vec![0u8; 1024];
        let mut need = 0u32;
        if get(w(path).as_ptr(), 1, sd.as_mut_ptr(), sd.len() as u32, &mut need) == 0 {
            return unknown();
        }
        let mut sid: *mut c_void = null_mut();
        let mut defaulted = 0;
        if get_owner(sd.as_ptr(), &mut sid, &mut defaulted) == 0 || sid.is_null() {
            return unknown();
        }
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut nn, mut dn, mut kind) = (256u32, 256u32, 0u32);
        if lookup(null(), sid, name.as_mut_ptr(), &mut nn, domain.as_mut_ptr(), &mut dn, &mut kind) == 0 {
            return unknown();
        }
        format!("{}\\{}", from_w(&domain), from_w(&name))
    }
}

/// Alternate data streams of a file: (size, ":name:$DATA").
fn streams(path: &str) -> Vec<(i64, String)> {
    let mut v = Vec::new();
    unsafe {
        let mut d: WIN32_FIND_STREAM_DATA = std::mem::zeroed();
        let h = FindFirstStreamW(w(path).as_ptr(), 0, &mut d as *mut _ as *mut c_void, 0);
        if h == INVALID_HANDLE_VALUE {
            return v;
        }
        loop {
            let name = from_w(&d.cStreamName);
            if name != "::$DATA" {
                v.push((d.StreamSize, name));
            }
            if FindNextStreamW(h, &mut d as *mut _ as *mut c_void) == 0 {
                break;
            }
        }
        FindClose(h);
    }
    v
}

fn shown(name: &str, o: &Opts) -> String {
    if o.lower {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

fn number(n: u64, o: &Opts) -> String {
    if o.separators {
        group(n)
    } else {
        n.to_string()
    }
}

fn long_line(e: &Entry, dir: &str, o: &Opts, out: &mut String, palette: crate::terminal::Palette) {
    let t = wall_time(stamp(e, o.time));
    if o.legacy && !o.short {
        let name = shown(if e.short.is_empty() { &e.name } else { &e.short }, o);
        let (base, ext) = if e.is_dots() { (name.as_str(), "") } else { name.rsplit_once('.').unwrap_or((&name, "")) };
        let size = if e.is_dir() { format!("  {:<17}", "<DIR>") } else { format!("{:>19}", number(e.size, o)) };
        out.push_str(&format!("{base:<8} {ext:<3}{size} {}  {}\r\n", date_string(&t), time_hm(&t)));
        return;
    }
    let date = date_string(&t);
    let time = time_hm(&t);
    out.push_str(palette.muted);
    out.push_str(&date);
    out.push_str("  ");
    out.push_str(&time);
    out.push_str(palette.off);
    let path = format!("{dir}{}", e.name);
    let link = if e.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !e.is_dots() { reparse_target(&path) } else { None };
    let tag = match (&link, e.is_dir()) {
        (Some((0xA000_0003, _)), _) => "<JUNCTION>",
        (Some(_), true) => "<SYMLINKD>",
        (Some(_), false) => "<SYMLINK>",
        (None, true) => "<DIR>",
        (None, false) => "",
    };
    out.push_str(palette.accent);
    if tag.is_empty() {
        out.push_str(&format!(" {:>17} ", number(e.size, o)));
    } else {
        out.push_str(&format!("    {tag:<14} "));
    }
    out.push_str(palette.off);
    if o.short {
        out.push_str(&format!("{:<12} ", e.short));
    }
    if o.owner {
        out.push_str(&format!("{:<23.23}", owner(&path)));
    }
    if e.is_dir() {
        out.push_str(palette.bold);
    }
    out.push_str(&shown(&e.name, o));
    if e.is_dir() {
        out.push_str(palette.off);
    }
    if let Some((_, target)) = link {
        out.push_str(&format!(" [{target}]"));
    }
    out.push_str("\r\n");
    if o.streams && !e.is_dir() {
        // Match the size column even when the local time includes AM or PM.
        let width = date.encode_utf16().count() + 2 + time.encode_utf16().count() + 18;
        for (size, name) in streams(&path) {
            out.push_str(&format!("{:>width$} {}{}\r\n", number(size.max(0) as u64, o), shown(&e.name, o), name));
        }
    }
}

fn wide_lines(entries: &[Entry], o: &Opts, out: &mut String) {
    let names: Vec<String> =
        entries.iter().map(|e| if e.is_dir() { format!("[{}]", shown(&e.name, o)) } else { shown(&e.name, o) }).collect();
    // the brackets around a folder's name are not counted, so its column can come out only one blank wide
    let longest = entries.iter().map(|e| e.name.chars().count()).max().unwrap_or(0);
    let col = longest + 3;
    let cols = io::console_width() / col;
    let n = names.len();
    // the name in the last column there is room for is not padded
    let cell = |column: usize, name: &str| if column + 1 >= cols { name.to_string() } else { format!("{name:<col$}") };
    if o.by_column {
        // /D: down the columns. cmd works the row count out as n/cols + 1, so a listing that would
        // exactly fill one row is spread over two.
        let rows = n.checked_div(cols).map_or(n, |full| full + 1);
        for r in 0..rows {
            for (column, name) in names.iter().skip(r).step_by(rows).enumerate() {
                out.push_str(&cell(column, name));
            }
            out.push_str("\r\n");
        }
        return;
    }
    let cols = cols.max(1);
    for (i, name) in names.iter().enumerate() {
        out.push_str(&cell(i % cols, name));
        if (i + 1) % cols == 0 {
            out.push_str("\r\n");
        }
    }
    if !n.is_multiple_of(cols) {
        out.push_str("\r\n");
    }
}

/// One directory's entries, in whichever layout was asked for.
fn list(entries: &[Entry], dir: &str, o: &Opts, out: &mut Out, t: &mut Totals) {
    let mut text = String::with_capacity(entries.len() * 64);
    if o.bare {
        for e in entries.iter().filter(|e| !e.is_dots()) {
            if o.recurse {
                text.push_str(&shown(&format!("{dir}{}", e.name), o));
            } else {
                text.push_str(&shown(&e.name, o));
            }
            text.push_str("\r\n");
        }
    } else if o.wide {
        wide_lines(entries, o, &mut text);
    } else {
        for e in entries {
            long_line(e, dir, o, &mut text, out.palette);
            if text.len() > 16 * 1024 {
                out.put(&text);
                text.clear();
            }
        }
    }
    out.put(&text);
    for e in entries {
        if e.is_dir() {
            t.dirs += 1;
        } else {
            t.files += 1;
            t.bytes += e.size;
        }
    }
}

fn files_line(t: &Totals, o: &Opts) -> String {
    format!("{:>16} File(s) {:>14} bytes\r\n", t.files, number(t.bytes, o))
}

fn dirs_line(t: &Totals, dir: &str, o: &Opts) -> String {
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(w(dir).as_ptr(), &mut free, null_mut(), null_mut()) };
    format!("{:>16} Dir(s)  {:>14} bytes free\r\n", t.dirs, number(free, o))
}

fn heading(dir: &str) -> String {
    let d = if dir.len() > 3 { dir.trim_end_matches('\\') } else { dir };
    format!("\r\n Directory of {d}\r\n\r\n")
}

/// What `masks` match in one folder, under its headings. Returns whether anything did.
fn section(dir: &str, masks: &[String], o: &Opts, out: &mut Out, t: &mut Totals) -> bool {
    // in order of the disk every name asked for has a heading of its own; sorted or in columns the
    // headings come first and the names together. /S leaves out the headings with nothing to show.
    let together = !o.order.is_empty() || o.wide;
    let mut found = false;
    for part in masks.chunks(if together { masks.len() } else { 1 }) {
        let entries = collect(dir, part, o);
        let headings = if o.recurse { !entries.is_empty() as usize } else { part.len() };
        if !o.bare {
            out.put(&heading(dir).repeat(headings));
        }
        if !entries.is_empty() {
            found = true;
            list(&entries, dir, o, out, t);
        }
    }
    found
}

/// `/S`: this folder, then every folder below it. Returns whether anything matched anywhere.
fn walk(dir: &str, masks: &[String], o: &Opts, out: &mut Out, total: &mut Totals) -> bool {
    if CTRL_C.load(Ordering::SeqCst) {
        return true;
    }
    let mut here = Totals::default();
    let mut found = section(dir, masks, o, out, &mut here);
    if found {
        if !o.bare {
            out.put(&files_line(&here, o));
        }
        total.files += here.files;
        total.dirs += here.dirs;
        total.bytes += here.bytes;
    }
    let subs: Vec<String> = match Find::new(&format!("{dir}*")) {
        Ok(it) => it.filter(|e| e.is_dir() && !e.is_dots() && e.attr & o.filter.1 & HIDDEN == 0).map(|e| e.name).collect(),
        Err(_) => Vec::new(),
    };
    for s in subs {
        found |= walk(&format!("{dir}{s}\\"), masks, o, out, total);
    }
    found
}

/// An operand as (folder with a trailing backslash, file mask).
fn target(op: &str) -> (String, String) {
    let slash = |mut d: String| {
        if !d.ends_with('\\') {
            d.push('\\');
        }
        d
    };
    if !op.contains(['*', '?']) && (op.ends_with(['\\', '/', ':']) || is_dir(op)) {
        return (slash(full_path(op)), "*".to_string());
    }
    let (dir, name) = split_dir(op);
    (slash(full_path(if dir.is_empty() { "." } else { &dir })), name)
}

const VALID: &str = "abcdlnopqrstwx4-?";

pub fn dir(sh: &mut Shell, args: &str) -> i32 {
    let mut o = Opts {
        bare: false,
        wide: false,
        by_column: false,
        lower: false,
        recurse: false,
        short: false,
        legacy: false,
        owner: false,
        streams: false,
        separators: true,
        page: false,
        filter: (0, HIDDEN),
        order: Vec::new(),
        time: 'w',
    };
    let mut operands = Vec::new();
    if let Some(defaults) = get_env("DIRCMD") {
        let d = parse_args(sh, &defaults, VALID);
        // a switch that is not valid ends the defaults; the ones before it count
        if let Some(message) = d.switches.iter().find_map(|s| apply(&mut o, s).err()) {
            errln(&format!("{message}\r\n(Error occurred in environment variable)"));
        }
        operands = d.operands;
    }
    let mut a = parse_args(sh, args, VALID);
    for s in &a.switches {
        if let Err(message) = apply(&mut o, s) {
            errln(&message);
            return 1;
        }
    }
    // operands in the same folder are listed together, but only when they are next to each other
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    operands.append(&mut a.operands);
    if operands.is_empty() {
        operands.push(".".to_string());
    }
    for op in &operands {
        let (dir, mask) = target(op);
        // a folder that is not there stops the whole command before anything is printed
        let probe = if dir.len() > 3 { dir.trim_end_matches('\\') } else { dir.as_str() };
        if !attrs(probe).is_some_and(|x| x & FILE_ATTRIBUTE_DIRECTORY != 0) {
            let code = last_error();
            errln(&error_text(if code == ERROR_PATH_NOT_FOUND { code } else { ERROR_FILE_NOT_FOUND }));
            return 1;
        }
        match groups.last_mut().filter(|g| g.0.eq_ignore_ascii_case(&dir)) {
            Some(g) => g.1.push(mask),
            None => groups.push((dir, vec![mask])),
        }
    }
    let mut out = Out::new(o.page, sh.fancy && sh.interactive && sh.batch.is_empty() && !o.bare);
    let mut ret = 0;
    let mut volume_shown = String::new();
    // the last lines close the whole command: they come once, and count the last folder asked for
    let mut closing: Option<(Totals, &str)> = None;
    for (dir, masks) in &groups {
        let root: String = if dir.starts_with("\\\\") { dir.clone() } else { dir.chars().take(3).collect() };
        if !o.bare && !root.eq_ignore_ascii_case(&volume_shown) {
            match volume_lines(&root) {
                Some(v) => out.put(&v),
                None => {
                    out.flush();
                    errln(&error_text(last_error()));
                    ret = 1;
                    closing = None;
                    continue;
                }
            }
            volume_shown = root;
        }
        let mut total = Totals::default();
        closing = None;
        let found = if o.recurse { walk(dir, masks, &o, &mut out, &mut total) } else { section(dir, masks, &o, &mut out, &mut total) };
        if !found {
            out.flush();
            errln("File Not Found");
            ret = 1;
            continue;
        }
        ret = 0;
        if !o.bare {
            if !o.recurse {
                out.put(&files_line(&total, &o));
            }
            closing = Some((total, dir));
        }
    }
    if let Some((total, dir)) = closing {
        if o.recurse {
            out.put("\r\n     Total Files Listed:\r\n");
            out.put(&files_line(&total, &o));
        }
        out.put(&dirs_line(&total, dir, &o));
    }
    out.flush();
    if out.failed {
        255
    } else {
        ret
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Orders measured from cmd.exe: names in directory order, sorted on a key that ties.
    #[test]
    fn qsort_matches_the_c_runtime() {
        // dir /og: `.` `..` a.txt "b file.txt" sub t.bat  ->  .. sub . "b file.txt" t.bat a.txt
        let mut v = vec![(".", 0), ("..", 0), ("a.txt", 1), ("b file.txt", 1), ("sub", 0), ("t.bat", 1)];
        crt_qsort(&mut v, &|a, b| a.1.cmp(&b.1));
        assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), ["..", "sub", ".", "b file.txt", "t.bat", "a.txt"]);
        // dir /o-g over 24 entries: files first, then the two dot folders
        let names = [
            ".", "..", "aa", "bbbb", "cc", "dddddd", "e", "ff", "ggg", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t.bat",
            "t", "u",
        ];
        let mut v: Vec<(&str, i32)> = names.iter().map(|n| (*n, if n.starts_with('.') { 1 } else { 0 })).collect();
        crt_qsort(&mut v, &|a, b| a.1.cmp(&b.1));
        let got: Vec<&str> = v.iter().map(|x| x.0).collect();
        assert_eq!(
            got,
            [
                "k", "t", "aa", "bbbb", "cc", "dddddd", "e", "ff", "ggg", "h", "i", "j", "u", "l", "m", "n", "o", "p", "q", "r", "s",
                "t.bat", ".", ".."
            ]
        );
        // dir /oe over the same folder: t.bat first, and aa and j change places
        let mut v: Vec<(&str, i32)> = names
            .iter()
            .map(|n| {
                (
                    *n,
                    if n.starts_with('.') {
                        0
                    } else if *n == "t.bat" {
                        1
                    } else {
                        2
                    },
                )
            })
            .collect();
        crt_qsort(&mut v, &|a, b| a.1.cmp(&b.1));
        let got: Vec<&str> = v.iter().map(|x| x.0).filter(|n| !n.starts_with('.')).collect();
        assert_eq!(
            got,
            ["t.bat", "bbbb", "cc", "dddddd", "e", "ff", "ggg", "h", "i", "aa", "k", "l", "m", "n", "o", "p", "q", "r", "s", "j", "t", "u"]
        );
    }
}
