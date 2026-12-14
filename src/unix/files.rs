//! The file commands: ls, cp, mv, rm, mkdir, touch, ln, stat, du, df, find, file, chmod and the path helpers.

use super::regex::Regex;
use super::*;
use crate::builtin::dir::reparse_target;
use crate::terminal::{self, Grid, Palette};
use std::cmp::Ordering;
use std::ffi::c_void;

/// Account names for security identifiers, each looked up once.
pub struct Accounts {
    known: Vec<(Vec<u8>, String)>,
    lookup: *const c_void,
    security: *const c_void,
}

impl Accounts {
    pub fn new() -> Accounts {
        Accounts {
            known: Vec::new(),
            lookup: lazy_fn("advapi32.dll", b"LookupAccountSidW\0"),
            security: lazy_fn("advapi32.dll", b"GetSecurityInfo\0"),
        }
    }

    /// The name for a SID, with blanks as underscores so that columns stay columns; its last number
    /// when nothing here knows a name for it.
    pub fn name(&mut self, sid: *const c_void) -> String {
        type Lookup = unsafe extern "system" fn(*const u16, *const c_void, *mut u16, *mut u32, *mut u16, *mut u32, *mut u32) -> BOOL;
        if sid.is_null() {
            return "?".to_string();
        }
        // a SID is two bytes, a six-byte authority, and then as many 32-bit numbers as the second byte says
        let bytes = unsafe {
            let count = *(sid as *const u8).add(1) as usize;
            std::slice::from_raw_parts(sid as *const u8, 8 + 4 * count).to_vec()
        };
        if let Some((_, n)) = self.known.iter().find(|(b, _)| *b == bytes) {
            return n.clone();
        }
        let mut text = String::new();
        if !self.lookup.is_null() {
            let lookup: Lookup = unsafe { std::mem::transmute(self.lookup) };
            let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
            let (mut n, mut d, mut kind) = (256u32, 256u32, 0u32);
            if unsafe { lookup(null(), sid, name.as_mut_ptr(), &mut n, domain.as_mut_ptr(), &mut d, &mut kind) } != 0 {
                text = from_w(&name).replace(' ', "_");
            }
        }
        if text.is_empty() {
            let at = bytes.len().saturating_sub(4);
            text = bytes.get(at..).and_then(|b| b.try_into().ok()).map_or("?".to_string(), |b: [u8; 4]| u32::from_le_bytes(b).to_string());
        }
        self.known.push((bytes, text.clone()));
        text
    }
}

/// What a directory listing does not say about a file.
pub struct Info {
    pub links: u32,
    pub index: u64,
    pub owner: String,
    pub group: String,
    pub change: u64,
}

pub fn info(path: &str, accounts: &mut Accounts) -> Info {
    type GetSecurityInfo = unsafe extern "system" fn(
        HANDLE,
        u32,
        u32,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut isize,
    ) -> u32;
    let mut i = Info { links: 1, index: 0, owner: "?".to_string(), group: "?".to_string(), change: 0 };
    unsafe {
        let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT;
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        // READ_CONTROL, for the owner; a file that refuses that still tells how many links it has
        let mut h = CreateFileW(w(path).as_ptr(), 0x0002_0000, share, null(), OPEN_EXISTING, flags, 0);
        let readable = h != INVALID_HANDLE_VALUE;
        if !readable {
            h = CreateFileW(w(path).as_ptr(), 0, share, null(), OPEN_EXISTING, flags, 0);
        }
        if h == INVALID_HANDLE_VALUE {
            return i;
        }
        let mut b = BY_HANDLE_FILE_INFORMATION::default();
        if GetFileInformationByHandle(h, &mut b) != 0 {
            i.links = b.nNumberOfLinks;
            i.index = (b.nFileIndexHigh as u64) << 32 | b.nFileIndexLow as u64;
        }
        let mut basic = FILE_BASIC_INFO::default();
        if GetFileInformationByHandleEx(h, 0, &mut basic as *mut _ as *mut c_void, std::mem::size_of::<FILE_BASIC_INFO>() as u32) != 0 {
            i.change = basic.ChangeTime as u64;
        }
        if readable && !accounts.security.is_null() {
            let get: GetSecurityInfo = std::mem::transmute(accounts.security);
            let (mut owner, mut group, mut descriptor) = (null_mut(), null_mut(), 0isize);
            // a file object, its owner and its group
            if get(h, 1, 3, &mut owner, &mut group, null_mut(), null_mut(), &mut descriptor) == 0 {
                i.owner = accounts.name(owner);
                i.group = accounts.name(group);
                LocalFree(descriptor);
            }
        }
        CloseHandle(h);
    }
    i
}

fn is_exe(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".exe", ".com", ".bat", ".cmd", ".ps1", ".msi"].iter().any(|e| l.ends_with(e))
}

/// The Unix view of a Windows file: its kind letter and permission bits. A read-only file has no write
/// bit, programs and scripts have the execute bits, and nobody but the owner may write.
fn mode(attr: u32, name: &str, link: bool) -> (char, u32) {
    if link {
        ('l', 0o777)
    } else if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
        ('d', 0o755)
    } else {
        ('-', 0o444 | if attr & FILE_ATTRIBUTE_READONLY != 0 { 0 } else { 0o200 } | if is_exe(name) { 0o111 } else { 0 })
    }
}

fn mode_text(kind: char, bits: u32) -> String {
    let mut s = String::from(kind);
    for shift in [6, 3, 0] {
        let b = bits >> shift & 7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

struct Item {
    name: String,
    path: String,
    e: Entry,
    link: Option<String>,
    info: Option<Info>,
}

struct Ls {
    long: bool,
    all: bool,
    almost: bool,
    human: bool,
    by_time: bool,
    by_size: bool,
    by_ext: bool,
    unsorted: bool,
    reverse: bool,
    recursive: bool,
    one: bool,
    columns: bool,
    dir_only: bool,
    classify: bool,
    slash: bool,
    dirs_first: bool,
    no_owner: bool,
    no_group: bool,
    colour: bool,
    /// what LS_COLORS asks for: (di, ln, ex, fi or *.ext in small letters, the colour code)
    palette: Vec<(String, String)>,
    width: usize,
    now: u64,
    accounts: Accounts,
    out: Out,
    r: i32,
    started: bool,
}

impl Ls {
    fn item(&mut self, name: String, path: String, e: Entry) -> Item {
        let link = if e.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !e.is_dots() { reparse_target(&path).map(|t| t.1) } else { None };
        let info = self.long.then(|| info(&path, &mut self.accounts));
        Item { name, path, e, link, info }
    }

    /// The name as it is printed, and how many columns that takes.
    fn shown(&self, it: &Item) -> (String, usize) {
        let dir = it.e.is_dir();
        let mark = if dir && (self.classify || self.slash) {
            "/"
        } else if self.classify && it.link.is_some() && !self.long {
            "@"
        } else if self.classify && !dir && it.link.is_none() && is_exe(&it.name) {
            "*"
        } else {
            ""
        };
        let width = terminal::width(&it.name) + mark.len();
        if !self.colour {
            return (format!("{}{mark}", it.name), width);
        }
        let lower = it.name.to_ascii_lowercase();
        let ends = |list: &[&str]| list.iter().any(|e| lower.ends_with(e));
        // LS_COLORS, as on Linux: *.ext for a kind of file, di ln ex for folders, links and programs
        let mine = |key: &str| self.palette.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let by_name = self
            .palette
            .iter()
            .filter(|(k, _)| k.starts_with('*') && lower.ends_with(&k[1..]))
            .max_by_key(|(k, _)| k.len())
            .map(|(_, v)| v.as_str());
        let chosen = if it.link.is_some() {
            mine("ln")
        } else if dir {
            mine("di")
        } else {
            by_name.or(if is_exe(&it.name) { mine("ex") } else { mine("fi") })
        };
        let code = if let Some(code) = chosen {
            code
        } else if it.link.is_some() {
            "01;36"
        } else if dir {
            "01;34"
        } else if is_exe(&it.name) {
            "01;32"
        } else if ends(&[".zip", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".7z", ".rar", ".zst", ".cab", ".jar", ".deb", ".rpm"]) {
            "01;31"
        } else if ends(&[
            ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".webp", ".svg", ".ico", ".tif", ".tiff", ".mp4", ".mkv", ".mov", ".avi", ".webm",
        ]) {
            "01;35"
        } else if ends(&[".mp3", ".wav", ".flac", ".ogg", ".m4a", ".opus"]) {
            "00;36"
        } else {
            ""
        };
        if code.is_empty() {
            (format!("{}{mark}", it.name), width)
        } else {
            (format!("\x1b[{code}m{}\x1b[0m{mark}", it.name), width)
        }
    }

    fn sort(&self, items: &mut [Item]) {
        if !self.unsorted {
            // as the usual locales sort: capitals and a leading dot do not matter at first
            // (and a separator typed after a folder's name is not part of the name: sub\ before sub2\)
            let key = |it: &Item| it.name.trim_start_matches('.').trim_end_matches(['\\', '/']).to_lowercase();
            let ext = |it: &Item| it.name.rfind('.').filter(|&i| i > 0).map_or(String::new(), |i| it.name[i..].to_lowercase());
            items.sort_by(|a, b| {
                let first = if self.by_time {
                    b.e.mtime.cmp(&a.e.mtime)
                } else if self.by_size {
                    b.e.size.cmp(&a.e.size)
                } else if self.by_ext {
                    ext(a).cmp(&ext(b))
                } else {
                    Ordering::Equal
                };
                first.then_with(|| key(a).cmp(&key(b))).then_with(|| a.name.cmp(&b.name))
            });
            if self.reverse {
                items.reverse();
            }
        }
        if self.dirs_first {
            items.sort_by_key(|it| !it.e.is_dir());
        }
    }

    fn date(&self, mtime: u64) -> String {
        let st = local_time(mtime);
        let month = MONTHS[(st.wMonth.clamp(1, 12) - 1) as usize];
        // within the last six months the time of day is shown, otherwise the year
        const HALF_YEAR: u64 = 15_778_476 * 10_000_000;
        if mtime <= self.now + 36_000_000_000 && self.now.saturating_sub(mtime) < HALF_YEAR {
            format!("{month} {:>2} {:02}:{:02}", st.wDay, st.wHour, st.wMinute)
        } else {
            format!("{month} {:>2}  {}", st.wDay, st.wYear)
        }
    }

    fn show(&mut self, items: &mut [Item], total: bool) {
        self.sort(items);
        if self.long {
            if total {
                // in units of 1K, each file taking whole 4K clusters
                let blocks: u64 = items.iter().filter(|it| !it.e.is_dir()).map(|it| it.e.size.div_ceil(4096) * 4).sum();
                self.out.line(&format!("total {}", if self.human { human(blocks * 1024) } else { blocks.to_string() }));
            }
            let rows: Vec<[String; 6]> = items
                .iter()
                .map(|it| {
                    let (kind, bits) = mode(it.e.attr, &it.name, it.link.is_some());
                    let size = if self.human { human(it.e.size) } else { it.e.size.to_string() };
                    let i = it.info.as_ref();
                    [
                        mode_text(kind, bits),
                        i.map_or(1, |i| i.links).to_string(),
                        i.map_or("?", |i| &i.owner).to_string(),
                        i.map_or("?", |i| &i.group).to_string(),
                        size,
                        self.date(it.e.mtime),
                    ]
                })
                .collect();
            let wide = |k: usize| rows.iter().map(|r| terminal::width(&r[k])).max().unwrap_or(0);
            let (w1, w2, w3, w4) = (wide(1), wide(2), wide(3), wide(4));
            let pal = Palette::new(self.colour && self.out.console);
            let base = 10 + 1 + w1 + 1 + if self.no_owner { 0 } else { w2 + 1 } + if self.no_group { 0 } else { w3 + 1 } + w4 + 1 + 12 + 1;
            let compact =
                self.out.console && terminal::styled() && items.iter().any(|it| base + terminal::width(&it.name) + 1 >= self.width);
            for (it, r) in items.iter().zip(&rows) {
                let mut line = format!("{}{} {:>w1$} ", pal.muted, r[0], r[1]);
                if !self.no_owner {
                    line.push_str(&r[2]);
                    line.extend(std::iter::repeat_n(' ', w2 + 1 - terminal::width(&r[2])));
                }
                if !self.no_group {
                    line.push_str(&r[3]);
                    line.extend(std::iter::repeat_n(' ', w3 + 1 - terminal::width(&r[3])));
                }
                let name = self.shown(it).0;
                if compact {
                    let mut heading = format!("{}{:>w4$}{}  {name}", pal.accent, r[4], pal.off);
                    if let Some(target) = &it.link {
                        heading.push_str(&format!(" -> {}", terminal::safe(target)));
                    }
                    self.out.line(&heading);
                    if base.saturating_sub(w4 + 2) >= self.width {
                        self.out.line(&format!("{}{}", line.trim_end(), pal.off));
                        line = format!("{}  ", pal.muted);
                    }
                    self.out.line(&format!("{line}{}{}", r[5], pal.off));
                    continue;
                }
                line.push_str(&format!("{}{:>w4$}{} {}{} {name}", pal.accent, r[4], pal.muted, r[5], pal.off));
                if let Some(target) = &it.link {
                    line.push_str(&format!(" -> {target}"));
                }
                self.out.line(&line);
            }
        } else if self.one || !(self.out.console || self.columns) {
            for it in items.iter() {
                let text = self.shown(it).0;
                self.out.line(&text);
            }
        } else {
            let cells: Vec<(String, usize)> = items.iter().map(|it| self.shown(it)).collect();
            for line in columns(&cells, self.width) {
                self.out.line(&line);
            }
        }
        self.started = true;
    }

    fn dir(&mut self, dir: &str) {
        let entries: Vec<Entry> = match Find::new(&join(dir, "*")) {
            Ok(it) => it.collect(),
            Err(ERROR_FILE_NOT_FOUND) => Vec::new(),
            Err(code) => {
                self.out.fail("ls", &format!("cannot open directory '{dir}': {}", os_error(code)));
                self.r = 2;
                return;
            }
        };
        let mut items = Vec::new();
        for e in entries {
            let hidden = e.name.starts_with('.') || e.attr & FILE_ATTRIBUTE_HIDDEN != 0;
            if if e.is_dots() { !self.all } else { hidden && !(self.all || self.almost) } {
                continue;
            }
            let path = join(dir, &e.name);
            items.push(self.item(e.name.clone(), path, e));
        }
        self.show(&mut items, true);
        if self.recursive {
            for it in items.iter().filter(|it| it.e.is_dir() && !it.e.is_dots() && it.link.is_none()) {
                if self.out.stop() {
                    return;
                }
                self.out.line(&format!("\r\n{}:", it.path));
                self.dir(&it.path);
            }
        }
    }
}

/// Names in columns, filled downwards, each column as wide as its longest name.
fn columns(cells: &[(String, usize)], width: usize) -> Vec<String> {
    let n = cells.len();
    if n == 0 {
        return Vec::new();
    }
    let mut cols = n.min((width / 3).max(1));
    loop {
        let rows = n.div_ceil(cols);
        let used = n.div_ceil(rows);
        let widths: Vec<usize> =
            (0..used).map(|c| cells[c * rows..((c + 1) * rows).min(n)].iter().map(|x| x.1).max().unwrap_or(0) + 2).collect();
        if cols == 1 || widths.iter().sum::<usize>() - 2 < width {
            return (0..rows)
                .map(|r| {
                    let mut line = String::new();
                    for (c, w) in widths.iter().enumerate() {
                        let Some((text, len)) = cells.get(c * rows + r) else { break };
                        line.push_str(text);
                        if cells.get((c + 1) * rows + r).is_some() {
                            line.push_str(&" ".repeat(w - len));
                        }
                    }
                    line
                })
                .collect();
        }
        cols -= 1;
    }
}

pub fn ls(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["w", "width", "I", "ignore", "T", "tabsize", "time-style", "block-size"], Numbers::Flags);
    let out = Out::new();
    let colour = match o.val(&["color", "colour"]) {
        Some("always") => true,
        Some("never") => false,
        _ => out.colours(),
    };
    // ll and la are what Ubuntu's shell has them as: ls -alF and ls -A
    let ll = cmd == "ll";
    let mut l = Ls {
        long: ll || o.any(&["l", "g", "o", "n"]),
        all: ll || o.any(&["a", "all"]),
        almost: cmd == "la" || o.any(&["A", "almost-all"]),
        human: o.any(&["h", "human-readable"]),
        by_time: o.has("t"),
        by_size: o.has("S"),
        by_ext: o.has("X"),
        unsorted: o.any(&["U", "f"]),
        reverse: o.any(&["r", "reverse"]),
        recursive: o.any(&["R", "recursive"]),
        one: o.has("1"),
        columns: o.has("C"),
        dir_only: o.any(&["d", "directory"]),
        classify: ll || o.any(&["F", "classify"]),
        slash: o.has("p"),
        dirs_first: o.has("group-directories-first"),
        no_owner: o.has("g"),
        no_group: o.any(&["o", "G", "no-group"]),
        colour,
        palette: if colour { ls_colors(&get_env("LS_COLORS").unwrap_or_default()) } else { Vec::new() },
        width: o.num(&["w", "width"]).ok().flatten().unwrap_or_else(io::console_width),
        now: now_ft(),
        accounts: Accounts::new(),
        out,
        r: 0,
        started: false,
    };
    let mut paths = operands(&o.args);
    if paths.is_empty() {
        paths.push(".".to_string());
    }
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for p in &paths {
        match stat(p) {
            None => {
                l.out.fail(cmd, &format!("cannot access '{p}': No such file or directory"));
                l.r = 2;
            }
            Some(e) if e.is_dir() && !l.dir_only => dirs.push(p.clone()),
            Some(e) => files.push(l.item(p.clone(), p.clone(), e)),
        }
    }
    if !files.is_empty() {
        l.show(&mut files, false);
    }
    for d in &dirs {
        if paths.len() > 1 || l.recursive {
            let gap = if l.started { "\r\n" } else { "" };
            l.out.line(&format!("{gap}{d}:"));
        }
        l.dir(d);
        if l.out.stop() {
            break;
        }
    }
    l.r
}

pub fn pwd(_sh: &mut Shell, _cmd: &str, _tail: &str) -> i32 {
    Out::new().line(&cwd());
    0
}

fn same_file(a: &str, b: &str) -> bool {
    full_path(a).to_lowercase() == full_path(b).to_lowercase()
}

fn quoted_pair(from: &str, to: &str) -> String {
    format!("'{from}' -> '{to}'")
}

struct Copy<'a> {
    cmd: &'a str,
    recursive: bool,
    force: bool,
    no_clobber: bool,
    update: bool,
    verbose: bool,
    out: Out,
    r: i32,
}

impl Copy<'_> {
    fn file(&mut self, from: &str, to: &str, e: &Entry) {
        if let Some(old) = stat(to) {
            if same_file(from, to) {
                self.r = self.out.fail(self.cmd, &format!("'{from}' and '{to}' are the same file"));
                return;
            }
            if self.no_clobber || (self.update && old.mtime >= e.mtime) {
                return;
            }
            if old.is_dir() {
                self.r = self.out.fail(self.cmd, &format!("cannot overwrite directory '{to}' with non-directory"));
                return;
            }
        }
        let copy = || unsafe { CopyFileW(w(from).as_ptr(), w(to).as_ptr(), 0) } != 0;
        let mut ok = copy();
        if !ok && self.force && last_error() == ERROR_ACCESS_DENIED {
            // a read-only file in the way: -f replaces it
            if let Some(a) = attrs(to).filter(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
                unsafe { SetFileAttributesW(w(to).as_ptr(), a & !FILE_ATTRIBUTE_READONLY) };
                ok = copy();
            }
        }
        if !ok {
            let code = last_error();
            self.r = self.out.fail(self.cmd, &format!("cannot create regular file '{to}': {}", os_error(code)));
        } else if self.verbose {
            self.out.line(&quoted_pair(from, to));
        }
    }

    fn tree(&mut self, from: &str, to: &str) {
        if unsafe { CreateDirectoryW(w(to).as_ptr(), null()) } == 0 && !is_dir(to) {
            let code = last_error();
            self.r = self.out.fail(self.cmd, &format!("cannot create directory '{to}': {}", os_error(code)));
            return;
        }
        if self.verbose {
            self.out.line(&quoted_pair(from, to));
        }
        let entries = match list(from) {
            Ok(v) => v,
            Err(code) => {
                self.r = self.out.fail(self.cmd, &format!("cannot access '{from}': {}", os_error(code)));
                return;
            }
        };
        for e in entries {
            if interrupted() {
                return;
            }
            let (a, b) = (join(from, &e.name), join(to, &e.name));
            if !e.is_dir() {
                self.file(&a, &b, &e);
            } else if is_link(&a, e.attr) {
                self.r = self.out.fail(self.cmd, &format!("not copying '{a}': it is a link to a folder"));
            } else {
                self.tree(&a, &b);
            }
        }
    }

    fn one(&mut self, from: &str, dest: &str, into: bool) {
        let Some(e) = stat(from) else {
            self.r = self.out.fail(self.cmd, &format!("cannot stat '{from}': No such file or directory"));
            return;
        };
        let to = if into { join(dest, base_name(from)) } else { dest.to_string() };
        if !e.is_dir() {
            self.file(from, &to, &e);
        } else if !self.recursive {
            self.r = self.out.fail(self.cmd, &format!("-r not specified; omitting directory '{from}'"));
        } else {
            let (inner, outer) =
                (format!("{}\\", full_path(&to).to_lowercase()), format!("{}\\", full_path(from).to_lowercase().trim_end_matches('\\')));
            if inner.starts_with(&outer) {
                self.r = self.out.fail(self.cmd, &format!("cannot copy a directory, '{from}', into itself, '{to}'"));
            } else {
                self.tree(from, &to);
            }
        }
    }
}

/// The sources and the destination of cp and mv, or the complaint about them already made.
fn sources_and_target(cmd: &str, o: &Opts) -> Result<(Vec<String>, String, bool), i32> {
    let mut paths = operands(&o.args);
    let dest = match o.val(&["t", "target-directory"]) {
        Some(t) => to_windows(t),
        None if paths.len() >= 2 => paths.pop().unwrap_or_default(),
        None => {
            return Err(fail(
                cmd,
                &match paths.first() {
                    Some(p) => format!("missing destination file operand after '{p}'"),
                    None => "missing file operand".to_string(),
                },
            ));
        }
    };
    let into = is_dir(&dest);
    if paths.len() > 1 && !into {
        return Err(fail(cmd, &format!("target '{dest}' is not a directory")));
    }
    Ok((paths, dest, into))
}

pub fn cp(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["t", "target-directory"], Numbers::Flags);
    let (sources, dest, into) = match sources_and_target(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    sh.fs_touched = true;
    let mut c = Copy {
        cmd,
        recursive: o.any(&["r", "R", "a", "recursive", "archive"]),
        force: o.any(&["f", "force"]),
        no_clobber: o.any(&["n", "no-clobber"]),
        update: o.any(&["u", "update"]),
        verbose: o.any(&["v", "verbose"]),
        out: Out::new(),
        r: 0,
    };
    for s in &sources {
        c.one(s, &dest, into);
        if interrupted() {
            break;
        }
    }
    c.r
}

/// Delete a file. A read-only one goes only when forced, as its attribute says it should stay.
fn delete_file(path: &str, force: bool) -> Result<(), String> {
    let wide = w(path);
    if unsafe { DeleteFileW(wide.as_ptr()) } != 0 {
        return Ok(());
    }
    let code = last_error();
    if code == ERROR_ACCESS_DENIED {
        if let Some(a) = attrs(path).filter(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
            if !force {
                return Err("Permission denied (the file is read-only: -f removes it)".to_string());
            }
            unsafe { SetFileAttributesW(wide.as_ptr(), a & !FILE_ATTRIBUTE_READONLY) };
            if unsafe { DeleteFileW(wide.as_ptr()) } != 0 {
                return Ok(());
            }
            return Err(os_error(last_error()));
        }
    }
    Err(os_error(code))
}

fn remove_dir(path: &str) -> Result<(), String> {
    let wide = w(path);
    if unsafe { RemoveDirectoryW(wide.as_ptr()) } != 0 {
        return Ok(());
    }
    let code = last_error();
    if code == ERROR_ACCESS_DENIED {
        if let Some(a) = attrs(path).filter(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
            unsafe { SetFileAttributesW(wide.as_ptr(), a & !FILE_ATTRIBUTE_READONLY) };
            if unsafe { RemoveDirectoryW(wide.as_ptr()) } != 0 {
                return Ok(());
            }
            return Err(os_error(last_error()));
        }
    }
    Err(os_error(code))
}

/// Delete a folder and everything in it. A link to a folder is removed as the link it is: what it
/// points at is never entered.
fn remove_tree(path: &str, force: bool, cmd: &str, verbose: bool, out: &mut Out) -> bool {
    let mut ok = true;
    match list(path) {
        Ok(entries) => {
            for e in entries {
                if interrupted() {
                    return false;
                }
                let p = join(path, &e.name);
                let done = if e.is_dir() && !is_link(&p, e.attr) {
                    ok &= remove_tree(&p, force, cmd, verbose, out);
                    continue;
                } else if e.is_dir() {
                    remove_dir(&p)
                } else {
                    delete_file(&p, force)
                };
                match done {
                    Ok(()) if verbose => out.line(&format!("removed '{p}'")),
                    Ok(()) => {}
                    Err(why) => {
                        out.fail(cmd, &format!("cannot remove '{p}': {why}"));
                        ok = false;
                    }
                }
            }
        }
        Err(code) => {
            out.fail(cmd, &format!("cannot remove '{path}': {}", os_error(code)));
            return false;
        }
    }
    if !ok {
        return false;
    }
    match remove_dir(path) {
        Ok(()) => {
            if verbose {
                out.line(&format!("removed directory '{path}'"));
            }
            true
        }
        Err(why) => {
            out.fail(cmd, &format!("cannot remove '{path}': {why}"));
            false
        }
    }
}

/// `C:\` or `\\server\share`: the top of a volume.
fn is_root(path: &str) -> bool {
    let full = full_path(path);
    let t = full.trim_end_matches('\\');
    t.len() <= 2 || (t.starts_with("\\\\") && t[2..].split('\\').count() <= 2)
}

pub fn rm(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let (recursive, force, verbose) = (o.any(&["r", "R", "recursive"]), o.any(&["f", "force"]), o.any(&["v", "verbose"]));
    let (empty_dirs, ask) = (o.any(&["d", "dir"]), o.any(&["i", "I"]) && !force);
    let paths = operands(&o.args);
    if paths.is_empty() {
        return if force { 0 } else { fail(cmd, "missing operand") };
    }
    sh.fs_touched = true;
    let mut out = Out::new();
    let mut r = 0;
    for p in &paths {
        if interrupted() {
            break;
        }
        if matches!(base_name(p), "." | "..") {
            r = out.fail(cmd, &format!("refusing to remove '.' or '..' directory: skipping '{p}'"));
            continue;
        }
        let Some(a) = attrs(p) else {
            if !force {
                r = out.fail(cmd, &format!("cannot remove '{p}': No such file or directory"));
            }
            continue;
        };
        let dir = a & FILE_ATTRIBUTE_DIRECTORY != 0;
        let link = is_link(p, a);
        if dir && !link && recursive && is_root(p) {
            r = out.fail(cmd, &format!("it is dangerous to operate recursively on '{p}' (the top of a drive): refused"));
            continue;
        }
        if ask {
            out.flush();
            io::err(&format!("{cmd}: remove {} '{p}'? ", if dir { "directory" } else { "regular file" }));
            if !io::read_line().is_some_and(|a| a.trim_start().to_ascii_lowercase().starts_with('y')) {
                continue;
            }
        }
        let done = if dir && !link {
            if recursive {
                if !remove_tree(p, force, cmd, verbose, &mut out) {
                    r = 1;
                }
                continue;
            }
            if !empty_dirs {
                r = out.fail(cmd, &format!("cannot remove '{p}': Is a directory"));
                continue;
            }
            remove_dir(p)
        } else if dir {
            remove_dir(p)
        } else {
            delete_file(p, force)
        };
        match done {
            Ok(()) if verbose => out.line(&format!("removed '{p}'")),
            Ok(()) => {}
            Err(why) => r = out.fail(cmd, &format!("cannot remove '{p}': {why}")),
        }
    }
    r
}

pub fn mv(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["t", "target-directory"], Numbers::Flags);
    let (sources, dest, into) = match sources_and_target(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    sh.fs_touched = true;
    let (no_clobber, verbose) = (o.any(&["n", "no-clobber"]), o.any(&["v", "verbose"]));
    let mut out = Out::new();
    let mut r = 0;
    for from in &sources {
        let Some(e) = stat(from) else {
            r = out.fail(cmd, &format!("cannot stat '{from}': No such file or directory"));
            continue;
        };
        // renaming something to itself in other capitals is a rename, not a move into itself
        let to = if into && !same_file(from, &dest) { join(&dest, base_name(from)) } else { dest.clone() };
        if no_clobber && exists(&to) && !same_file(from, &to) {
            continue;
        }
        if e.is_dir()
            && format!("{}\\", full_path(&to).to_lowercase())
                .starts_with(&format!("{}\\", full_path(from).to_lowercase().trim_end_matches('\\')))
            && !same_file(from, &to)
        {
            r = out.fail(cmd, &format!("cannot move '{from}' to a subdirectory of itself, '{to}'"));
            continue;
        }
        let mut ok = unsafe { MoveFileExW(w(from).as_ptr(), w(&to).as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED) } != 0;
        let code = last_error();
        if !ok && e.is_dir() && !exists(&to) {
            // a folder cannot be moved to another drive in one step: copy it over, then remove it
            let mut c = Copy { cmd, recursive: true, force: true, no_clobber: false, update: false, verbose: false, out: Out::new(), r: 0 };
            c.tree(from, &to);
            ok = c.r == 0 && remove_tree(from, true, cmd, false, &mut out);
            if !ok {
                r = 1;
                continue;
            }
        }
        if !ok {
            r = out.fail(cmd, &format!("cannot move '{from}' to '{to}': {}", os_error(code)));
        } else if verbose {
            out.line(&format!("renamed {}", quoted_pair(from, &to)));
        }
    }
    r
}

pub fn mkdir(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["m", "mode"], Numbers::Flags);
    let (parents, verbose) = (o.any(&["p", "parents"]), o.any(&["v", "verbose"]));
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing operand");
    }
    sh.fs_touched = true;
    let mut out = Out::new();
    let mut r = 0;
    for p in &paths {
        let make = |path: &str, out: &mut Out| -> Result<(), u32> {
            if unsafe { CreateDirectoryW(w(path).as_ptr(), null()) } == 0 {
                return Err(last_error());
            }
            if verbose {
                out.line(&format!("{cmd}: created directory '{path}'"));
            }
            Ok(())
        };
        if parents {
            // each missing folder on the way, top down
            let trimmed = p.trim_end_matches('\\');
            let mut failed = None;
            for (i, _) in trimmed.match_indices('\\').chain([(trimmed.len(), "")]) {
                let part = &trimmed[..i];
                if part.is_empty() || part.ends_with(':') || is_dir(part) {
                    continue;
                }
                if let Err(code) = make(part, &mut out) {
                    failed = Some(code);
                    break;
                }
            }
            if let Some(code) = failed {
                r = out.fail(cmd, &format!("cannot create directory '{p}': {}", os_error(code)));
            }
        } else if let Err(code) = make(p, &mut out) {
            r = out.fail(cmd, &format!("cannot create directory '{p}': {}", os_error(code)));
        }
    }
    r
}

/// The time `touch -t` is given: [[CC]YY]MMDDhhmm[.ss], in local time.
fn stamp_time(text: &str) -> Option<u64> {
    let (main, secs) = text.split_once('.').unwrap_or((text, "00"));
    if !main.bytes().all(|b| b.is_ascii_digit()) || secs.len() != 2 || !secs.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = match main.len() {
        12 => main[..4].to_string(),
        // two digits: 69-99 are the 1900s, as POSIX has it
        10 => format!("{}{}", if &main[..2] >= "69" { "19" } else { "20" }, &main[..2]),
        8 => local_time(now_ft()).wYear.to_string(),
        _ => return None,
    };
    let rest = &main[main.len() - 8..];
    super::sys::when(&format!("{year}-{}-{} {}:{}:{secs}", &rest[..2], &rest[2..4], &rest[4..6], &rest[6..8]), false)
}

pub fn touch(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["r", "reference", "d", "date", "t"], Numbers::Flags);
    let stamp = if let Some(reference) = o.val(&["r", "reference"]) {
        match stat(&to_windows(reference)) {
            Some(e) => (e.atime, e.mtime),
            None => return fail(cmd, &format!("failed to get attributes of '{reference}': No such file or directory")),
        }
    } else if let Some(text) = o.val(&["d", "date"]) {
        // whatever date -d understands: 2024-05-01, "2 days ago", yesterday, @seconds
        match super::sys::when(text, false) {
            Some(t) => (t, t),
            None => return fail(cmd, &format!("invalid date format '{text}'")),
        }
    } else if let Some(text) = o.val(&["t"]) {
        match stamp_time(text) {
            Some(t) => (t, t),
            None => return fail(cmd, &format!("invalid date format '{text}'")),
        }
    } else {
        (now_ft(), now_ft())
    };
    let (access, modify) = (FILETIME::from_u64(stamp.0), FILETIME::from_u64(stamp.1));
    let only_access = o.has("a") && !o.has("m");
    let only_modify = o.has("m") && !o.has("a");
    let no_create = o.any(&["c", "no-create"]);
    sh.fs_touched = true;
    let mut r = 0;
    for p in operands(&o.args) {
        unsafe {
            // FILE_WRITE_ATTRIBUTES; backup semantics so that folders work too
            let h = CreateFileW(
                w(&p).as_ptr(),
                0x100,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                if no_create { OPEN_EXISTING } else { OPEN_ALWAYS },
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_BACKUP_SEMANTICS,
                0,
            );
            if h == INVALID_HANDLE_VALUE {
                let code = last_error();
                if !(no_create && matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)) {
                    r = fail(cmd, &format!("cannot touch '{p}': {}", os_error(code)));
                }
                continue;
            }
            let ok = SetFileTime(h, null(), if only_modify { null() } else { &access }, if only_access { null() } else { &modify });
            let code = last_error();
            CloseHandle(h);
            if ok == 0 {
                r = fail(cmd, &format!("setting times of '{p}': {}", os_error(code)));
            }
        }
    }
    r
}

pub fn ln(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let paths = operands(&o.args);
    let [target, link] = paths.as_slice() else {
        return fail(cmd, "usage: ln [-s] [-f] target link");
    };
    let link = if is_dir(link) && !o.any(&["T", "n", "no-dereference"]) { join(link, base_name(target)) } else { link.clone() };
    sh.fs_touched = true;
    if o.any(&["f", "force"]) {
        if let Some(a) = attrs(&link) {
            let gone = if a & FILE_ATTRIBUTE_DIRECTORY != 0 { remove_dir(&link) } else { delete_file(&link, true) };
            if let Err(why) = gone {
                return fail(cmd, &format!("cannot remove '{link}': {why}"));
            }
        }
    }
    let symbolic = o.any(&["s", "symbolic"]);
    let ok = if symbolic {
        // a relative target is relative to where the link is, as on Unix
        let from_link = if target.contains(':') || target.starts_with('\\') {
            target.clone()
        } else {
            join(link.rsplit_once('\\').map_or("", |x| x.0), target)
        };
        let dir = u32::from(is_dir(&from_link));
        let make = |flags: u32| unsafe { CreateSymbolicLinkW(w(&link).as_ptr(), w(target).as_ptr(), flags) } != 0;
        // 2: without being administrator, where Developer Mode allows it
        make(dir | 2) || (last_error() == ERROR_INVALID_PARAMETER && make(dir))
    } else {
        unsafe { CreateHardLinkW(w(&link).as_ptr(), w(target).as_ptr(), null_mut()) != 0 }
    };
    if !ok {
        let code = last_error();
        let why = if code == ERROR_PRIVILEGE_NOT_HELD {
            "Operation not permitted (symbolic links need Developer Mode or an administrator)".to_string()
        } else {
            os_error(code)
        };
        return fail(cmd, &format!("failed to create {} link '{link}' -> '{target}': {why}", if symbolic { "symbolic" } else { "hard" }));
    }
    if o.any(&["v", "verbose"]) {
        Out::new().line(&format!("'{link}' {} '{target}'", if symbolic { "->" } else { "=>" }));
    }
    0
}

pub fn stat_cmd(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["c", "format", "printf"], Numbers::Flags);
    let format = o.val(&["c", "format", "printf"]).map(super::text::unescape);
    let mut accounts = Accounts::new();
    let mut out = Out::new();
    let mut r = 0;
    for p in operands(&o.args) {
        let Some(e) = stat(&p) else {
            r = out.fail(cmd, &format!("cannot stat '{p}': No such file or directory"));
            continue;
        };
        let target = if e.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 { reparse_target(&p).map(|t| t.1) } else { None };
        let i = info(&p, &mut accounts);
        let (kind, bits) = mode(e.attr, &p, target.is_some());
        let kind_name = match kind {
            'l' => "symbolic link",
            'd' => "directory",
            _ if e.size == 0 => "regular empty file",
            _ => "regular file",
        };
        let blocks = e.size.div_ceil(4096) * 8;
        let change = if i.change != 0 { i.change } else { e.mtime };
        let Some(format) = &format else {
            let shown = match &target {
                Some(t) => format!("{p} -> {t}"),
                None => p.clone(),
            };
            if terminal::styled() {
                let pal = Palette::new(out.colours());
                out.line(&format!("\r\n  {}{}{}", pal.bold, terminal::safe(&shown), pal.off));
                let cols = terminal::columns();
                for (label, value) in [
                    ("Type", kind_name.to_string()),
                    ("Size", format!("{} bytes", e.size)),
                    ("Storage", format!("{blocks} blocks, 4096 byte I/O block")),
                    ("Inode", i.index.to_string()),
                    ("Links", i.links.to_string()),
                    ("Access", format!("{bits:04o}  {}", mode_text(kind, bits))),
                    ("Owner", format!("{}  /  {}", i.owner, i.group)),
                    ("Accessed", full_stamp(e.atime)),
                    ("Modified", full_stamp(e.mtime)),
                    ("Changed", full_stamp(change)),
                    ("Created", full_stamp(e.ctime)),
                ] {
                    let value = terminal::safe(&value);
                    if terminal::width(&value) + 12 > cols {
                        out.line(&format!("  {}{label}{}", pal.accent, pal.off));
                        out.line(&format!("    {value}"));
                    } else {
                        out.line(&format!("  {}{label:<10}{}{}", pal.accent, pal.off, value));
                    }
                }
                continue;
            }
            out.line(&format!("  File: {shown}"));
            out.line(&format!("  Size: {:<15} Blocks: {:<10} IO Block: 4096   {kind_name}", e.size, blocks));
            out.line(&format!(" Inode: {:<15} Links: {}", i.index, i.links));
            out.line(&format!("Access: ({bits:04o}/{})  Uid: {}   Gid: {}", mode_text(kind, bits), i.owner, i.group));
            out.line(&format!("Access: {}", full_stamp(e.atime)));
            out.line(&format!("Modify: {}", full_stamp(e.mtime)));
            out.line(&format!("Change: {}", full_stamp(change)));
            out.line(&format!(" Birth: {}", full_stamp(e.ctime)));
            continue;
        };
        let mut text = String::new();
        let mut chars = format.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => text.push_str(&p),
                Some('N') => text.push_str(&match &target {
                    Some(t) => format!("'{p}' -> '{t}'"),
                    None => format!("'{p}'"),
                }),
                Some('s') => text.push_str(&e.size.to_string()),
                Some('b') => text.push_str(&blocks.to_string()),
                Some('B') => text.push_str("512"),
                Some('F') => text.push_str(kind_name),
                Some('a') => text.push_str(&format!("{bits:o}")),
                Some('A') => text.push_str(&mode_text(kind, bits)),
                Some('U') => text.push_str(&i.owner),
                Some('G') => text.push_str(&i.group),
                Some('h') => text.push_str(&i.links.to_string()),
                Some('i') => text.push_str(&i.index.to_string()),
                Some('x') => text.push_str(&full_stamp(e.atime)),
                Some('y') => text.push_str(&full_stamp(e.mtime)),
                Some('z') => text.push_str(&full_stamp(change)),
                Some('w') => text.push_str(&full_stamp(e.ctime)),
                Some('X') => text.push_str(&unix_secs(e.atime).to_string()),
                Some('Y') => text.push_str(&unix_secs(e.mtime).to_string()),
                Some('Z') => text.push_str(&unix_secs(change).to_string()),
                Some('W') => text.push_str(&unix_secs(e.ctime).to_string()),
                Some('%') => text.push('%'),
                Some(other) => {
                    text.push('%');
                    text.push(other);
                }
                None => text.push('%'),
            }
        }
        if o.has("printf") {
            out.text(&text);
        } else {
            out.line(&text);
        }
    }
    r
}

struct Du<'a> {
    cmd: &'a str,
    all: bool,
    max_depth: usize,
    unit: u64,
    human: bool,
    /// the sizes of the files as they are, not the room they take on the disk
    apparent: bool,
    /// the size of a cluster on the drive being walked
    cluster: u64,
    theme: Option<Palette>,
    out: Out,
    r: i32,
}

/// How big the clusters of the drive a path is on are.
fn cluster_size(path: &str) -> u64 {
    let full = full_path(path);
    let root: String = if full.as_bytes().get(1) == Some(&b':') { format!("{}\\", &full[..2]) } else { full };
    let (mut sectors, mut bytes, mut free, mut all) = (0u32, 0u32, 0u32, 0u32);
    if unsafe { GetDiskFreeSpaceW(w(&root).as_ptr(), &mut sectors, &mut bytes, &mut free, &mut all) } == 0 || sectors == 0 || bytes == 0 {
        return 4096;
    }
    sectors as u64 * bytes as u64
}

impl Du<'_> {
    /// The room a file takes on the disk: whole clusters, and for a file that is compressed, sparse or
    /// kept in the cloud, what is really there.
    fn room(&self, path: &str, e: &Entry) -> u64 {
        if self.apparent {
            return e.size;
        }
        // 0x200 sparse, 0x800 compressed, 0x1000 offline, 0x40000 and 0x400000 recalled on access
        let on_disk = if e.attr & (0x200 | 0x800 | 0x1000 | 0x40000 | 0x400000) != 0 {
            let mut high = 0u32;
            let low = unsafe { GetCompressedFileSizeW(w(path).as_ptr(), &mut high) };
            if low == u32::MAX && last_error() != 0 {
                e.size
            } else {
                (high as u64) << 32 | low as u64
            }
        } else {
            e.size
        };
        on_disk.div_ceil(self.cluster) * self.cluster
    }

    fn show(&mut self, bytes: u64, path: &str) {
        let size = if self.human { human(bytes) } else { bytes.div_ceil(self.unit).to_string() };
        if let Some(p) = self.theme {
            self.out.line(&format!("  {}{:>11}{}  {}", p.accent, size, p.off, terminal::safe(path)));
        } else {
            self.out.line(&format!("{size}\t{path}"));
        }
    }

    /// The bytes of everything under a folder; links to folders are counted as nothing and not entered.
    fn walk(&mut self, dir: &str, depth: usize) -> u64 {
        let entries = match list(dir) {
            Ok(v) => v,
            Err(code) => {
                self.out.fail(self.cmd, &format!("cannot read directory '{dir}': {}", os_error(code)));
                self.r = 1;
                return 0;
            }
        };
        let mut total = 0;
        for e in entries {
            if self.out.stop() {
                break;
            }
            let p = join(dir, &e.name);
            if e.is_dir() {
                if !is_link(&p, e.attr) {
                    total += self.walk(&p, depth + 1);
                }
            } else {
                let room = self.room(&p, &e);
                total += room;
                if self.all && depth < self.max_depth {
                    self.show(room, &p);
                }
            }
        }
        if depth <= self.max_depth {
            self.show(total, dir);
        }
        total
    }
}

/// LS_COLORS taken apart: `di=01;34:*.rs=33` and so on. Only codes made of digits and `;` are kept.
fn ls_colors(text: &str) -> Vec<(String, String)> {
    text.split(':')
        .filter_map(|part| part.split_once('='))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == ';'))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
        .collect()
}

pub fn du(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["d", "max-depth", "B", "block-size"], Numbers::Flags);
    let depth = match o.num(&["d", "max-depth"]) {
        Ok(d) => d,
        Err(e) => return fail(cmd, &e),
    };
    let apparent = o.any(&["b", "bytes", "apparent-size"]);
    let unit = if o.any(&["b", "bytes"]) {
        1
    } else if o.has("m") {
        1 << 20
    } else {
        o.val(&["B", "block-size"]).and_then(size).unwrap_or(1024).max(1)
    };
    let mut d = Du {
        cmd,
        all: o.any(&["a", "all"]),
        max_depth: if o.any(&["s", "summarize"]) { 0 } else { depth.unwrap_or(usize::MAX) },
        unit,
        human: o.any(&["h", "human-readable"]),
        apparent,
        cluster: 4096,
        theme: terminal::styled().then(|| Palette::new(crate::dress::colour())),
        out: Out::new(),
        r: 0,
    };
    let mut paths = operands(&o.args);
    if paths.is_empty() {
        paths.push(".".to_string());
    }
    let mut grand = 0;
    for p in &paths {
        d.cluster = cluster_size(p);
        match stat(p) {
            None => d.r = d.out.fail(cmd, &format!("cannot access '{p}': No such file or directory")),
            Some(e) if e.is_dir() => grand += d.walk(p, 0),
            Some(e) => {
                let room = d.room(p, &e);
                grand += room;
                d.show(room, p);
            }
        }
    }
    if o.any(&["c", "total"]) {
        d.show(grand, "total");
    }
    d.r
}

pub fn df(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["B", "block-size"], Numbers::Flags);
    let (human_sizes, kinds) = (o.any(&["h", "human-readable"]), o.any(&["T", "print-type"]));
    let wanted: Vec<char> = operands(&o.args).iter().filter_map(|p| full_path(p).chars().next()).map(|c| c.to_ascii_uppercase()).collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let styled = terminal::styled();
    let mut head = vec!["Filesystem".to_string()];
    if kinds {
        head.push("Type".to_string());
    }
    head.extend(
        if human_sizes {
            ["Size", "Used", "Avail", "Use%", "Mounted on"]
        } else {
            ["1K-blocks", "Used", "Available", "Use%", "Mounted on"]
        }
        .map(str::to_string),
    );
    rows.push(head);
    let drives = unsafe { GetLogicalDrives() };
    for k in 0..26u8 {
        let letter = char::from(b'A' + k);
        if drives & (1 << k) == 0 || (!wanted.is_empty() && !wanted.contains(&letter)) {
            continue;
        }
        let root = w(&format!("{letter}:\\"));
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        // a drive with nothing in it (an empty card reader) has no size to show
        if unsafe { GetDriveTypeW(root.as_ptr()) } <= 1
            || unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) } == 0
        {
            continue;
        }
        let (mut label, mut fs) = ([0u16; 64], [0u16; 32]);
        unsafe { GetVolumeInformationW(root.as_ptr(), label.as_mut_ptr(), 64, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), 32) };
        let used = total - free;
        let show = |n: u64| if human_sizes { human(n) } else { (n / 1024).to_string() };
        let capacity = used as u128 + avail as u128;
        let percent = if capacity == 0 {
            "0%".to_owned()
        } else if styled {
            let tenths = (used as u128 * 1000 + capacity / 2) / capacity;
            if tenths == 1000 && avail > 0 {
                ">99.9%".to_owned()
            } else {
                format!("{}.{}%", tenths / 10, tenths % 10)
            }
        } else {
            format!("{}%", (used as u128 * 100).div_ceil(capacity))
        };
        let mut row = vec![format!("{letter}:")];
        if kinds {
            row.push(from_w(&fs).to_lowercase());
        }
        row.extend([show(total), show(used), show(avail), percent, format!("{letter}:\\")]);
        rows.push(row);
    }
    let mut out = Out::new();
    if styled {
        let labels: Vec<_> = rows[0].iter().map(String::as_str).collect();
        let k = usize::from(kinds);
        Grid {
            title: if human_sizes { "Disk usage" } else { "Disk usage (KiB)" },
            labels: &labels,
            numeric: &[k + 1, k + 2, k + 3, k + 4],
            accent: k + 3,
            usage: Some(k + 4),
        }
        .render(&mut out, &rows[1..]);
        return 0;
    }
    let columns = rows[0].len();
    let widths: Vec<usize> = (0..columns).map(|c| rows.iter().map(|r| r[c].len()).max().unwrap_or(0)).collect();
    for row in &rows {
        let mut line = String::new();
        for (c, cell) in row.iter().enumerate() {
            // names to the left, numbers to the right
            let text = if c == 0 || c + 1 == columns || (kinds && c == 1) {
                format!("{cell:<w$}", w = widths[c])
            } else {
                format!("{cell:>w$}", w = widths[c])
            };
            line.push_str(&text);
            line.push(' ');
        }
        out.line(line.trim_end());
    }
    0
}

#[derive(Clone, Copy)]
enum Cmp {
    Less,
    Equal,
    More,
}

impl Cmp {
    fn holds(self, value: i64, n: i64) -> bool {
        match self {
            Cmp::Less => value < n,
            Cmp::Equal => value == n,
            Cmp::More => value > n,
        }
    }
}

enum Test {
    True,
    False,
    Name(Vec<char>),
    Path(Vec<char>),
    Matches(Regex),
    Type(char),
    Size(Cmp, i64, u64),
    /// age in units of this many seconds
    Age(Cmp, i64, i64),
    Newer(u64),
    Empty,
    Not(Box<Test>),
    And(Box<Test>, Box<Test>),
    Or(Box<Test>, Box<Test>),
    Print,
    Print0,
    Delete,
    Exec(Vec<Arg>),
    /// `-exec ... +`: which batch of paths this one adds to
    ExecAll(usize),
    Prune,
    Quit,
}

struct Expr<'a> {
    t: &'a [Arg],
    i: usize,
    acts: bool,
    depth_first: bool,
    max_depth: usize,
    min_depth: usize,
    batches: Vec<(Vec<Arg>, Vec<String>)>,
}

impl Expr<'_> {
    fn peek(&self) -> Option<&str> {
        self.t.get(self.i).map(|a| a.text.as_str())
    }

    fn eat(&mut self, words: &[&str]) -> bool {
        let hit = self.peek().is_some_and(|w| words.contains(&w));
        if hit {
            self.i += 1;
        }
        hit
    }

    fn value(&mut self, of: &str) -> Result<String, String> {
        let v = self.t.get(self.i).map(|a| a.text.clone()).ok_or(format!("missing argument to `{of}'"))?;
        self.i += 1;
        Ok(v)
    }

    /// `+5`, `-5`, `5`: more than, less than, exactly.
    fn count(&mut self, of: &str) -> Result<(Cmp, String), String> {
        let v = self.value(of)?;
        Ok(match v.chars().next() {
            Some('+') => (Cmp::More, v[1..].to_string()),
            Some('-') => (Cmp::Less, v[1..].to_string()),
            _ => (Cmp::Equal, v),
        })
    }

    fn or(&mut self) -> Result<Test, String> {
        let mut left = self.and()?;
        while self.eat(&["-o", "-or"]) {
            left = Test::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Test, String> {
        let mut left = self.not()?;
        loop {
            self.eat(&["-a", "-and"]);
            if matches!(self.peek(), None | Some(")" | "\\)" | "-o" | "-or")) {
                return Ok(left);
            }
            left = Test::And(Box::new(left), Box::new(self.not()?));
        }
    }

    fn not(&mut self) -> Result<Test, String> {
        if self.eat(&["!", "-not"]) {
            return Ok(Test::Not(Box::new(self.not()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Test, String> {
        let word = self.value("find")?;
        let bad = |what: &str, v: &str| format!("invalid argument `{v}' to `{what}'");
        Ok(match word.as_str() {
            "(" | "\\(" => {
                let inner = self.or()?;
                if !self.eat(&[")", "\\)"]) {
                    return Err("missing closing `)'".to_string());
                }
                inner
            }
            // names are matched the way the file system holds them: capitals do not matter
            "-name" | "-iname" => Test::Name(self.value(&word)?.chars().collect()),
            "-path" | "-ipath" | "-wholename" | "-iwholename" => Test::Path(self.value(&word)?.replace('/', "\\").chars().collect()),
            "-regex" | "-iregex" => Test::Matches(Regex::new(&self.value(&word)?, true, true)?.anchored()),
            "-type" => {
                let v = self.value(&word)?;
                match v.as_str() {
                    "f" | "d" | "l" => Test::Type(v.chars().next().unwrap_or('f')),
                    _ => return Err(bad(&word, &v)),
                }
            }
            "-size" => {
                let (cmp, v) = self.count(&word)?;
                let (digits, unit) = match v.chars().last() {
                    Some('c') => (&v[..v.len() - 1], 1),
                    Some('w') => (&v[..v.len() - 1], 2),
                    Some('b') => (&v[..v.len() - 1], 512),
                    Some('k') => (&v[..v.len() - 1], 1 << 10),
                    Some('M') => (&v[..v.len() - 1], 1 << 20),
                    Some('G') => (&v[..v.len() - 1], 1 << 30),
                    _ => (v.as_str(), 512),
                };
                Test::Size(cmp, digits.parse().map_err(|_| bad(&word, &v))?, unit)
            }
            "-mtime" | "-mmin" => {
                let (cmp, v) = self.count(&word)?;
                Test::Age(cmp, v.parse().map_err(|_| bad(&word, &v))?, if word == "-mtime" { 86400 } else { 60 })
            }
            "-newer" => {
                let v = self.value(&word)?;
                Test::Newer(stat(&to_windows(&v)).ok_or(format!("'{v}': No such file or directory"))?.mtime)
            }
            "-empty" => Test::Empty,
            "-true" => Test::True,
            "-false" => Test::False,
            "-maxdepth" | "-mindepth" => {
                let v = self.value(&word)?;
                let n = v.parse().map_err(|_| bad(&word, &v))?;
                if word == "-maxdepth" {
                    self.max_depth = n;
                } else {
                    self.min_depth = n;
                }
                Test::True
            }
            "-depth" => {
                self.depth_first = true;
                Test::True
            }
            "-mount" | "-xdev" | "-follow" | "-noleaf" => Test::True,
            "-print" => {
                self.acts = true;
                Test::Print
            }
            "-print0" => {
                self.acts = true;
                Test::Print0
            }
            "-delete" => {
                self.acts = true;
                self.depth_first = true;
                Test::Delete
            }
            "-prune" => Test::Prune,
            "-quit" => Test::Quit,
            "-exec" | "-execdir" | "-ok" => {
                self.acts = true;
                let mut words = Vec::new();
                loop {
                    let Some(a) = self.t.get(self.i) else { return Err(format!("missing argument to `{word}'")) };
                    self.i += 1;
                    match a.text.as_str() {
                        ";" | "\\;" => break Test::Exec(words),
                        "+" if words.last().is_some_and(|w: &Arg| w.text == "{}") => {
                            words.pop();
                            self.batches.push((words, Vec::new()));
                            break Test::ExecAll(self.batches.len() - 1);
                        }
                        _ => words.push(a.clone()),
                    }
                }
            }
            other if other.starts_with('-') => return Err(format!("unknown predicate `{other}'")),
            other => return Err(format!("paths must precede expression: `{other}'")),
        })
    }
}

struct Finder<'a> {
    sh: &'a mut Shell,
    out: Out,
    now: u64,
    depth_first: bool,
    max_depth: usize,
    min_depth: usize,
    batches: Vec<(Vec<Arg>, Vec<String>)>,
    prune: bool,
    quit: bool,
    r: i32,
}

fn eval(t: &Test, f: &mut Finder, path: &str, e: &Entry) -> bool {
    match t {
        Test::True => true,
        Test::False => false,
        Test::Name(p) => wild(p, &e.name.chars().collect::<Vec<_>>(), true),
        Test::Path(p) => wild(p, &path.chars().collect::<Vec<_>>(), true),
        Test::Matches(re) => re.is_match(&path.replace('\\', "/")),
        Test::Type(kind) => {
            let link = is_link(path, e.attr);
            match kind {
                'l' => link,
                'd' => e.is_dir() && !link,
                _ => !e.is_dir() && !link,
            }
        }
        Test::Size(cmp, n, unit) => cmp.holds(e.size.div_ceil(*unit) as i64, *n),
        Test::Age(cmp, n, unit) => cmp.holds((f.now.saturating_sub(e.mtime) / 10_000_000) as i64 / unit, *n),
        Test::Newer(than) => e.mtime > *than,
        Test::Empty => {
            if e.is_dir() {
                list(path).is_ok_and(|v| v.is_empty())
            } else {
                e.size == 0
            }
        }
        Test::Not(a) => !eval(a, f, path, e),
        Test::And(a, b) => eval(a, f, path, e) && eval(b, f, path, e),
        Test::Or(a, b) => eval(a, f, path, e) || eval(b, f, path, e),
        Test::Print => {
            f.out.line(path);
            true
        }
        Test::Print0 => {
            f.out.text(path);
            f.out.bytes(&[0]);
            true
        }
        Test::Delete => {
            let done = if e.is_dir() { remove_dir(path) } else { delete_file(path, false) };
            match done {
                Ok(()) => true,
                Err(why) => {
                    f.r = f.out.fail("find", &format!("cannot delete '{path}': {why}"));
                    false
                }
            }
        }
        Test::Exec(words) => {
            f.out.flush();
            let filled: Vec<Arg> = words.iter().map(|a| Arg { text: a.text.replace("{}", path), quoted: a.quoted }).collect();
            run_words(f.sh, &filled) == 0
        }
        Test::ExecAll(k) => {
            f.batches[*k].1.push(path.to_string());
            true
        }
        Test::Prune => {
            f.prune = e.is_dir();
            true
        }
        Test::Quit => {
            f.quit = true;
            true
        }
    }
}

fn visit(expr: &Test, f: &mut Finder, path: &str, e: &Entry, depth: usize) {
    if f.quit || f.out.stop() {
        return;
    }
    f.prune = false;
    if !f.depth_first && depth >= f.min_depth {
        eval(expr, f, path, e);
    }
    if e.is_dir() && !f.prune && !f.quit && depth < f.max_depth && !is_link(path, e.attr) {
        match list(path) {
            Ok(children) => {
                for c in children {
                    visit(expr, f, &join(path, &c.name), &c, depth + 1);
                    if f.quit {
                        return;
                    }
                }
            }
            Err(code) => f.r = f.out.fail("find", &format!("'{path}': {}", os_error(code))),
        }
    }
    if f.depth_first && depth >= f.min_depth {
        eval(expr, f, path, e);
    }
}

pub fn find(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let args = split(tail);
    // the paths come first; the expression starts at the first word that looks like one
    let starts = args
        .iter()
        .position(|a| (a.text.starts_with('-') && a.text.len() > 1) || matches!(a.text.as_str(), "!" | "(" | "\\("))
        .unwrap_or(args.len());
    let mut paths = operands(&args[..starts]);
    if paths.is_empty() {
        paths.push(".".to_string());
    }
    let mut x =
        Expr { t: &args[starts..], i: 0, acts: false, depth_first: false, max_depth: usize::MAX, min_depth: 0, batches: Vec::new() };
    let parsed = if x.t.is_empty() { Ok(Test::True) } else { x.or() };
    let mut expr = match parsed {
        Ok(_) if x.i < x.t.len() => return fail(cmd, &format!("unexpected `{}'", x.t[x.i].text)),
        Ok(t) => t,
        Err(e) => return fail(cmd, &e),
    };
    if !x.acts {
        expr = Test::And(Box::new(expr), Box::new(Test::Print));
    }
    let mut f = Finder {
        sh,
        out: Out::new(),
        now: now_ft(),
        depth_first: x.depth_first,
        max_depth: x.max_depth,
        min_depth: x.min_depth,
        batches: x.batches,
        prune: false,
        quit: false,
        r: 0,
    };
    for p in &paths {
        match stat(p) {
            Some(mut e) => {
                e.name = base_name(p).to_string();
                visit(&expr, &mut f, p, &e, 0);
            }
            None => f.r = f.out.fail(cmd, &format!("'{p}': No such file or directory")),
        }
    }
    f.out.flush();
    // -exec ... {} +: the command once, with everything found (or as much as a command line holds)
    for (words, found) in std::mem::take(&mut f.batches) {
        let fixed: usize = words.iter().map(|a| a.text.len() + 3).sum();
        let mut batch: Vec<Arg> = Vec::new();
        let mut length = fixed;
        for path in found.into_iter().chain([String::new()]) {
            if !batch.is_empty() && (path.is_empty() || length + path.len() + 3 > 7800) {
                let line: Vec<Arg> = words.iter().cloned().chain(std::mem::take(&mut batch)).collect();
                if run_words(f.sh, &line) != 0 {
                    f.r = 1;
                }
                length = fixed;
            }
            length += path.len() + 3;
            if !path.is_empty() {
                batch.push(Arg { text: path, quoted: false });
            }
        }
    }
    f.r
}

/// What kind of data this is, from how it begins.
fn kind_of(d: &[u8], size: u64) -> String {
    let at = |o: usize, magic: &[u8]| d.len() >= o + magic.len() && &d[o..o + magic.len()] == magic;
    if size == 0 {
        return "empty".to_string();
    }
    if at(0, b"MZ") {
        let pe = d.get(0x3C..0x40).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        if at(pe, b"PE\0\0") && d.len() >= pe + 0x5E {
            let machine = u16::from_le_bytes([d[pe + 4], d[pe + 5]]);
            let dll = u16::from_le_bytes([d[pe + 22], d[pe + 23]]) & 0x2000 != 0;
            let plus = u16::from_le_bytes([d[pe + 24], d[pe + 25]]) == 0x20B;
            let subsystem = u16::from_le_bytes([d[pe + 0x5C], d[pe + 0x5D]]);
            let arch = match machine {
                0x8664 => "x86-64",
                0x14C => "Intel 80386",
                0xAA64 => "Aarch64",
                0x1C4 => "ARMv7",
                _ => "unknown machine",
            };
            let ui = match subsystem {
                2 => "GUI",
                3 => "console",
                1 => "native",
                _ => "unknown subsystem",
            };
            return format!(
                "PE32{} executable {}({ui}) {arch}, for MS Windows",
                if plus { "+" } else { "" },
                if dll { "(DLL) " } else { "" }
            );
        }
        return "MS-DOS executable".to_string();
    }
    let known: &[(usize, &[u8], &str)] = &[
        (0, b"\x7fELF", "ELF executable"),
        (0, b"\x89PNG\r\n\x1a\n", "PNG image data"),
        (0, b"\xff\xd8\xff", "JPEG image data"),
        (0, b"GIF87a", "GIF image data, version 87a"),
        (0, b"GIF89a", "GIF image data, version 89a"),
        (0, b"BM", "PC bitmap"),
        (0, b"%PDF-", "PDF document"),
        (0, b"PK\x03\x04", "Zip archive data"),
        (0, b"PK\x05\x06", "Zip archive data (empty)"),
        (0, b"\x1f\x8b", "gzip compressed data"),
        (0, b"BZh", "bzip2 compressed data"),
        (0, b"\xfd7zXZ\0", "XZ compressed data"),
        (0, b"\x28\xb5\x2f\xfd", "Zstandard compressed data"),
        (0, b"7z\xbc\xaf\x27\x1c", "7-zip archive data"),
        (0, b"Rar!\x1a\x07", "RAR archive data"),
        (257, b"ustar", "POSIX tar archive"),
        (0, b"SQLite format 3\0", "SQLite 3.x database"),
        (0, b"ID3", "Audio file with ID3"),
        (0, b"OggS", "Ogg data"),
        (0, b"fLaC", "FLAC audio"),
        (4, b"ftyp", "ISO Media (MP4, MOV, HEIC...)"),
        (0, b"\x1a\x45\xdf\xa3", "Matroska data"),
        (0, b"\0\0\x01\0", "MS Windows icon resource"),
        (0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", "Composite Document File V2 Document (older Office, MSI)"),
        (0, b"wOFF", "Web Open Font Format"),
        (0, b"wOF2", "Web Open Font Format (Version 2)"),
        (0, b"\0asm", "WebAssembly (wasm) binary module"),
        (0, b"\xca\xfe\xba\xbe", "compiled Java class data"),
        (0, b"L\0\0\0\x01\x14\x02\0", "MS Windows shortcut"),
        (0, b"regf", "MS Windows registry file"),
        (0, b"MSCF", "Microsoft Cabinet archive data"),
    ];
    if let Some((_, _, name)) = known.iter().find(|(o, magic, _)| at(*o, magic)) {
        return name.to_string();
    }
    if at(0, b"RIFF") {
        return match d.get(8..12) {
            Some(b"WAVE") => "RIFF (little-endian) data, WAVE audio",
            Some(b"WEBP") => "RIFF (little-endian) data, Web/P image",
            Some(b"AVI ") => "RIFF (little-endian) data, AVI",
            _ => "RIFF (little-endian) data",
        }
        .to_string();
    }
    if at(0, &[0xFF, 0xFE]) || at(0, &[0xFE, 0xFF]) {
        return "Unicode text, UTF-16, with a byte-order mark".to_string();
    }
    if d.contains(&0) {
        return "data".to_string();
    }
    let (body, marked) = match d.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(b) => (b, true),
        None => (d, false),
    };
    let text = String::from_utf8_lossy(body);
    let what = if body.is_ascii() {
        "ASCII text"
    } else if std::str::from_utf8(body).is_ok() || !text[..text.len().saturating_sub(4)].contains('\u{FFFD}') {
        if marked {
            "Unicode text, UTF-8 (with BOM) text"
        } else {
            "Unicode text, UTF-8 text"
        }
    } else {
        "ISO-8859 text"
    };
    let script = if text.starts_with("#!") {
        format!("{} script, ", text.lines().next().unwrap_or("").trim_start_matches("#!").trim())
    } else if text.trim_start().starts_with("<?xml") {
        "XML 1.0 document, ".to_string()
    } else if text.trim_start().to_ascii_lowercase().starts_with("<!doctype html")
        || text.trim_start().to_ascii_lowercase().starts_with("<html")
    {
        "HTML document, ".to_string()
    } else if text.trim_start().starts_with(['{', '[']) && text.trim_end().ends_with(['}', ']']) {
        "JSON text data, ".to_string()
    } else {
        String::new()
    };
    let ends = if body.windows(2).any(|p| p == b"\r\n") { ", with CRLF line terminators" } else { "" };
    format!("{script}{what}{ends}")
}

pub fn file(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "usage: file file...");
    }
    let brief = o.any(&["b", "brief"]);
    let mut out = Out::new();
    let width = paths.iter().map(|p| p.chars().count()).max().unwrap_or(0) + 1;
    for p in &paths {
        let what = match stat(p) {
            None => "cannot open (No such file or directory)".to_string(),
            Some(e) if is_link(p, e.attr) => format!("symbolic link to {}", reparse_target(p).map_or(String::new(), |t| t.1)),
            Some(e) if e.is_dir() => "directory".to_string(),
            Some(e) => match Source::open(p, false) {
                Ok(mut src) => kind_of(src.chunk().unwrap_or(&[]), e.size),
                Err(why) => format!("cannot open ({})", why.rsplit(": ").next().unwrap_or("")),
            },
        };
        if brief {
            out.line(&what);
        } else {
            out.line(&format!("{:<width$} {what}", format!("{p}:")));
        }
    }
    0
}

/// What a chmod mode says about the owner's write permission: `Some(true)` to give it, `Some(false)` to
/// take it away, `None` when the mode does not touch it.
fn write_bit(spec: &str) -> Result<Option<bool>, ()> {
    if !spec.is_empty() && spec.chars().all(|c| ('0'..='7').contains(&c)) {
        let bits = u32::from_str_radix(spec, 8).map_err(|_| ())?;
        return Ok(Some(bits & 0o200 != 0));
    }
    let mut result = None;
    for clause in spec.split(',') {
        let op = clause.find(['+', '-', '=']).ok_or(())?;
        let (who, rest) = clause.split_at(op);
        let perms = &rest[1..];
        if !who.chars().all(|c| "ugoa".contains(c)) || !perms.chars().all(|c| "rwxXst".contains(c)) {
            return Err(());
        }
        let owner = who.is_empty() || who.contains(['u', 'a']);
        match (&rest[..1], perms.contains('w')) {
            ("+", true) if owner => result = Some(true),
            ("-", true) if owner => result = Some(false),
            ("=", has) if owner => result = Some(has),
            _ => {}
        }
    }
    Ok(result)
}

/// What a mode says about everybody but the owner: Some(false) nothing at all for them (600, 700,
/// go-rwx, go=), Some(true) something (644, go+r), None not a word about them.
fn others_bit(spec: &str) -> Option<bool> {
    if !spec.is_empty() && spec.chars().all(|c| ('0'..='7').contains(&c)) {
        return u32::from_str_radix(spec, 8).ok().map(|bits| bits & 0o077 != 0);
    }
    let mut result = None;
    for clause in spec.split(',') {
        let Some(op) = clause.find(['+', '-', '=']) else { continue };
        let (who, rest) = clause.split_at(op);
        let (op, perms) = (&rest[..1], &rest[1..]);
        let both = who.contains('a') || (who.contains('g') && who.contains('o'));
        let any = who.is_empty() || who.contains(['g', 'o', 'a']);
        match op {
            "-" if both && perms.contains('r') => result = Some(false),
            "=" if both && perms.is_empty() => result = Some(false),
            "+" | "=" if any && perms.contains('r') => result = Some(true),
            _ => {}
        }
    }
    result
}

/// Whether a file's access list is its own (it takes nothing from the folder it is in).
fn own_access_list(path: &str) -> bool {
    type Named = unsafe extern "system" fn(
        *const u16,
        u32,
        u32,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut isize,
    ) -> u32;
    type Control = unsafe extern "system" fn(isize, *mut u16, *mut u32) -> BOOL;
    let (named, control) =
        (lazy_fn("advapi32.dll", b"GetNamedSecurityInfoW\0"), lazy_fn("advapi32.dll", b"GetSecurityDescriptorControl\0"));
    if named.is_null() || control.is_null() {
        return false;
    }
    unsafe {
        let (named, control): (Named, Control) = (std::mem::transmute(named), std::mem::transmute(control));
        let mut descriptor = 0isize;
        // a file object, its access list
        if named(w(path).as_ptr(), 1, 4, null_mut(), null_mut(), null_mut(), null_mut(), &mut descriptor) != 0 {
            return false;
        }
        let (mut bits, mut revision) = (0u16, 0u32);
        let ok = control(descriptor, &mut bits, &mut revision) != 0;
        LocalFree(descriptor);
        // 0x1000: SE_DACL_PROTECTED
        ok && bits & 0x1000 != 0
    }
}

/// Windows has no permission bits for "group" and "others", but it can do what 600 is for: with
/// `private`, the file is taken out of what it inherits and left to its owner alone (which is also
/// what OpenSSH asks of a key file); without, a file that was made private gets back what its folder
/// gives. ICACLS does the work. False if it failed.
fn set_private(sh: &mut Shell, path: &str, private: bool, folder: bool) -> bool {
    let full = full_path(path);
    if full.contains(['"', '%']) {
        return false;
    }
    let line = if private {
        let user = match (get_env("USERDOMAIN"), get_env("USERNAME")) {
            (Some(domain), Some(name)) if !domain.is_empty() => format!("{domain}\\{name}"),
            (_, Some(name)) => name,
            _ => return false,
        };
        let rights = if folder { "(OI)(CI)F" } else { "F" };
        format!("icacls \"{full}\" /inheritance:r /grant:r \"{user}:{rights}\" >nul 2>&1")
    } else if own_access_list(&full) {
        format!("icacls \"{full}\" /reset >nul 2>&1")
    } else {
        return true;
    };
    let bridge = std::mem::replace(&mut sh.bridge, false);
    let code = sh.run_line(&line, &mut || None);
    sh.bridge = bridge;
    code == 0
}

pub fn chmod(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // a mode such as -w or -x looks like an option: it is the first word either way
    let mut args = split(tail);
    let recursive = args.iter().any(|a| matches!(a.text.as_str(), "-R" | "--recursive"));
    args.retain(|a| !matches!(a.text.as_str(), "-R" | "--recursive" | "-v" | "-c" | "-f" | "--"));
    if args.len() < 2 {
        return fail(cmd, "usage: chmod [-R] mode file...");
    }
    let spec = args.remove(0).text;
    let Ok(writable) = write_bit(&spec) else {
        return fail(cmd, &format!("invalid mode: '{spec}'"));
    };
    let others = others_bit(&spec);
    sh.fs_touched = true;
    let mut r = 0;
    let mut pending = operands(&args);
    while let Some(p) = pending.pop() {
        let Some(a) = attrs(&p) else {
            r = fail(cmd, &format!("cannot access '{p}': No such file or directory"));
            continue;
        };
        if let Some(open) = others {
            if !set_private(sh, &p, !open, a & FILE_ATTRIBUTE_DIRECTORY != 0) {
                r = fail(cmd, &format!("changing permissions of '{p}': the access list could not be changed"));
            }
        }
        if let Some(writable) = writable {
            let new = if writable { a & !FILE_ATTRIBUTE_READONLY } else { a | FILE_ATTRIBUTE_READONLY };
            // read-only means nothing on a folder, so folders are left as they are
            if new != a && a & FILE_ATTRIBUTE_DIRECTORY == 0 && unsafe { SetFileAttributesW(w(&p).as_ptr(), new) } == 0 {
                r = fail(cmd, &format!("changing permissions of '{p}': {}", os_error(last_error())));
            }
        }
        if recursive && a & FILE_ATTRIBUTE_DIRECTORY != 0 && !is_link(&p, a) {
            if let Ok(children) = list(&p) {
                pending.extend(children.iter().map(|c| join(&p, &c.name)));
            }
        }
    }
    r
}

pub fn basename(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "suffix"], Numbers::Flags);
    let words = o.texts();
    let many = o.any(&["a", "multiple"]) || o.val(&["s", "suffix"]).is_some();
    let (names, suffix): (&[String], &str) = match (many, words.as_slice()) {
        (_, []) => return fail(cmd, "missing operand"),
        (true, all) => (all, o.val(&["s", "suffix"]).unwrap_or("")),
        (false, [one]) => (std::slice::from_ref(one), ""),
        (false, [one, suffix, ..]) => (std::slice::from_ref(one), suffix.as_str()),
    };
    let mut out = Out::new();
    for n in names {
        let base = base_name(n);
        let base = if base.is_empty() { n.as_str() } else { base };
        out.line(base.strip_suffix(suffix).filter(|b| !b.is_empty() && !suffix.is_empty()).unwrap_or(base));
    }
    0
}

pub fn dirname(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let words: Vec<String> = split(tail).into_iter().map(|a| a.text).collect();
    if words.is_empty() {
        return fail(cmd, "missing operand");
    }
    let mut out = Out::new();
    for p in &words {
        let t = if p.len() > 1 { p.trim_end_matches(['\\', '/']) } else { p.as_str() };
        let dir = match t.rfind(['\\', '/']) {
            None if t.len() == 2 && t.ends_with(':') => p.as_str(),
            None => ".",
            Some(0) => &t[..1],
            // the folder of C:\x is C:\, not C:
            Some(i) if t[..i].ends_with(':') => &t[..=i],
            Some(i) => t[..i].trim_end_matches(['\\', '/']),
        };
        out.line(if dir.is_empty() { &t[..1] } else { dir });
    }
    0
}

pub fn realpath(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing operand");
    }
    let mut out = Out::new();
    let mut r = 0;
    for p in &paths {
        let full = full_path(p);
        if o.any(&["e", "canonicalize-existing"]) && !exists(&full) {
            r = out.fail(cmd, &format!("{p}: No such file or directory"));
        } else {
            out.line(&full);
        }
    }
    r
}

pub fn readlink(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags);
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing operand");
    }
    let mut out = Out::new();
    let mut r = 0;
    for p in &paths {
        if o.any(&["f", "e", "m", "canonicalize"]) {
            out.line(&full_path(p));
        } else {
            match reparse_target(p) {
                Some((_, target)) => out.line(&target),
                None => r = 1,
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        assert_eq!(mode_text('-', 0o644), "-rw-r--r--");
        assert_eq!(mode_text('d', 0o755), "drwxr-xr-x");
        assert_eq!(mode(FILE_ATTRIBUTE_READONLY, "a.txt", false), ('-', 0o444));
        assert_eq!(mode(0, "a.EXE", false), ('-', 0o755));
        assert_eq!(mode(FILE_ATTRIBUTE_DIRECTORY, "d", false), ('d', 0o755));
        assert_eq!(write_bit("644"), Ok(Some(true)));
        assert_eq!(write_bit("444"), Ok(Some(false)));
        assert_eq!(write_bit("u+w"), Ok(Some(true)));
        assert_eq!(write_bit("a-w,o+r"), Ok(Some(false)));
        assert_eq!(write_bit("go-w"), Ok(None));
        assert_eq!(write_bit("+x"), Ok(None));
        assert_eq!(write_bit("u=r"), Ok(Some(false)));
        assert!(write_bit("u+q").is_err());
        assert!(write_bit("rw").is_err());
    }

    #[test]
    fn layout() {
        let cells: Vec<(String, usize)> = ["a", "bbb", "cc", "d", "eeeee"].iter().map(|s| (s.to_string(), s.len())).collect();
        assert_eq!(columns(&cells, 80), ["a  bbb  cc  d  eeeee"]);
        assert_eq!(columns(&cells, 12), ["a    d", "bbb  eeeee", "cc"]);
        assert_eq!(columns(&cells, 4), ["a", "bbb", "cc", "d", "eeeee"]);
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of(b"", 0), "empty");
        assert_eq!(kind_of(b"hello\n", 6), "ASCII text");
        assert_eq!(kind_of(b"hello\r\n", 7), "ASCII text, with CRLF line terminators");
        assert_eq!(kind_of("h\u{e9}llo\n".as_bytes(), 7), "Unicode text, UTF-8 text");
        assert_eq!(kind_of(b"#!/bin/sh\necho\n", 15), "/bin/sh script, ASCII text");
        assert_eq!(kind_of(b"\x89PNG\r\n\x1a\n....", 12), "PNG image data");
        assert_eq!(kind_of(b"\x01\x00\x02", 3), "data");
        assert_eq!(kind_of(b"{\"a\": 1}\n", 9), "JSON text data, ASCII text");
    }

    #[test]
    fn roots() {
        assert!(is_root("C:\\"));
        assert!(is_root("\\\\server\\share"));
        assert!(!is_root("C:\\Windows"));
        assert!(!is_root("\\\\server\\share\\folder"));
    }
}
