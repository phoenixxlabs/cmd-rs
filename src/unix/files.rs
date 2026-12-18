//! The file commands: ls, cp, mv, rm, mkdir, touch, ln, stat, du, df, find, file, chmod and the path helpers.

use super::regex::Regex;
use super::*;
use crate::builtin::dir::reparse_target;
use crate::terminal::{self, Grid, Palette};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::c_void;

/// Account names for security identifiers, each looked up once.
pub struct Accounts {
    /// `ls -n`: the number of an account and not its name
    numeric: bool,
    known: Vec<(Vec<u8>, String)>,
    lookup: *const c_void,
    security: *const c_void,
}

impl Accounts {
    pub fn new() -> Accounts {
        Accounts {
            numeric: false,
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
        if !self.lookup.is_null() && !self.numeric {
            let lookup: Lookup = unsafe { std::mem::transmute::<*const c_void, Lookup>(self.lookup) };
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
            let get: GetSecurityInfo = std::mem::transmute::<*const c_void, GetSecurityInfo>(accounts.security);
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

/// How the names are laid out.
#[derive(PartialEq, Clone, Copy)]
enum Layout {
    Long,
    /// one to a line
    One,
    /// in columns, read downwards
    Down,
    /// in columns, read across
    Across,
    Commas,
}

struct Ls {
    layout: Layout,
    all: bool,
    almost: bool,
    human: bool,
    by_time: bool,
    by_size: bool,
    by_ext: bool,
    by_version: bool,
    unsorted: bool,
    reverse: bool,
    recursive: bool,
    dir_only: bool,
    classify: bool,
    slash: bool,
    dirs_first: bool,
    no_owner: bool,
    no_group: bool,
    /// in front of each name: the number of the file, the room it takes
    inode: bool,
    blocks: bool,
    quote: bool,
    /// what a link leads to is shown in its place
    follow: bool,
    /// which time is shown and sorted by: `m`odified, `c`hanged, `a`ccessed, `B` made
    time: char,
    /// full-iso, long-iso, iso or + and a format; the usual way otherwise
    time_style: Option<String>,
    /// names that are left out, and those left out unless -a or -A is given
    ignore: Vec<String>,
    hide: Vec<String>,
    colour: bool,
    /// what LS_COLORS asks for: (di, ln, ex, fi or *.ext in small letters, the colour code)
    palette: Vec<(String, String)>,
    width: usize,
    now: u64,
    accounts: Accounts,
    out: Out,
    r: i32,
    started: bool,
    /// how wide the numbers in front of the names are in the listing being shown
    in_front: (usize, usize),
}

impl Ls {
    fn item(&mut self, name: String, path: String, mut e: Entry) -> Item {
        let real = exact(&path);
        let mut link = if e.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !e.is_dots() { reparse_target(&real).map(|t| t.1) } else { None };
        if let (true, Some(_), Ok(m)) = (self.follow, &link, std::fs::metadata(&*real)) {
            use std::os::windows::fs::MetadataExt;
            (e.attr, e.size, e.mtime, e.atime, e.ctime) =
                (m.file_attributes(), m.file_size(), m.last_write_time(), m.last_access_time(), m.creation_time());
            link = None;
        }
        let info = (self.layout == Layout::Long || self.inode || self.time == 'c').then(|| info(&real, &mut self.accounts));
        Item { name, path, e, link, info }
    }

    /// The time of a file that was asked for.
    fn when(&self, it: &Item) -> u64 {
        match self.time {
            'a' => it.e.atime,
            'B' => it.e.ctime,
            'c' => it.info.as_ref().map(|i| i.change).filter(|c| *c != 0).unwrap_or(it.e.mtime),
            _ => it.e.mtime,
        }
    }

    fn date(&self, time: u64) -> String {
        let text = |format: &str| super::sys::time_text(format, unix_secs(time), false);
        const HALF_YEAR: u64 = 15_778_476 * 10_000_000;
        match self.time_style.as_deref() {
            Some("full-iso") => full_stamp(time),
            Some("long-iso") => text("%Y-%m-%d %H:%M"),
            Some("iso") if time <= self.now + 36_000_000_000 && self.now.saturating_sub(time) < HALF_YEAR => text("%m-%d %H:%M"),
            Some("iso") => text("%Y-%m-%d "),
            Some(format) if format.starts_with('+') => text(&format[1..]),
            _ => short_date(time, self.now),
        }
    }

    /// The room a file takes, in units of 1K: whole clusters of 4K.
    fn room(&self, it: &Item) -> String {
        let blocks = if it.e.is_dir() { 0 } else { it.e.size.div_ceil(4096) * 4 };
        if self.human {
            human(blocks * 1024)
        } else {
            blocks.to_string()
        }
    }

    /// What goes in front of a name with -i and -s.
    fn numbers(&self, it: &Item) -> String {
        let mut text = String::new();
        if self.inode {
            text.push_str(&format!("{:>w$} ", it.info.as_ref().map_or(0, |i| i.index), w = self.in_front.0));
        }
        if self.blocks {
            text.push_str(&format!("{:>w$} ", self.room(it), w = self.in_front.1));
        }
        text
    }

    /// The name as it is printed, and how many columns that takes.
    fn shown(&self, it: &Item) -> (String, usize) {
        let dir = it.e.is_dir();
        let mark = if dir && (self.classify || self.slash) {
            "/"
        } else if self.classify && it.link.is_some() && self.layout != Layout::Long {
            "@"
        } else if self.classify && !dir && it.link.is_none() && is_exe(&it.name) {
            "*"
        } else {
            ""
        };
        let front = if self.layout == Layout::Long { String::new() } else { self.numbers(it) };
        let name = if self.quote { format!("\"{}\"", it.name) } else { it.name.clone() };
        let width = front.len() + terminal::width(&name) + mark.len();
        let code = if self.colour { self.colour_of(it) } else { "" };
        if code.is_empty() {
            (format!("{front}{name}{mark}"), width)
        } else {
            (format!("{front}\x1b[{code}m{name}\x1b[0m{mark}"), width)
        }
    }

    /// The colour of a name: what LS_COLORS says, or the usual ones.
    fn colour_of(&self, it: &Item) -> &str {
        let dir = it.e.is_dir();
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
        if let Some(code) = chosen {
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
                    self.when(b).cmp(&self.when(a))
                } else if self.by_size {
                    b.e.size.cmp(&a.e.size)
                } else if self.by_ext {
                    ext(a).cmp(&ext(b))
                } else if self.by_version {
                    super::text::version_cmp(a.name.as_bytes(), b.name.as_bytes())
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

    fn show(&mut self, items: &mut [Item], total: bool) {
        self.sort(items);
        let widest = |text: &dyn Fn(&Item) -> String| items.iter().map(|it| text(it).len()).max().unwrap_or(0);
        self.in_front = (widest(&|it| it.info.as_ref().map_or(0, |i| i.index).to_string()), widest(&|it| self.room(it)));
        if total && (self.layout == Layout::Long || self.blocks) {
            // in units of 1K, each file taking whole 4K clusters
            let blocks: u64 = items.iter().filter(|it| !it.e.is_dir()).map(|it| it.e.size.div_ceil(4096) * 4).sum();
            self.out.line(&format!("total {}", if self.human { human(blocks * 1024) } else { blocks.to_string() }));
        }
        if self.layout == Layout::Long {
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
                        self.date(self.when(it)),
                    ]
                })
                .collect();
            let wide = |k: usize| rows.iter().map(|r| terminal::width(&r[k])).max().unwrap_or(0);
            let (w1, w2, w3, w4) = (wide(1), wide(2), wide(3), wide(4));
            let pal = Palette::new(self.colour && self.out.console);
            let base =
                10 + 1 + w1 + 1 + if self.no_owner { 0 } else { w2 + 1 } + if self.no_group { 0 } else { w3 + 1 } + w4 + 1 + wide(5) + 1;
            let compact =
                self.out.console && terminal::styled() && items.iter().any(|it| base + terminal::width(&it.name) + 1 >= self.width);
            for (it, r) in items.iter().zip(&rows) {
                let mut line = format!("{}{}{} {:>w1$} ", pal.muted, self.numbers(it), r[0], r[1]);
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
                        let target = terminal::safe(target);
                        heading.push_str(&if self.quote { format!(" -> \"{target}\"") } else { format!(" -> {target}") });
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
                    line.push_str(&if self.quote { format!(" -> \"{target}\"") } else { format!(" -> {target}") });
                }
                self.out.line(&line);
            }
        } else if self.layout == Layout::One {
            for it in items.iter() {
                let text = self.shown(it).0;
                self.out.line(&text);
            }
        } else if self.layout == Layout::Commas {
            // as many to a line as there is room for, each with its comma
            let (mut line, mut used) = (String::new(), 0);
            for (k, it) in items.iter().enumerate() {
                let (text, width) = self.shown(it);
                if k > 0 {
                    line.push(',');
                    if used + 2 + width < self.width {
                        line.push(' ');
                        used += 2;
                    } else {
                        self.out.line(&line);
                        (line, used) = (String::new(), 0);
                    }
                }
                line.push_str(&text);
                used += width;
            }
            if !line.is_empty() {
                self.out.line(&line);
            }
        } else {
            let cells: Vec<(String, usize)> = items.iter().map(|it| self.shown(it)).collect();
            for line in columns(&cells, self.width, self.layout == Layout::Across) {
                self.out.line(&line);
            }
        }
        self.started = true;
    }

    /// `named`: the folder was asked for by name, and is not one that was come upon in another.
    fn dir(&mut self, dir: &str, named: bool) {
        let entries: Vec<Entry> = match Find::new(&join(&exact(dir), "*")) {
            Ok(it) => it.collect(),
            Err(ERROR_FILE_NOT_FOUND) => Vec::new(),
            Err(code) => {
                self.out.fail("ls", &format!("cannot open directory '{dir}': {}", os_error(code)));
                self.r = self.r.max(if named { 2 } else { 1 });
                return;
            }
        };
        let mut items = Vec::new();
        let fits = |patterns: &[String], name: &str| patterns.iter().any(|p| wild_str(p, name, true));
        for e in entries {
            let hidden = e.name.starts_with('.') || e.attr & FILE_ATTRIBUTE_HIDDEN != 0 || fits(&self.hide, &e.name);
            if if e.is_dots() { !self.all } else { hidden && !(self.all || self.almost) } || fits(&self.ignore, &e.name) {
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
                self.dir(&it.path, false);
            }
        }
    }
}

/// A date as `ls -l` has it.
fn short_date(time: u64, now: u64) -> String {
    let st = local_time(time);
    let month = MONTHS[(st.wMonth.clamp(1, 12) - 1) as usize];
    // within the last six months the time of day is shown, otherwise the year
    const HALF_YEAR: u64 = 15_778_476 * 10_000_000;
    if time <= now + 36_000_000_000 && now.saturating_sub(time) < HALF_YEAR {
        format!("{month} {:>2} {:02}:{:02}", st.wDay, st.wHour, st.wMinute)
    } else {
        format!("{month} {:>2}  {}", st.wDay, st.wYear)
    }
}

/// Names in columns, each column as wide as its longest name: filled downwards, or `across`.
fn columns(cells: &[(String, usize)], width: usize, across: bool) -> Vec<String> {
    let n = cells.len();
    if n == 0 {
        return Vec::new();
    }
    let mut cols = n.min((width / 3).max(1));
    loop {
        let rows = n.div_ceil(cols);
        let used = if across { cols } else { n.div_ceil(rows) };
        // which cell is at a place
        let at = |r: usize, c: usize| if across { r * cols + c } else { c * rows + r };
        let widths: Vec<usize> =
            (0..used).map(|c| (0..rows).filter_map(|r| cells.get(at(r, c))).map(|x| x.1).max().unwrap_or(0) + 2).collect();
        if cols == 1 || widths.iter().sum::<usize>() - 2 < width {
            return (0..rows)
                .map(|r| {
                    let mut line = String::new();
                    for (c, w) in widths.iter().enumerate() {
                        let Some((text, len)) = cells.get(at(r, c)) else { break };
                        line.push_str(text);
                        if c + 1 < used && cells.get(at(r, c + 1)).is_some() {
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
    // -T: columns are made with blanks here. -N, -q: names are shown as they are, and Windows allows no
    // character in them that would not show. -k: sizes are in units of 1K as it is.
    let o = options!(
        cmd,
        tail,
        &[
            "w",
            "width",
            "I",
            "ignore",
            "hide",
            "T",
            "tabsize",
            "time-style",
            "color?",
            "colour?",
            "sort",
            "time",
            "format",
            "indicator-style"
        ],
        Numbers::Flags,
        "a all A almost-all l g o n numeric-uid-gid h human-readable t S X U f v r reverse R recursive 1 C x m d directory \
         F classify p group-directories-first G no-group i inode s size Q quote-name N literal q hide-control-chars B \
         ignore-backups L dereference c u k kibibytes full-time"
    );
    const TROUBLE: i32 = 2;
    let wrong = |what: &str, value: &str| fail(cmd, &format!("invalid argument '{value}' for '--{what}'"));
    let out = Out::new();
    let colour = match o.val(&["color", "colour"]) {
        Some("always" | "yes" | "force" | "") => true,
        Some("never" | "no" | "none") => false,
        Some("auto" | "tty" | "if-tty") | None => out.colours(),
        Some(when) => return wrong("color", when),
    };
    // ll and la are what Ubuntu's shell has them as: ls -alF and ls -A
    let ll = cmd == "ll";
    // the last of the ways to lay the names out counts, but one name to a line leaves a long listing be
    let mut layout = if out.console { Layout::Down } else { Layout::One };
    if ll {
        layout = Layout::Long;
    }
    for (name, value) in &o.flags {
        layout = match (name.as_str(), value.as_deref()) {
            ("l" | "g" | "o" | "n" | "numeric-uid-gid" | "full-time", _) => Layout::Long,
            ("1", _) if layout != Layout::Long => Layout::One,
            ("C", _) => Layout::Down,
            ("x", _) => Layout::Across,
            ("m", _) => Layout::Commas,
            ("format", Some(how)) => match how {
                "long" | "verbose" => Layout::Long,
                "single-column" => Layout::One,
                "vertical" => Layout::Down,
                "across" | "horizontal" => Layout::Across,
                "commas" => Layout::Commas,
                _ => return wrong("format", how),
            },
            _ => layout,
        };
    }
    let long = layout == Layout::Long;
    let time = match o.last(&["c", "u", "time"]) {
        None => 'm',
        Some(("c", _)) | Some((_, Some("ctime" | "status"))) => 'c',
        Some(("u", _)) | Some((_, Some("atime" | "access" | "use"))) => 'a',
        Some((_, Some("birth" | "creation"))) => 'B',
        Some((_, Some("mtime" | "modification"))) => 'm',
        Some((_, how)) => return wrong("time", how.unwrap_or_default()),
    };
    let order = match o.val(&["sort"]) {
        None => "",
        Some(how @ ("none" | "size" | "time" | "version" | "extension" | "name")) => how,
        Some(how) => return wrong("sort", how),
    };
    let marks = match o.val(&["indicator-style"]) {
        None => "",
        Some(how @ ("none" | "slash" | "file-type" | "classify")) => how,
        Some(how) => return wrong("indicator-style", how),
    };
    let time_style = if o.has("full-time") { Some("full-iso") } else { o.val(&["time-style"]) };
    if let Some(style) = time_style.filter(|s| !matches!(*s, "full-iso" | "long-iso" | "iso" | "locale") && !s.starts_with('+')) {
        return wrong("time-style", style).max(TROUBLE);
    }
    let width = match o.val(&["w", "width"]).map(|v| (v, v.parse::<usize>())) {
        None => io::console_width(),
        // no end to a line
        Some((_, Ok(0))) => usize::MAX / 2,
        Some((_, Ok(n))) => n,
        Some((v, Err(_))) => return fail(cmd, &format!("invalid line width: '{v}'")).max(TROUBLE),
    };
    let mut ignore: Vec<String> = o.vals(&["I", "ignore"]).into_iter().map(str::to_string).collect();
    if o.any(&["B", "ignore-backups"]) {
        ignore.push("*~".to_string());
    }
    let mut accounts = Accounts::new();
    accounts.numeric = o.any(&["n", "numeric-uid-gid"]);
    let mut l = Ls {
        layout,
        // -f: as the folder has them, all of them
        all: ll || o.any(&["a", "all", "f"]),
        almost: cmd == "la" || o.any(&["A", "almost-all"]),
        human: o.any(&["h", "human-readable"]),
        // a time that is asked for and not shown is one to sort by
        by_time: o.has("t") || order == "time" || (o.any(&["c", "u"]) && !long),
        by_size: o.has("S") || order == "size",
        by_ext: o.has("X") || order == "extension",
        by_version: o.has("v") || order == "version",
        unsorted: o.any(&["U", "f"]) || order == "none",
        reverse: o.any(&["r", "reverse"]),
        recursive: o.any(&["R", "recursive"]),
        dir_only: o.any(&["d", "directory"]),
        classify: ll || o.any(&["F", "classify"]) || marks == "classify",
        slash: o.has("p") || matches!(marks, "slash" | "file-type"),
        dirs_first: o.has("group-directories-first"),
        no_owner: o.has("g"),
        no_group: o.any(&["o", "G", "no-group"]),
        inode: o.any(&["i", "inode"]),
        blocks: o.any(&["s", "size"]),
        quote: o.any(&["Q", "quote-name"]),
        follow: o.any(&["L", "dereference"]),
        time,
        time_style: time_style.map(str::to_string),
        ignore,
        hide: o.vals(&["hide"]).into_iter().map(str::to_string).collect(),
        colour,
        palette: if colour { ls_colors(&get_env("LS_COLORS").unwrap_or_default()) } else { Vec::new() },
        width,
        now: now_ft(),
        accounts,
        out,
        r: 0,
        started: false,
        in_front: (0, 0),
    };
    let mut paths = operands(&o.args);
    if paths.is_empty() {
        paths.push(".".to_string());
    }
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for p in &paths {
        match stat(&exact(p)) {
            None => {
                l.out.fail(cmd, &format!("cannot access '{p}': No such file or directory"));
                l.r = TROUBLE;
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
        l.dir(d, true);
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

/// What file a path leads to, through links or (`itself`) not, and how many names that file has.
fn identity(path: &str, itself: bool) -> Option<((u32, u64), u32)> {
    let flags = FILE_FLAG_BACKUP_SEMANTICS | if itself { FILE_FLAG_OPEN_REPARSE_POINT } else { 0 };
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let mut b = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        let h = CreateFileW(w(path).as_ptr(), 0, share, null(), OPEN_EXISTING, flags, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let id = file_id(h);
        GetFileInformationByHandle(h, &mut b);
        CloseHandle(h);
        Some((id.filter(|i| i.1 != 0)?, b.nNumberOfLinks))
    }
}

/// How a path is told from another, whatever its capitals.
fn path_key(path: &str) -> String {
    full_path(path).trim_end_matches('\\').to_lowercase()
}

fn same_path(a: &str, b: &str) -> bool {
    path_key(a) == path_key(b)
}

/// The same file under two paths: spelled alike, or one and the same on the disk (a hard link, a link).
pub fn same_file(a: &str, b: &str) -> bool {
    same_path(a, b) || identity(a, false).is_some_and(|x| identity(b, false).is_some_and(|y| x.0 == y.0))
}

/// Whether a path is at or under a folder.
fn is_inside(path: &str, folder: &str) -> bool {
    format!("{}\\", path_key(path)).starts_with(&format!("{}\\", path_key(folder)))
}

fn quoted_pair(from: &str, to: &str) -> String {
    format!("'{from}' -> '{to}'")
}

/// A path without the separators after it; the top of a drive keeps its own.
fn bare(path: &str) -> &str {
    let t = path.trim_end_matches('\\');
    if t.is_empty() || t.ends_with(':') {
        path
    } else {
        t
    }
}

/// A name in the same folder that nothing has yet.
pub fn beside(path: &str) -> String {
    let folder = path.rfind(['\\', ':']).map_or("", |i| &path[..=i]);
    let (id, stamp) = unsafe { (GetCurrentProcessId(), GetTickCount64()) };
    (0u32..).map(|n| format!("{folder}.cmdrs-{id}-{stamp}-{n}.tmp")).find(|p| !exists(p)).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq)]
enum Keep {
    No,
    Simple,
    Numbered,
    /// numbered where there are numbered ones already
    Existing,
}

/// What cp and mv do about a file that is in the way.
struct InTheWay {
    ask: bool,
    skip: bool,
    /// only an older one is replaced
    update: bool,
    backup: Keep,
    suffix: String,
    /// what this command has put somewhere itself, when there are several sources: it is not replaced by
    /// the next one that happens to have the same name
    made: Option<HashSet<String>>,
}

impl InTheWay {
    fn new(cmd: &str, o: &Opts, sources: usize) -> Result<InTheWay, i32> {
        // of these the last one given counts; for cp -f is another matter (a file that cannot be opened)
        let choice = match o.last(&["i", "interactive", "n", "no-clobber", "f", "force"]) {
            Some(("f" | "force", _)) if cmd == "cp" => o.last(&["i", "interactive", "n", "no-clobber"]),
            other => other,
        };
        let choice = choice.map_or("", |(n, _)| n);
        let (mut skip, mut update) = (matches!(choice, "n" | "no-clobber"), false);
        match o.last(&["u", "update"]) {
            None | Some((_, Some("all"))) => {}
            Some((_, None | Some("older"))) => update = true,
            Some((_, Some("none"))) => skip = true,
            Some((_, Some(v))) => return Err(fail(cmd, &format!("invalid argument '{v}' for '--update'"))),
        }
        let backup = match o.last(&["b", "backup"]) {
            None if o.any(&["S", "suffix"]) => Keep::Existing,
            None | Some((_, Some("none" | "off"))) => Keep::No,
            Some((_, None | Some("existing" | "nil"))) => Keep::Existing,
            Some((_, Some("numbered" | "t"))) => Keep::Numbered,
            Some((_, Some("simple" | "never"))) => Keep::Simple,
            Some((_, Some(v))) => return Err(fail(cmd, &format!("invalid argument '{v}' for 'backup type'"))),
        };
        let suffix = o.val(&["S", "suffix"]).filter(|s| !s.is_empty()).unwrap_or("~").to_string();
        if suffix.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            return Err(fail(cmd, &format!("invalid backup suffix '{suffix}'")));
        }
        if backup != Keep::No && skip {
            return Err(fail(cmd, "--backup and --no-clobber cannot be used together"));
        }
        let made = (sources > 1).then(HashSet::new);
        Ok(InTheWay { ask: matches!(choice, "i" | "interactive"), skip, update, backup, suffix, made })
    }

    /// Whether something new may take the place of `to`. `Ok(false)`: it stays, and that is no failure.
    fn may_go(&self, cmd: &str, from: &str, e: &Entry, to: &str, old: &Entry) -> Result<bool, String> {
        if self.made.as_ref().is_some_and(|m| m.contains(&path_key(to))) {
            return Err(format!("will not overwrite just-created '{to}' with '{from}'"));
        }
        if self.skip || (self.update && old.mtime >= e.mtime) {
            return Ok(false);
        }
        Ok(!self.ask || confirm(&format!("{cmd}: overwrite '{to}'? ")))
    }

    fn note(&mut self, to: &str) {
        if let Some(m) = &mut self.made {
            m.insert(path_key(to));
        }
    }

    /// Put the old file aside under the name of a backup, which is returned.
    fn put_aside(&self, from: &str, to: &str) -> Result<Option<String>, String> {
        let numbered = |n: u32| format!("{to}.~{n}~");
        let next = || (1..).map(numbered).find(|p| !exists(p)).unwrap_or_default();
        let aside = match self.backup {
            Keep::No => return Ok(None),
            Keep::Numbered => next(),
            Keep::Existing if exists(&numbered(1)) => next(),
            _ => format!("{to}{}", self.suffix),
        };
        if same_path(&aside, from) {
            return Err(format!("backing up '{to}' might destroy source; '{from}' is left as it is"));
        }
        if unsafe { MoveFileExW(w(to).as_ptr(), w(&aside).as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
            return Err(format!("cannot backup '{to}': {}", os_error(last_error())));
        }
        Ok(Some(aside))
    }
}

/// The link at `from` made once more at `to`, pointing where it points. A file that has the name goes only
/// when the link is there to take its place.
fn copy_link(from: &str, to: &str, folder: bool) -> Result<(), String> {
    let Some((tag, target)) = reparse_target(from) else { return Err("the link cannot be read".to_string()) };
    let name = if exists(to) { beside(to) } else { to.to_string() };
    if tag == 0xA000_0003 {
        // a folder where a whole volume is mounted looks like a junction and is none
        if target.as_bytes().get(1) != Some(&b':') {
            return Err("a volume is mounted on it".to_string());
        }
        crate::builtin::files::make_junction(&name, &target).map_err(os_error)?;
    } else {
        make_symlink(&name, &target, folder).map_err(link_error)?;
    }
    if name != to && unsafe { MoveFileExW(w(&name).as_ptr(), w(to).as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
        let code = last_error();
        let _ = if folder { remove_dir(&name) } else { delete_file(&name, true) };
        return Err(os_error(code));
    }
    Ok(())
}

fn make_symlink(link: &str, target: &str, folder: bool) -> Result<(), u32> {
    let kind = u32::from(folder);
    let make = |flags: u32| unsafe { CreateSymbolicLinkW(w(link).as_ptr(), w(target).as_ptr(), flags) } != 0;
    // 2: without being administrator, where Developer Mode allows it
    if make(kind | 2) || (last_error() == ERROR_INVALID_PARAMETER && make(kind)) {
        Ok(())
    } else {
        Err(last_error())
    }
}

fn link_error(code: u32) -> String {
    if code == ERROR_PRIVILEGE_NOT_HELD {
        "Operation not permitted (symbolic links need Developer Mode or an administrator)".to_string()
    } else {
        os_error(code)
    }
}

struct Copy<'a> {
    cmd: &'a str,
    recursive: bool,
    force: bool,
    /// links are copied as links, and not what they point to
    links: bool,
    /// folders get the dates of the ones they are copies of, as files always do
    dates: bool,
    way: InTheWay,
    verbose: bool,
    out: Out,
    r: i32,
}

impl Copy<'_> {
    fn complain(&mut self, what: &str) {
        self.r = self.out.fail(self.cmd, what);
    }

    /// A file, or with `links` a link of either kind.
    fn file(&mut self, from: &str, to: &str, e: &Entry) {
        let link = self.links && is_link(from, e.attr);
        let mut aside = None;
        if let Some(old) = stat(to) {
            if if link { same_path(from, to) } else { same_file(from, to) } {
                return self.complain(&format!("'{from}' and '{to}' are the same file"));
            }
            if old.is_dir() {
                return self.complain(&format!("cannot overwrite directory '{to}' with non-directory"));
            }
            self.out.flush();
            match self.way.may_go(self.cmd, from, e, to, &old) {
                Ok(true) => {}
                Ok(false) => return,
                Err(why) => return self.complain(&why),
            }
            match self.way.put_aside(from, to) {
                Ok(a) => aside = a,
                Err(why) => return self.complain(&why),
            }
        }
        let made = if link { copy_link(from, to, e.is_dir()) } else { self.contents(from, to) };
        if let Err(why) = made {
            if let Some(aside) = &aside {
                unsafe { MoveFileExW(w(aside).as_ptr(), w(to).as_ptr(), MOVEFILE_REPLACE_EXISTING) };
            }
            return self.complain(&format!("cannot create {} '{to}': {why}", if link { "link" } else { "regular file" }));
        }
        self.way.note(to);
        if self.verbose {
            let backup = aside.map_or(String::new(), |a| format!(" (backup: '{a}')"));
            self.out.line(&format!("{}{backup}", quoted_pair(from, to)));
        }
    }

    fn contents(&self, from: &str, to: &str) -> Result<(), String> {
        let copy = || unsafe { CopyFileW(w(from).as_ptr(), w(to).as_ptr(), 0) } != 0;
        if copy() {
            return Ok(());
        }
        let mut code = last_error();
        if self.force && code == ERROR_ACCESS_DENIED {
            // a read-only file in the way: -f replaces it
            if let Some(a) = attrs(to).filter(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
                unsafe { SetFileAttributesW(w(to).as_ptr(), a & !FILE_ATTRIBUTE_READONLY) };
                if copy() {
                    return Ok(());
                }
                code = last_error();
                unsafe { SetFileAttributesW(w(to).as_ptr(), a) };
            }
        }
        Err(os_error(code))
    }

    fn tree(&mut self, from: &str, to: &str, e: &Entry) {
        if unsafe { CreateDirectoryW(w(to).as_ptr(), null()) } == 0 {
            let code = last_error();
            if attrs(to).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY == 0) {
                return self.complain(&format!("cannot overwrite non-directory '{to}' with directory '{from}'"));
            }
            if !is_dir(to) {
                return self.complain(&format!("cannot create directory '{to}': {}", os_error(code)));
            }
        }
        if self.verbose {
            self.out.line(&quoted_pair(from, to));
        }
        let entries = match list(from) {
            Ok(v) => v,
            Err(code) => return self.complain(&format!("cannot access '{from}': {}", os_error(code))),
        };
        for e in entries {
            if interrupted() {
                // not everything is there: nobody is to take this for a whole copy
                self.r = 1;
                return;
            }
            let (a, b) = (child(from, &e.name), child(to, &e.name));
            if !e.is_dir() {
                self.file(&a, &b, &e);
            } else if !is_link(&a, e.attr) {
                if attrs(&b).is_some_and(|x| is_link(&b, x)) {
                    // it would be written to wherever that link leads
                    self.complain(&format!("cannot overwrite non-directory '{b}' with directory '{a}'"));
                } else {
                    self.tree(&a, &b, &e);
                }
            } else if self.links {
                self.file(&a, &b, &e);
            } else {
                self.complain(&format!("not copying '{a}': it is a link to a folder (-P copies the link itself)"));
            }
        }
        if self.dates {
            // a folder that takes no dates is still copied
            let _ = set_times(to, Some(e.atime), Some(e.mtime), false);
        }
    }

    fn one(&mut self, from: &str, dest: &str, into: bool) {
        let Some(e) = stat(from) else {
            return self.complain(&format!("cannot stat '{from}': No such file or directory"));
        };
        let to = if into { child(dest, base_name(from)) } else { dest.to_string() };
        if !e.is_dir() || (self.links && is_link(from, e.attr)) {
            if to.ends_with('\\') {
                return self.complain(&format!("cannot create regular file '{to}': Not a directory"));
            }
            return self.file(from, &to, &e);
        }
        if !self.recursive {
            return self.complain(&format!("-r not specified; omitting directory '{from}'"));
        }
        if is_inside(&to, from) || (exists(&to) && same_file(from, &to)) {
            return self.complain(&format!("cannot copy a directory, '{from}', into itself, '{to}'"));
        }
        self.tree(from, &to, &e);
    }
}

/// The sources and the destination of cp and mv, or the complaint about them already made.
fn sources_and_target(cmd: &str, o: &Opts) -> Result<(Vec<String>, String, bool), i32> {
    let mut paths = operands(&o.args);
    let as_file = o.any(&["T", "no-target-directory"]);
    if let Some(t) = o.val(&["t", "target-directory"]) {
        let dest = to_windows(t);
        if as_file {
            return Err(fail(cmd, "cannot combine --target-directory (-t) and --no-target-directory (-T)"));
        }
        if !is_dir(&dest) {
            let why = if exists(&dest) { "Not a directory" } else { "No such file or directory" };
            return Err(fail(cmd, &format!("target directory '{dest}': {why}")));
        }
        if paths.is_empty() {
            return Err(fail(cmd, "missing file operand"));
        }
        return Ok((paths, dest, true));
    }
    if paths.len() < 2 {
        let what = match paths.first() {
            Some(p) => format!("missing destination file operand after '{p}'"),
            None => "missing file operand".to_string(),
        };
        return Err(fail(cmd, &what));
    }
    let dest = paths.pop().unwrap_or_default();
    if as_file && paths.len() > 1 {
        return Err(fail(cmd, &format!("extra operand '{dest}'")));
    }
    let into = is_dir(&dest) && !as_file;
    if paths.len() > 1 && !into {
        return Err(fail(cmd, &format!("target '{dest}' is not a directory")));
    }
    Ok((paths, dest, into))
}

pub fn cp(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // the dates and attributes of files are always copied, so -p has no more to do than the folders
    let o = options!(
        cmd,
        tail,
        &["t", "target-directory", "S", "suffix", "backup?", "update?", "preserve?"],
        Numbers::Flags,
        "r R a recursive archive f force i interactive n no-clobber u v verbose b p d P no-dereference T no-target-directory"
    );
    let (sources, dest, into) = match sources_and_target(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let way = match InTheWay::new(cmd, &o, sources.len()) {
        Ok(v) => v,
        Err(code) => return code,
    };
    sh.fs_touched = true;
    let mut c = Copy {
        cmd,
        recursive: o.any(&["r", "R", "a", "recursive", "archive"]),
        force: o.any(&["f", "force"]),
        links: o.any(&["a", "archive", "d", "P", "no-dereference"]),
        dates: o.any(&["a", "archive", "p", "preserve"]),
        way,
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
                return Err("Permission denied (it is read-only; rm -f removes it)".to_string());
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

struct Remove<'a> {
    cmd: &'a str,
    force: bool,
    verbose: bool,
    ask: bool,
    out: Out,
    r: i32,
}

impl Remove<'_> {
    fn complain(&mut self, what: &str) {
        self.r = self.out.fail(self.cmd, what);
    }

    fn agreed(&mut self, what: &str, path: &str) -> bool {
        if !self.ask {
            return true;
        }
        self.out.flush();
        confirm(&format!("{}: {what} '{path}'? ", self.cmd))
    }

    /// One thing that is not a folder to go into. False when it is still there.
    fn one(&mut self, path: &str, e: &Entry, what: &str) -> bool {
        if !self.agreed(what, path) {
            return false;
        }
        match if e.is_dir() { remove_dir(path) } else { delete_file(path, self.force) } {
            Ok(()) => {
                if self.verbose {
                    self.out.line(&format!("removed {}'{path}'", if what.ends_with("directory") { "directory " } else { "" }));
                }
                true
            }
            Err(why) => {
                self.complain(&format!("cannot remove '{path}': {why}"));
                false
            }
        }
    }

    /// Delete a folder and everything in it. A link to a folder is removed as the link it is: what it
    /// points at is never entered. False when some of it is still there.
    fn tree(&mut self, path: &str, e: &Entry) -> bool {
        let entries = match list(path) {
            Ok(v) => v,
            Err(code) => {
                self.complain(&format!("cannot remove '{path}': {}", os_error(code)));
                return false;
            }
        };
        if !entries.is_empty() && !self.agreed("descend into directory", path) {
            return false;
        }
        let mut gone = true;
        for e in entries {
            if interrupted() {
                return false;
            }
            let p = child(path, &e.name);
            gone &= if e.is_dir() && !is_link(&p, e.attr) { self.tree(&p, &e) } else { self.one(&p, &e, kind_to_remove(&p, &e)) };
        }
        gone && self.one(path, e, "remove directory")
    }
}

/// Remove a folder that was made here, and what is in it.
pub fn remove_all(path: &str) {
    if let Some(e) = stat(path) {
        Remove { cmd: "rm", force: true, verbose: false, ask: false, out: Out::new(), r: 0 }.tree(path, &e);
    }
}

fn kind_to_remove(path: &str, e: &Entry) -> &'static str {
    if is_link(path, e.attr) {
        "remove symbolic link"
    } else if e.size == 0 {
        "remove regular empty file"
    } else {
        "remove regular file"
    }
}

/// `C:\` or `\\server\share`: the top of a volume.
fn is_root(path: &str) -> bool {
    let full = full_path(path);
    let t = full.trim_end_matches('\\');
    t.len() <= 2 || (t.starts_with("\\\\") && t[2..].split('\\').count() <= 2)
}

pub fn rm(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // --preserve-root is how it always is
    let o = options!(cmd, tail, &["interactive?"], Numbers::Flags, "r R recursive f force v verbose d dir i I preserve-root");
    // of these the last one given counts: `rm -if` does not ask, `rm -fi` does
    let choice = o.last(&["f", "force", "i", "I", "interactive"]);
    let force = matches!(choice, Some(("f" | "force", _)));
    let (each, once) = match choice {
        Some(("i", _) | ("interactive", None | Some("always" | "yes"))) => (true, false),
        Some(("I", _) | ("interactive", Some("once"))) => (false, true),
        Some(("interactive", Some(v))) if !matches!(v, "never" | "no" | "none") => {
            return fail(cmd, &format!("invalid argument '{v}' for '--interactive'"));
        }
        _ => (false, false),
    };
    let (recursive, empty_dirs) = (o.any(&["r", "R", "recursive"]), o.any(&["d", "dir"]));
    let paths = operands(&o.args);
    if paths.is_empty() {
        return if force { 0 } else { fail(cmd, "missing operand") };
    }
    if once && (recursive || paths.len() > 3) {
        let what = if paths.len() == 1 { "argument" } else { "arguments" };
        if !confirm(&format!("{cmd}: remove {} {what}{}? ", paths.len(), if recursive { " recursively" } else { "" })) {
            return 0;
        }
    }
    sh.fs_touched = true;
    let mut x = Remove { cmd, force, verbose: o.any(&["v", "verbose"]), ask: each, out: Out::new(), r: 0 };
    for p in &paths {
        if interrupted() {
            break;
        }
        if matches!(base_name(p), "." | "..") {
            x.complain(&format!("refusing to remove '.' or '..' directory: skipping '{p}'"));
            continue;
        }
        // link\ would be what the link points at
        let p = bare(p);
        let Some(e) = stat(p) else {
            if !force {
                x.complain(&format!("cannot remove '{p}': No such file or directory"));
            }
            continue;
        };
        if !e.is_dir() || is_link(p, e.attr) {
            x.one(p, &e, kind_to_remove(p, &e));
        } else if recursive && is_root(p) {
            x.complain(&format!("it is dangerous to operate recursively on '{p}' (the top of a drive): refused"));
        } else if recursive {
            x.tree(p, &e);
        } else if empty_dirs {
            x.one(p, &e, "remove directory");
        } else {
            x.complain(&format!("cannot remove '{p}': Is a directory"));
        }
    }
    x.r
}

const ERROR_NOT_SAME_DEVICE: u32 = 17;

/// Move one thing to another drive, where it cannot just get a new name: a copy, and then the old one goes.
/// What cannot be copied whole stays where it is.
fn move_across(cmd: &str, from: &str, to: &str, e: &Entry) -> Result<(), String> {
    if is_link(from, e.attr) {
        copy_link(from, to, e.is_dir())?;
        return if e.is_dir() { remove_dir(from) } else { delete_file(from, true) };
    }
    if !e.is_dir() {
        let flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED;
        return if unsafe { MoveFileExW(w(from).as_ptr(), w(to).as_ptr(), flags) } != 0 { Ok(()) } else { Err(os_error(last_error())) };
    }
    let way = InTheWay { ask: false, skip: false, update: false, backup: Keep::No, suffix: String::new(), made: None };
    let mut c = Copy { cmd, recursive: true, force: true, links: true, dates: true, way, verbose: false, out: Out::new(), r: 0 };
    c.tree(from, to, e);
    if c.r != 0 || interrupted() {
        return Err(format!("not all of it could be copied; '{from}' is left as it is"));
    }
    let mut x = Remove { cmd, force: true, verbose: false, ask: false, out: Out::new(), r: 0 };
    if x.tree(from, e) {
        Ok(())
    } else {
        Err(format!("it is copied, but not all of '{from}' could be removed"))
    }
}

pub fn mv(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // --strip-trailing-slashes is how it always is
    let o = options!(
        cmd,
        tail,
        &["t", "target-directory", "S", "suffix", "backup?", "update?"],
        Numbers::Flags,
        "f force i interactive n no-clobber u v verbose b T no-target-directory strip-trailing-slashes"
    );
    let (sources, dest, into) = match sources_and_target(cmd, &o) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let mut way = match InTheWay::new(cmd, &o, sources.len()) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let force = matches!(o.last(&["i", "interactive", "n", "no-clobber", "f", "force"]), Some(("f" | "force", _)));
    let verbose = o.any(&["v", "verbose"]);
    sh.fs_touched = true;
    let mut out = Out::new();
    let mut r = 0;
    for from in &sources {
        if interrupted() {
            break;
        }
        out.flush();
        // link\ would be what the link points at
        let from = bare(from);
        match move_one(cmd, from, &dest, into, force, &way) {
            Ok(None) => {}
            Ok(Some((to, aside))) => {
                way.note(&to);
                if verbose {
                    let backup = aside.map_or(String::new(), |a| format!(" (backup: '{a}')"));
                    out.line(&format!("renamed {}{backup}", quoted_pair(from, &to)));
                }
            }
            Err(why) => r = out.fail(cmd, &why),
        }
    }
    r
}

/// Where something went, and the backup of what was there.
type Moved = (String, Option<String>);

/// Move one thing. `None`: what was in its way was to stay.
fn move_one(cmd: &str, from: &str, dest: &str, into: bool, force: bool, way: &InTheWay) -> Result<Option<Moved>, String> {
    let e = stat(from).ok_or(format!("cannot stat '{from}': No such file or directory"))?;
    let folder = e.is_dir() && !is_link(from, e.attr);
    // renaming a folder to itself in other capitals is a rename, not a move into itself
    let to = if into && !same_path(from, dest) { child(dest, base_name(from)) } else { dest.to_string() };
    if matches!(base_name(from), "." | "..") {
        return Err(format!("cannot move '{from}' to '{to}': Device or resource busy"));
    }
    if !e.is_dir() && to.ends_with('\\') {
        return Err(format!("cannot move '{from}' to '{to}': Not a directory"));
    }
    let to = bare(&to).to_string();
    let same = same_path(from, &to);
    if same && base_name(from) == base_name(&to) {
        return Err(format!("'{from}' and '{to}' are the same file"));
    }
    if !same && folder && is_inside(&to, from) {
        return Err(format!("cannot move '{from}' to a subdirectory of itself, '{to}'"));
    }
    let mut aside = None;
    let mut read_only = None;
    let mut emptied = false;
    if let Some(old) = stat(&to).filter(|_| !same) {
        // one name reached through two folders; two names of one file are no such thing
        if identity(from, true).zip(identity(&to, true)).is_some_and(|(a, b)| a.0 == b.0 && a.1 == 1) {
            return Err(format!("'{from}' and '{to}' are the same file"));
        }
        if !way.may_go(cmd, from, &e, &to, &old)? {
            return Ok(None);
        }
        let protected = old.attr & FILE_ATTRIBUTE_READONLY != 0 && !old.is_dir();
        if protected && !force && !way.ask {
            if !io::is_console(io::stdin()) {
                return Err(format!("cannot move '{from}' to '{to}': Permission denied (it is read-only; -f replaces it)"));
            }
            if !confirm(&format!("{cmd}: replace '{to}', which is read-only? ")) {
                return Ok(None);
            }
        }
        if old.is_dir() && (!folder || is_link(&to, old.attr)) {
            return Err(format!("cannot overwrite directory '{to}' with '{from}'"));
        }
        if folder && !old.is_dir() {
            return Err(format!("cannot overwrite non-directory '{to}' with directory '{from}'"));
        }
        aside = way.put_aside(from, &to)?;
        if aside.is_none() && old.is_dir() {
            // only an empty folder gives way
            remove_dir(&to).map_err(|why| format!("cannot move '{from}' to '{to}': {why}"))?;
            emptied = true;
        } else if aside.is_none() && protected {
            unsafe { SetFileAttributesW(w(&to).as_ptr(), old.attr & !FILE_ATTRIBUTE_READONLY) };
            read_only = Some(old.attr);
        }
    }
    let done = if unsafe { MoveFileExW(w(from).as_ptr(), w(&to).as_ptr(), MOVEFILE_REPLACE_EXISTING) } != 0 {
        Ok(())
    } else {
        // a folder that is in use stays where it is; only another drive calls for a copy
        match last_error() {
            ERROR_NOT_SAME_DEVICE => move_across(cmd, from, &to, &e),
            code => Err(os_error(code)),
        }
    };
    if let Err(why) = done {
        // what was there is put back
        unsafe {
            if let Some(a) = aside.filter(|_| !exists(&to)) {
                MoveFileExW(w(&a).as_ptr(), w(&to).as_ptr(), 0);
            }
            if let Some(a) = read_only {
                SetFileAttributesW(w(&to).as_ptr(), a);
            }
            if emptied {
                CreateDirectoryW(w(&to).as_ptr(), null());
            }
        }
        return Err(format!("cannot move '{from}' to '{to}': {why}"));
    }
    Ok(Some((to, aside)))
}

pub fn mkdir(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["m", "mode"], Numbers::Flags, "p parents v verbose");
    let mode = o.val(&["m", "mode"]);
    if let Some(m) = mode.filter(|m| write_bit(m).is_err()) {
        return fail(cmd, &format!("invalid mode '{m}'"));
    }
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
            continue;
        }
        // 700: for nobody else. The other modes are what a new folder has anyway
        if mode.and_then(others_bit) == Some(false) && is_dir(p) && !set_private(p, true, true) {
            r = out.fail(cmd, &format!("cannot set permissions of '{p}': the access list could not be changed"));
        }
    }
    r
}

/// Set when something was last read and changed, whichever of the two is given.
fn set_times(path: &str, access: Option<u64>, modify: Option<u64>, create: bool) -> Result<(), u32> {
    let (a, m) = (access.map(FILETIME::from_u64), modify.map(FILETIME::from_u64));
    let pointer = |t: &Option<FILETIME>| t.as_ref().map_or(null(), |t| t as *const FILETIME);
    unsafe {
        // FILE_WRITE_ATTRIBUTES; backup semantics so that folders work too
        let h = CreateFileW(
            w(path).as_ptr(),
            0x100,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            if create { OPEN_ALWAYS } else { OPEN_EXISTING },
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_BACKUP_SEMANTICS,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let ok = SetFileTime(h, null(), pointer(&a), pointer(&m)) != 0;
        let code = last_error();
        CloseHandle(h);
        if ok {
            Ok(())
        } else {
            Err(code)
        }
    }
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
    super::sys::when_exactly(&format!("{year}-{}-{} {}:{}:{secs}", &rest[..2], &rest[2..4], &rest[4..6], &rest[6..8]), false)
}

pub fn touch(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -f means nothing to GNU's touch either
    let o = options!(cmd, tail, &["r", "reference", "d", "date", "t", "time"], Numbers::Flags, "a m c no-create f");
    let stamp = if let Some(reference) = o.val(&["r", "reference"]) {
        match stat(&to_windows(reference)) {
            Some(e) => (e.atime, e.mtime),
            None => return fail(cmd, &format!("failed to get attributes of '{reference}': No such file or directory")),
        }
    } else if let Some(text) = o.val(&["d", "date"]) {
        // whatever date -d understands: 2024-05-01, "2 days ago", yesterday, @seconds
        match super::sys::when_exactly(text, false) {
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
    let (mut access, mut modify) = (o.has("a"), o.has("m"));
    match o.val(&["time"]) {
        None => {}
        Some("access" | "atime" | "use") => access = true,
        Some("modify" | "mtime") => modify = true,
        Some(v) => return fail(cmd, &format!("invalid argument '{v}' for '--time'")),
    }
    if !access && !modify {
        (access, modify) = (true, true);
    }
    let no_create = o.any(&["c", "no-create"]);
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing file operand");
    }
    sh.fs_touched = true;
    let mut r = 0;
    for p in paths {
        if let Err(code) = set_times(&p, access.then_some(stamp.0), modify.then_some(stamp.1), !no_create) {
            if !(no_create && matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)) {
                r = fail(cmd, &format!("cannot touch '{p}': {}", os_error(code)));
            }
        }
    }
    r
}

pub fn ln(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(
        cmd,
        tail,
        &["t", "target-directory"],
        Numbers::Flags,
        "s symbolic f force i interactive n no-dereference T no-target-directory v verbose"
    );
    let mut paths = operands(&o.args);
    let folder_given = o.val(&["t", "target-directory"]);
    let (as_file, keep_link) = (o.any(&["T", "no-target-directory"]), o.any(&["n", "no-dereference"]));
    let dest = match folder_given {
        Some(d) => to_windows(d),
        // `ln -s target`: here, under the same name
        None if paths.len() == 1 && !as_file => ".".to_string(),
        None => paths.pop().unwrap_or_default(),
    };
    if paths.is_empty() {
        return fail(cmd, "missing file operand");
    }
    let into = !as_file && attrs(&dest).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY != 0 && !(keep_link && is_link(&dest, a)));
    if !into && (folder_given.is_some() || paths.len() > 1) {
        return fail(cmd, &format!("target '{dest}' is not a directory"));
    }
    sh.fs_touched = true;
    let (symbolic, verbose) = (o.any(&["s", "symbolic"]), o.any(&["v", "verbose"]));
    let replace = o.last(&["f", "force", "i", "interactive"]).map(|(n, _)| !n.starts_with('i'));
    let mut made = HashSet::new();
    let mut out = Out::new();
    let mut r = 0;
    for target in &paths {
        let link = if into { child(&dest, base_name(target)) } else { bare(&dest).to_string() };
        if !made.insert(path_key(&link)) {
            r = out.fail(cmd, &format!("will not overwrite just-created '{link}' with '{target}'"));
            continue;
        }
        match make_link(cmd, target, &link, symbolic, replace) {
            Ok(true) if verbose => out.line(&format!("'{link}' {} '{target}'", if symbolic { "->" } else { "=>" })),
            Ok(_) => {}
            Err(why) => r = out.fail(cmd, &why),
        }
    }
    r
}

/// `replace`: what is to become of something that has the name already. `None`, an error; otherwise it is
/// replaced, at once or after a question. It goes only when the new link is there to take its place.
fn make_link(cmd: &str, target: &str, link: &str, symbolic: bool, replace: Option<bool>) -> Result<bool, String> {
    let wrong = |why: String| format!("failed to create {} link '{link}' -> '{target}': {why}", if symbolic { "symbolic" } else { "hard" });
    if !symbolic {
        let a = attrs(target).ok_or(format!("failed to access '{target}': No such file or directory"))?;
        if a & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return Err(format!("'{target}': hard link not allowed for directory"));
        }
    }
    // a relative target is relative to where the link is, as on Unix
    let from_link = if target.contains(':') || target.starts_with('\\') {
        target.to_string()
    } else {
        join(link.rsplit_once('\\').map_or("", |x| x.0), target)
    };
    let old = attrs(link);
    if let Some(a) = old {
        let at_once = replace.ok_or_else(|| wrong("File exists".to_string()))?;
        if same_path(if symbolic { &from_link } else { target }, link) {
            return Err(format!("'{target}' and '{link}' are the same file"));
        }
        if a & FILE_ATTRIBUTE_DIRECTORY != 0 && !is_link(link, a) {
            return Err(format!("'{link}': cannot overwrite directory"));
        }
        if !at_once && !confirm(&format!("{cmd}: replace '{link}'? ")) {
            return Ok(false);
        }
        if !symbolic && identity(target, true).zip(identity(link, true)).is_some_and(|(x, y)| x.0 == y.0) {
            // the two are one file already
            return Ok(true);
        }
    }
    let name = if old.is_some() { beside(link) } else { link.to_string() };
    let folder = symbolic && is_dir(&from_link);
    if symbolic {
        make_symlink(&name, target, folder).map_err(|code| wrong(link_error(code)))?;
    } else if unsafe { CreateHardLinkW(w(&name).as_ptr(), w(target).as_ptr(), null_mut()) } == 0 {
        return Err(wrong(os_error(last_error())));
    }
    let Some(a) = old else { return Ok(true) };
    // a link to a folder is not replaced by a move: it has to go first
    let cleared = if a & FILE_ATTRIBUTE_DIRECTORY != 0 { remove_dir(link) } else { Ok(()) };
    let moved = cleared.and_then(|()| {
        if a & FILE_ATTRIBUTE_READONLY != 0 {
            unsafe { SetFileAttributesW(w(link).as_ptr(), a & !FILE_ATTRIBUTE_READONLY) };
        }
        if unsafe { MoveFileExW(w(&name).as_ptr(), w(link).as_ptr(), MOVEFILE_REPLACE_EXISTING) } != 0 {
            Ok(())
        } else {
            Err(os_error(last_error()))
        }
    });
    if let Err(why) = moved {
        let _ = if folder { remove_dir(&name) } else { delete_file(&name, false) };
        return Err(wrong(why));
    }
    Ok(true)
}

pub fn stat_cmd(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["c", "format", "printf"], Numbers::Flags, "L dereference");
    // --printf carries out the escapes in its format and adds no line end; -c does neither
    let format = o.last(&["c", "format", "printf"]).map(|(name, f)| {
        let f = f.unwrap_or_default();
        if name == "printf" {
            (super::text::unescape(f), false)
        } else {
            (f.to_string(), true)
        }
    });
    if let Some((f, _)) = &format {
        let c: Vec<char> = f.chars().collect();
        let mut i = 0;
        while let Some(at) = c[i..].iter().position(|ch| *ch == '%') {
            i += at + 1;
            i += c[i..].iter().take_while(|ch| ch.is_ascii_digit() || matches!(ch, '-' | '.')).count();
            match c.get(i) {
                Some('n' | 'N' | 's' | 'b' | 'B' | 'o' | 'F' | 'a' | 'A' | 'f' | 'U' | 'G' | 'h' | 'i' | 'x' | 'y' | 'z' | 'w') => {}
                Some('X' | 'Y' | 'Z' | 'W' | '%') => {}
                Some(other) => return fail(cmd, &format!("%{other}: there is nothing of that kind to show here")),
                None => return fail(cmd, "a % at the end of the format"),
            }
            i += 1;
        }
    }
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing operand");
    }
    let mut accounts = Accounts::new();
    let mut out = Out::new();
    let mut r = 0;
    for p in paths {
        let real = exact(&p);
        let Some(mut e) = stat(&real) else {
            r = out.fail(cmd, &format!("cannot stat '{p}': No such file or directory"));
            continue;
        };
        let mut target = if e.attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 { reparse_target(&real).map(|t| t.1) } else { None };
        if let (true, Some(_)) = (o.any(&["L", "dereference"]), &target) {
            use std::os::windows::fs::MetadataExt;
            match std::fs::metadata(&*real) {
                Ok(m) => {
                    (e.attr, e.size, e.mtime, e.atime, e.ctime) =
                        (m.file_attributes(), m.file_size(), m.last_write_time(), m.last_access_time(), m.creation_time());
                    target = None;
                }
                Err(_) => {
                    r = out.fail(cmd, &format!("cannot stat '{p}': No such file or directory"));
                    continue;
                }
            }
        }
        let i = info(&real, &mut accounts);
        let (kind, bits) = mode(e.attr, &p, target.is_some());
        let kind_name = match kind {
            'l' => "symbolic link",
            'd' => "directory",
            _ if e.size == 0 => "regular empty file",
            _ => "regular file",
        };
        let blocks = e.size.div_ceil(4096) * 8;
        let change = if i.change != 0 { i.change } else { e.mtime };
        let Some((format, line)) = &format else {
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
                    ("Owner", i.owner.clone()),
                    ("Group", i.group.clone()),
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
        let mut chars = format.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.text(c.encode_utf8(&mut [0; 4]));
                continue;
            }
            let mut width = String::new();
            while let Some(c) = chars.next_if(|c| c.is_ascii_digit() || matches!(c, '-' | '.')) {
                width.push(c);
            }
            let text = match chars.next().unwrap_or('%') {
                'n' => p.clone(),
                'N' => match &target {
                    Some(t) => format!("'{p}' -> '{t}'"),
                    None => format!("'{p}'"),
                },
                's' => e.size.to_string(),
                'b' => blocks.to_string(),
                'B' => "512".to_string(),
                'o' => "4096".to_string(),
                'F' => kind_name.to_string(),
                'a' => format!("{bits:o}"),
                'A' => mode_text(kind, bits),
                // the kind of file and its permissions as one number, in hexadecimal
                'f' => format!(
                    "{:x}",
                    bits | match kind {
                        'l' => 0o120000,
                        'd' => 0o040000,
                        _ => 0o100000,
                    }
                ),
                'U' => i.owner.clone(),
                'G' => i.group.clone(),
                'h' => i.links.to_string(),
                'i' => i.index.to_string(),
                'x' => full_stamp(e.atime),
                'y' => full_stamp(e.mtime),
                'z' => full_stamp(change),
                'w' => full_stamp(e.ctime),
                'X' => unix_secs(e.atime).to_string(),
                'Y' => unix_secs(e.mtime).to_string(),
                'Z' => unix_secs(change).to_string(),
                'W' => unix_secs(e.ctime).to_string(),
                _ => "%".to_string(),
            };
            padded(&mut out, &width, &text);
        }
        if *line {
            out.bytes(b"\r\n");
        }
    }
    r
}

/// Text in a field as `%-10.3s` asks for it: `width` is what stands between the % and the letter.
fn padded(out: &mut Out, width: &str, text: &str) {
    let (left, width) = width.strip_prefix('-').map_or((false, width), |w| (true, w));
    let (width, most) = width.split_once('.').unwrap_or((width, ""));
    let text: String = text.chars().take(most.parse().unwrap_or(usize::MAX)).collect();
    let pad = width.parse::<usize>().unwrap_or(0).saturating_sub(terminal::width(&text));
    if !left {
        out.fill(b' ', pad);
    }
    out.text(&text);
    if left {
        out.fill(b' ', pad);
    }
}

struct Du<'a> {
    cmd: &'a str,
    all: bool,
    max_depth: usize,
    unit: u64,
    /// what stands after each size: `M` for `-BM`
    suffix: String,
    human: bool,
    /// each folder without the folders in it
    separate: bool,
    /// less than this (or more, when it is negative) is not worth a line
    threshold: i64,
    exclude: Vec<String>,
    /// what ends a line
    end: &'static [u8],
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
        let (size, least) = (i64::try_from(bytes).unwrap_or(i64::MAX), self.threshold);
        if if least < 0 { size > -least } else { size < least } {
            return;
        }
        let size = if self.human { human(bytes) } else { format!("{}{}", bytes.div_ceil(self.unit), self.suffix) };
        if let Some(p) = self.theme {
            self.out.line(&format!("  {}{:>11}{}  {}", p.accent, size, p.off, terminal::safe(path)));
        } else {
            self.out.text(&format!("{size}\t{path}"));
            self.out.bytes(self.end);
        }
    }

    fn left_out(&self, path: &str, name: &str) -> bool {
        self.exclude.iter().any(|p| wild_str(p, name, true) || wild_str(p, &path.replace('\\', "/"), true))
    }

    /// The bytes of everything under a folder; links to folders are counted as nothing and not entered.
    fn walk(&mut self, dir: &str, depth: usize) -> u64 {
        let entries = match list(&exact(dir)) {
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
            if self.left_out(&p, &e.name) {
                continue;
            }
            let real = exact(&p);
            if e.is_dir() {
                if !is_link(&real, e.attr) {
                    let inner = self.walk(&p, depth + 1);
                    total += if self.separate { 0 } else { inner };
                }
            } else {
                let room = self.room(&real, &e);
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

/// A size to count in, as `-B` takes it: a number of bytes with or without a unit (`512`, `4K`, `1kB`), or the
/// unit alone, which is then written after every size (`M`).
fn block_size(text: &str) -> Option<(u64, String)> {
    let plain = text.starts_with(|c: char| c.is_ascii_digit());
    let unit = count(&if plain { text.to_string() } else { format!("1{text}") }).filter(|n| *n > 0)?;
    Some((unit, if plain { String::new() } else { text.to_string() }))
}

pub fn du(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -x: a folder that is on another drive is a link here, and links are not entered. -P: nor followed.
    let o = options!(
        cmd,
        tail,
        &["d", "max-depth", "B", "block-size", "t", "threshold", "exclude", "files0-from"],
        Numbers::Flags,
        "a all s summarize h human-readable b bytes apparent-size c total k m S separate-dirs 0 null x one-file-system P no-dereference"
    );
    let depth = match o.val(&["d", "max-depth"]).map(|v| (v, v.parse::<usize>())) {
        None => None,
        Some((_, Ok(d))) => Some(d),
        Some((v, Err(_))) => return fail(cmd, &format!("invalid maximum depth '{v}'")),
    };
    let (all, summary) = (o.any(&["a", "all"]), o.any(&["s", "summarize"]));
    if all && summary {
        return fail(cmd, "cannot both summarize and show all entries");
    }
    if let (true, Some(d)) = (summary, depth.filter(|d| *d > 0)) {
        return fail(cmd, &format!("summarizing conflicts with --max-depth={d}"));
    }
    let apparent = o.any(&["b", "bytes", "apparent-size"]);
    // the last of the units that were asked for
    let (unit, suffix) = match o.last(&["b", "bytes", "k", "m", "B", "block-size"]) {
        None | Some(("k", _)) => (1024, String::new()),
        Some(("b" | "bytes", _)) => (1, String::new()),
        Some(("m", _)) => (1 << 20, String::new()),
        Some((_, v)) => match block_size(v.unwrap_or_default()) {
            Some(size) => size,
            None => return fail(cmd, &format!("invalid --block-size argument '{}'", v.unwrap_or_default())),
        },
    };
    let threshold = match o.val(&["t", "threshold"]) {
        None => 0,
        Some(v) => match count(v.strip_prefix('-').unwrap_or(v)).and_then(|n| i64::try_from(n).ok()) {
            Some(n) if v.starts_with('-') => -n,
            Some(n) => n,
            None => return fail(cmd, &format!("invalid --threshold argument '{v}'")),
        },
    };
    let mut d = Du {
        cmd,
        all,
        max_depth: if summary { 0 } else { depth.unwrap_or(usize::MAX) },
        unit,
        suffix,
        human: o.any(&["h", "human-readable"]),
        separate: o.any(&["S", "separate-dirs"]),
        threshold,
        exclude: o.vals(&["exclude"]).into_iter().map(|p| p.replace('\\', "/")).collect(),
        end: if o.any(&["0", "null"]) { b"\0" } else { b"\r\n" },
        apparent,
        cluster: 4096,
        theme: (terminal::styled() && !o.any(&["0", "null"])).then(|| Palette::new(crate::dress::colour())),
        out: Out::new(),
        r: 0,
    };
    let mut paths = operands(&o.args);
    if let Some(list) = o.val(&["files0-from"]) {
        if !paths.is_empty() {
            return fail(cmd, &format!("extra operand '{}': files are named with --files0-from or one by one", paths[0]));
        }
        paths = match names_from(list) {
            Ok(names) => names,
            Err(e) => return fail(cmd, &e),
        };
    } else if paths.is_empty() {
        paths.push(".".to_string());
    }
    let mut grand = 0;
    for p in &paths {
        let real = exact(p);
        d.cluster = cluster_size(&real);
        match stat(&real) {
            None => d.r = d.out.fail(cmd, &format!("cannot access '{p}': No such file or directory")),
            Some(e) if e.is_dir() => grand += d.walk(p, 0),
            Some(e) => {
                let room = d.room(&real, &e);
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
    // -P: the output is in one line for each drive as it is. -a: there are no drives that are left out.
    let o = options!(
        cmd,
        tail,
        &["B", "block-size", "t", "type", "x", "exclude-type"],
        Numbers::Flags,
        "h human-readable T print-type k m l local total P portability a all"
    );
    let (human_sizes, kinds) = (o.any(&["h", "human-readable"]), o.any(&["T", "print-type"]));
    let (unit, suffix) = match o.last(&["k", "m", "B", "block-size"]) {
        None | Some(("k", _)) => (1024, "K".to_string()),
        Some(("m", _)) => (1 << 20, "M".to_string()),
        Some((_, v)) => match block_size(v.unwrap_or_default()) {
            Some((unit, suffix)) => (unit, if suffix.is_empty() { v.unwrap_or_default().to_string() } else { suffix }),
            None => return fail(cmd, &format!("invalid --block-size argument '{}'", v.unwrap_or_default())),
        },
    };
    let mut out = Out::new();
    let mut r = 0;
    // what is to be shown: a drive, or the share a path is on
    let mut roots: Vec<String> = Vec::new();
    let named = operands(&o.args);
    for p in &named {
        if !exists(&exact(p)) {
            r = out.fail(cmd, &format!("{p}: No such file or directory"));
            continue;
        }
        let full = full_path(p);
        let root = match full.strip_prefix("\\\\") {
            Some(share) => format!("\\\\{}\\", share.split('\\').take(2).collect::<Vec<_>>().join("\\")),
            None => format!("{}:\\", full.chars().next().unwrap_or('C').to_ascii_uppercase()),
        };
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    if named.is_empty() {
        let drives = unsafe { GetLogicalDrives() };
        roots = (0..26u8).filter(|k| drives & (1 << k) != 0).map(|k| format!("{}:\\", char::from(b'A' + k))).collect();
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let styled = terminal::styled();
    let mut head = vec!["Filesystem".to_string()];
    if kinds {
        head.push("Type".to_string());
    }
    let blocks = format!("1{suffix}-blocks");
    head.extend(
        if human_sizes { ["Size", "Used", "Avail", "Use%", "Mounted on"] } else { [&blocks, "Used", "Available", "Use%", "Mounted on"] }
            .map(str::to_string),
    );
    rows.push(head);
    let mut sums = [0u64; 3];
    for root in &roots {
        let wide = w(root);
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        // 4: a drive on another machine
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if o.any(&["l", "local"]) && kind == 4 {
            continue;
        }
        // a drive with nothing in it (an empty card reader) has no size to show
        if kind <= 1 || unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) } == 0 {
            if !named.is_empty() {
                r = out.fail(cmd, &format!("{root}: {}", os_error(last_error())));
            }
            continue;
        }
        let (mut label, mut fs) = ([0u16; 64], [0u16; 32]);
        unsafe { GetVolumeInformationW(wide.as_ptr(), label.as_mut_ptr(), 64, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), 32) };
        let fs = from_w(&fs).to_lowercase();
        let of_kind = |names: &[&str]| o.vals(names).iter().any(|k| k.eq_ignore_ascii_case(&fs));
        if (o.any(&["t", "type"]) && !of_kind(&["t", "type"])) || of_kind(&["x", "exclude-type"]) {
            continue;
        }
        let used = total - free;
        for (sum, n) in sums.iter_mut().zip([total, used, avail]) {
            *sum = sum.saturating_add(n);
        }
        let mut row = vec![root.trim_end_matches('\\').to_string()];
        if kinds {
            row.push(fs);
        }
        row.extend([total.to_string(), used.to_string(), avail.to_string(), String::new(), root.clone()]);
        rows.push(row);
    }
    if o.has("total") {
        let mut row = vec!["total".to_string()];
        if kinds {
            row.push("-".to_string());
        }
        row.extend(sums.map(|n| n.to_string()));
        row.extend([String::new(), "-".to_string()]);
        rows.push(row);
    }
    // the numbers as they are shown, and how full each is
    let k = usize::from(kinds);
    for row in rows.iter_mut().skip(1) {
        let n: Vec<u64> = row[k + 1..k + 4].iter().map(|c| c.parse().unwrap_or(0)).collect();
        let (used, avail) = (n[1], n[2]);
        let capacity = used as u128 + avail as u128;
        row[k + 4] = if capacity == 0 {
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
        for (cell, n) in row[k + 1..k + 4].iter_mut().zip(n) {
            *cell = if human_sizes { human(n) } else { n.div_ceil(unit).to_string() };
        }
    }
    if rows.len() == 1 {
        // nothing but a heading is no answer
        return r.max(1);
    }
    if styled {
        let labels: Vec<_> = rows[0].iter().map(String::as_str).collect();
        let title = if human_sizes { "Disk usage".to_string() } else { format!("Disk usage ({suffix}iB)") };
        Grid { title: &title, labels: &labels, numeric: &[k + 1, k + 2, k + 3, k + 4], accent: k + 3, usage: Some(k + 4) }
            .render(&mut out, &rows[1..]);
        return r;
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
    r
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
    Matches(Box<Regex>),
    Type(String),
    Size(Cmp, i64, u64),
    /// the age of the `a`ccess, the `m`odification, the `c`hange, in units of this many seconds
    Age(char, Cmp, i64, i64),
    /// one of those times, or `B` when it was made, is later than this
    Newer(char, u64),
    /// permissions: how to compare (`=` all of them, `-` at least these, `/` any of these), and which
    Perm(char, u32),
    Empty,
    Not(Box<Test>),
    /// all of these, tried from the left: a list, so that a long row of tests is not a deep tree
    And(Vec<Test>),
    Or(Vec<Test>),
    Print,
    Print0,
    Printf(Vec<Piece>),
    List,
    Delete,
    Exec {
        words: Vec<Arg>,
        /// in the folder the thing is in
        there: bool,
        ask: bool,
    },
    /// `-exec ... +`: which batch of paths this one adds to
    ExecAll(usize),
    Prune,
    Quit,
}

/// A part of what `-printf` writes: text as it is, or something about the file, with the width in front of
/// it and the letter after a `T`, `A` or `C`.
enum Piece {
    Text(String),
    Field(String, char, char),
}

/// `%p %5s %TY\n` taken apart.
fn printf_pieces(format: &str) -> Result<Vec<Piece>, String> {
    let mut out = Vec::new();
    let mut text = String::new();
    let format = super::text::unescape(format);
    let mut it = format.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            text.push(c);
            continue;
        }
        let mut width = String::new();
        while let Some(c) = it.next_if(|c| c.is_ascii_digit() || matches!(c, '-' | '.')) {
            width.push(c);
        }
        let kind = it.next().ok_or("a % at the end of -printf")?;
        match kind {
            '%' => text.push('%'),
            'p' | 'f' | 'h' | 'P' | 'H' | 's' | 'd' | 'y' | 'm' | 'M' | 'u' | 'g' | 'n' | 'i' | 'l' | 'k' | 'b' | 't' | 'a' | 'c' | 'T'
            | 'A' | 'C' => {
                let of_time =
                    if matches!(kind, 'T' | 'A' | 'C') { it.next().ok_or("a time without a letter after it in -printf")? } else { ' ' };
                out.push(Piece::Text(std::mem::take(&mut text)));
                out.push(Piece::Field(width, kind, of_time));
            }
            other => return Err(format!("unrecognized format directive `%{other}' in -printf")),
        }
    }
    out.push(Piece::Text(text));
    Ok(out)
}

/// The permissions `-perm` is given: 644, u+w, a=r.
fn permissions(spec: &str) -> Option<u32> {
    if !spec.is_empty() && spec.chars().all(|c| ('0'..='7').contains(&c)) {
        return u32::from_str_radix(spec, 8).ok().filter(|b| *b <= 0o7777);
    }
    let mut bits = 0;
    for clause in spec.split(',') {
        let (who, rest) = clause.split_at(clause.find(['+', '-', '='])?);
        let one = rest[1..].chars().try_fold(0, |b, c| Some(b | 1 << "xwr".find(c)?))?;
        let mut all = 0;
        for (place, letter) in ["o", "g", "u"].iter().enumerate() {
            if who.is_empty() || who.contains(['a']) || who.contains(letter) {
                all |= one << (3 * place);
            }
        }
        if who.chars().any(|c| !"ugoa".contains(c)) {
            return None;
        }
        bits = if rest.starts_with('-') { bits & !all } else { bits | all };
    }
    Some(bits)
}

/// The paths for one `-exec ... +`.
struct Batch {
    words: Vec<Arg>,
    there: bool,
    /// the path, and where the thing really is
    found: Vec<(String, String)>,
}

/// How many brackets may stand inside one another in an expression of `find`.
const DEEPEST: usize = 50;

struct Expr<'a> {
    t: &'a [Arg],
    i: usize,
    acts: bool,
    depth_first: bool,
    /// `-depth` was written, and not only called for by `-delete`
    depth_said: bool,
    deletes: bool,
    prunes: bool,
    max_depth: usize,
    min_depth: usize,
    batches: Vec<Batch>,
    /// how many brackets are open
    nested: usize,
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
        let mut any = vec![self.and()?];
        while self.eat(&["-o", "-or"]) {
            any.push(self.and()?);
        }
        Ok(if any.len() == 1 { any.remove(0) } else { Test::Or(any) })
    }

    fn and(&mut self) -> Result<Test, String> {
        let mut all = vec![self.not()?];
        loop {
            self.eat(&["-a", "-and"]);
            if matches!(self.peek(), None | Some(")" | "\\)" | "-o" | "-or")) {
                return Ok(if all.len() == 1 { all.remove(0) } else { Test::And(all) });
            }
            all.push(self.not()?);
        }
    }

    fn not(&mut self) -> Result<Test, String> {
        // a row of them is counted and not climbed: two undo each other
        let mut turned = false;
        while self.eat(&["!", "-not"]) {
            turned = !turned;
        }
        let test = self.primary()?;
        Ok(if turned { Test::Not(Box::new(test)) } else { test })
    }

    fn primary(&mut self) -> Result<Test, String> {
        let word = self.value("find")?;
        let bad = |what: &str, v: &str| format!("invalid argument `{v}' to `{what}'");
        Ok(match word.as_str() {
            "(" | "\\(" => {
                // brackets inside brackets are read by this calling itself, and the stack has an end
                self.nested += 1;
                if self.nested > DEEPEST {
                    return Err(format!("more than {DEEPEST} brackets inside one another"));
                }
                let inner = self.or()?;
                if !self.eat(&[")", "\\)"]) {
                    return Err("missing closing `)'".to_string());
                }
                self.nested -= 1;
                inner
            }
            // names are matched the way the file system holds them: capitals do not matter
            "-name" | "-iname" => Test::Name(self.value(&word)?.chars().collect()),
            "-path" | "-ipath" | "-wholename" | "-iwholename" => Test::Path(self.value(&word)?.replace('/', "\\").chars().collect()),
            "-regex" | "-iregex" => Test::Matches(Box::new(Regex::new(&self.value(&word)?, true, true)?.anchored())),
            "-type" => {
                let v = self.value(&word)?;
                // there are no devices, pipes or sockets to find, but asking is no mistake
                if v.split(',').all(|t| matches!(t, "f" | "d" | "l" | "b" | "c" | "p" | "s")) {
                    Test::Type(v)
                } else {
                    return Err(bad(&word, &v));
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
            "-mtime" | "-mmin" | "-atime" | "-amin" | "-ctime" | "-cmin" => {
                let (cmp, v) = self.count(&word)?;
                let unit = if word.ends_with("time") { 86400 } else { 60 };
                Test::Age(word.chars().nth(1).unwrap_or('m'), cmp, v.parse().map_err(|_| bad(&word, &v))?, unit)
            }
            "-newer" | "-anewer" | "-cnewer" => {
                let v = self.value(&word)?;
                let than = stat(&to_windows(&v)).ok_or(format!("'{v}': No such file or directory"))?.mtime;
                Test::Newer(if word == "-newer" { 'm' } else { word.chars().nth(1).unwrap_or('m') }, than)
            }
            // -newermt "2 days ago", -newerXY file: the X time of this one against the Y time of that one
            w if w.len() == 8
                && w.starts_with("-newer")
                && w[6..].starts_with(['a', 'B', 'c', 'm'])
                && w.ends_with(['a', 'B', 'm', 't']) =>
            {
                let v = self.value(&word)?;
                let than = if word.ends_with('t') {
                    super::sys::when_exactly(&v, false).ok_or(format!("I cannot figure out how to interpret '{v}' as a date or time"))?
                } else {
                    let e = stat(&to_windows(&v)).ok_or(format!("'{v}': No such file or directory"))?;
                    match word.chars().last() {
                        Some('a') => e.atime,
                        Some('B') => e.ctime,
                        _ => e.mtime,
                    }
                };
                Test::Newer(word.chars().nth(6).unwrap_or('m'), than)
            }
            "-perm" => {
                let v = self.value(&word)?;
                let (how, spec) = match v.chars().next() {
                    Some(c @ ('-' | '/')) => (c, &v[1..]),
                    _ => ('=', v.as_str()),
                };
                Test::Perm(how, permissions(spec).ok_or(format!("invalid mode '{v}'"))?)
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
                self.depth_said = true;
                Test::True
            }
            // a folder on another drive is a link here, and links are not gone into
            "-mount" | "-xdev" | "-noleaf" => Test::True,
            "-follow" => return Err("-follow is not supported: links are not followed here".to_string()),
            "-print" => {
                self.acts = true;
                Test::Print
            }
            "-print0" => {
                self.acts = true;
                Test::Print0
            }
            "-printf" => {
                self.acts = true;
                Test::Printf(printf_pieces(&self.value(&word)?)?)
            }
            "-ls" => {
                self.acts = true;
                Test::List
            }
            "-delete" => {
                self.acts = true;
                self.depth_first = true;
                self.deletes = true;
                Test::Delete
            }
            "-prune" => {
                self.prunes = true;
                Test::Prune
            }
            "-quit" => Test::Quit,
            "-exec" | "-execdir" | "-ok" | "-okdir" => {
                self.acts = true;
                let (there, ask) = (word.ends_with("dir"), word.starts_with("-ok"));
                let mut words = Vec::new();
                loop {
                    let Some(a) = self.t.get(self.i) else { return Err(format!("missing argument to `{word}'")) };
                    self.i += 1;
                    match a.text.as_str() {
                        ";" | "\\;" if words.is_empty() => return Err(format!("missing argument to `{word}'")),
                        ";" | "\\;" => break Test::Exec { words, there, ask },
                        "+" if !ask && words.len() > 1 && words.last().is_some_and(|w: &Arg| w.text == "{}") => {
                            words.pop();
                            self.batches.push(Batch { words, there, found: Vec::new() });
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
    batches: Vec<Batch>,
    accounts: Accounts,
    prune: bool,
    quit: bool,
    r: i32,
}

/// Something that was found.
struct Found<'a> {
    /// as it is shown, and as a command gets it
    path: &'a str,
    /// the same for Windows (see `exact`)
    real: &'a str,
    e: &'a Entry,
    depth: usize,
    /// how much of the path was typed
    start: usize,
}

impl Finder<'_> {
    /// Run a command, in another folder if need be. Whether it said it did well; one that could not be run
    /// at all is an error of find's own.
    fn run(&mut self, words: &[Arg], there: Option<&str>) -> bool {
        self.out.flush();
        let here = cwd();
        if let Some(dir) = there {
            if unsafe { SetCurrentDirectoryW(w(dir).as_ptr()) } == 0 {
                self.r = fail("find", &format!("'{dir}': {}", os_error(last_error())));
                return false;
            }
        }
        let done = run_exactly(self.sh, "find", words);
        if there.is_some() {
            unsafe { SetCurrentDirectoryW(w(&here).as_ptr()) };
        }
        // a batch file or a program stopped with Ctrl+C, or one that leaves the shell
        self.quit |= interrupted() || self.sh.unwind.is_some();
        match done {
            Ok(code) => code == 0,
            Err(_) => {
                self.r = 1;
                false
            }
        }
    }

    fn time(&mut self, which: char, x: &Found) -> u64 {
        match which {
            'a' => x.e.atime,
            'B' => x.e.ctime,
            'c' => match info(x.real, &mut self.accounts).change {
                0 => x.e.mtime,
                t => t,
            },
            _ => x.e.mtime,
        }
    }

    /// One `%` of -printf.
    fn field(&mut self, kind: char, of_time: char, x: &Found) -> String {
        let link = is_link(x.real, x.e.attr);
        let (letter, bits) = mode(x.e.attr, &x.e.name, link);
        let folder = |p: &str| match p.rfind('\\') {
            Some(0) => "\\".to_string(),
            Some(i) => p[..i].to_string(),
            None => ".".to_string(),
        };
        let blocks = x.e.size.div_ceil(4096) * 8;
        match kind {
            'p' => x.path.to_string(),
            'f' => base_name(x.path).to_string(),
            'h' => folder(x.path),
            'P' => x.path[x.start..].trim_start_matches('\\').to_string(),
            'H' => x.path[..x.start].to_string(),
            's' => x.e.size.to_string(),
            'd' => x.depth.to_string(),
            'y' => if letter == '-' { 'f' } else { letter }.to_string(),
            'm' => format!("{bits:o}"),
            'M' => mode_text(letter, bits),
            'k' => (blocks / 2).to_string(),
            'b' => blocks.to_string(),
            'l' if link => reparse_target(x.real).map_or(String::new(), |t| t.1),
            'l' => String::new(),
            'u' | 'g' | 'n' | 'i' => {
                let i = info(x.real, &mut self.accounts);
                match kind {
                    'u' => i.owner,
                    'g' => i.group,
                    'n' => i.links.to_string(),
                    _ => i.index.to_string(),
                }
            }
            _ => {
                let which = match kind {
                    't' | 'T' => 'm',
                    k => k.to_ascii_lowercase(),
                };
                let t = self.time(which, x);
                let part = format!("{:010}", t % 10_000_000 * 1000);
                match of_time {
                    ' ' => super::sys::time_text(&format!("%a %b %e %H:%M:%S.{part} %Y"), unix_secs(t), false),
                    '@' => format!("{}.{part}", unix_secs(t)),
                    'S' => format!("{}.{part}", super::sys::time_text("%S", unix_secs(t), false)),
                    '+' => super::sys::time_text(&format!("%Y-%m-%d+%H:%M:%S.{part}"), unix_secs(t), false),
                    c => super::sys::time_text(&format!("%{c}"), unix_secs(t), false),
                }
            }
        }
    }
}

fn eval(t: &Test, f: &mut Finder, x: &Found) -> bool {
    let (path, e) = (x.path, x.e);
    match t {
        Test::True => true,
        Test::False => false,
        Test::Name(p) => wild(p, &e.name.chars().collect::<Vec<_>>(), true),
        Test::Path(p) => wild(p, &path.chars().collect::<Vec<_>>(), true),
        Test::Matches(re) => re.is_match(&path.replace('\\', "/")),
        Test::Type(kinds) => {
            let kind = if is_link(x.real, e.attr) {
                'l'
            } else if e.is_dir() {
                'd'
            } else {
                'f'
            };
            kinds.contains(kind)
        }
        Test::Size(cmp, n, unit) => cmp.holds(e.size.div_ceil(*unit) as i64, *n),
        Test::Age(which, cmp, n, unit) => cmp.holds((f.now.saturating_sub(f.time(*which, x)) / 10_000_000) as i64 / unit, *n),
        Test::Newer(which, than) => f.time(*which, x) > *than,
        Test::Perm(how, want) => {
            let bits = mode(e.attr, &e.name, is_link(x.real, e.attr)).1;
            match how {
                '-' => bits & want == *want,
                '/' => *want == 0 || bits & want != 0,
                _ => bits == *want,
            }
        }
        Test::Empty => {
            if e.is_dir() {
                !is_link(x.real, e.attr) && list(x.real).is_ok_and(|v| v.is_empty())
            } else {
                e.size == 0
            }
        }
        Test::Not(a) => !eval(a, f, x),
        Test::And(all) => all.iter().all(|t| eval(t, f, x)),
        Test::Or(any) => any.iter().any(|t| eval(t, f, x)),
        Test::Print => {
            f.out.line(path);
            true
        }
        Test::Print0 => {
            // for a program to read: always UTF-8, as a name is not to be changed on the way
            f.out.bytes(path.as_bytes());
            f.out.bytes(&[0]);
            true
        }
        Test::Printf(pieces) => {
            for p in pieces {
                match p {
                    Piece::Text(t) => f.out.text(t),
                    Piece::Field(width, kind, of_time) => {
                        let text = f.field(*kind, *of_time, x);
                        padded(&mut f.out, width, &text);
                    }
                }
            }
            true
        }
        Test::List => {
            let i = info(x.real, &mut f.accounts);
            let target = if is_link(x.real, e.attr) { reparse_target(x.real).map(|t| t.1) } else { None };
            let (kind, bits) = mode(e.attr, &e.name, target.is_some());
            let to = target.map_or(String::new(), |t| format!(" -> {t}"));
            f.out.line(&format!(
                "{:>9} {:>6} {} {:>3} {:<8} {:<8} {:>8} {} {path}{to}",
                i.index,
                e.size.div_ceil(4096) * 4,
                mode_text(kind, bits),
                i.links,
                i.owner,
                i.group,
                e.size,
                short_date(e.mtime, f.now)
            ));
            true
        }
        // the folder it was started in stays, whatever is said about it
        Test::Delete if matches!(base_name(path), "." | "..") => true,
        Test::Delete => {
            let done = if e.is_dir() { remove_dir(x.real) } else { delete_file(x.real, false) };
            match done {
                Ok(()) => true,
                Err(why) => {
                    f.r = f.out.fail("find", &format!("cannot delete '{path}': {why}"));
                    false
                }
            }
        }
        Test::Exec { words, there, ask } => {
            let (folder, name) = if *there { apart(x) } else { (String::new(), path.to_string()) };
            if *ask {
                f.out.flush();
                if !confirm(&format!("< {} ... {path} > ? ", words[0].text)) {
                    return false;
                }
            }
            let words: Vec<Arg> = words.iter().map(|a| a.filled("{}", &name)).collect();
            f.run(&words, there.then_some(folder.as_str()))
        }
        Test::ExecAll(k) => {
            f.batches[*k].found.push((path.to_string(), x.real.to_string()));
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

/// The folder a thing is in and its name there, for -execdir.
fn apart(x: &Found) -> (String, String) {
    apart_path(x.path, x.real)
}

fn apart_path(path: &str, real: &str) -> (String, String) {
    // the long form of the path only where the folder needs it
    let typed = bare(path);
    let plain = typed.rfind('\\').is_some_and(|i| matches!(exact(&typed[..i]), std::borrow::Cow::Borrowed(_)));
    let real = if plain { typed } else { bare(real) };
    match real.rfind('\\') {
        Some(i) if !base_name(real).is_empty() => {
            // the top of a drive keeps its separator
            let dir = if real[..i].ends_with(':') || i == 0 { &real[..=i] } else { &real[..i] };
            (dir.to_string(), format!(".\\{}", &real[i + 1..]))
        }
        _ if matches!(path, "." | "..") => (".".to_string(), path.to_string()),
        _ => (".".to_string(), format!(".\\{real}")),
    }
}

fn visit(expr: &Test, f: &mut Finder, x: &Found) {
    if f.quit || f.out.stop() {
        return;
    }
    f.prune = false;
    if !f.depth_first && x.depth >= f.min_depth {
        eval(expr, f, x);
    }
    if x.e.is_dir() && !f.prune && !f.quit && x.depth < f.max_depth && !is_link(x.real, x.e.attr) {
        match list(x.real) {
            Ok(children) => {
                for c in children {
                    let (path, real) = (join(x.path, &c.name), child(x.real, &c.name));
                    visit(expr, f, &Found { path: &path, real: &real, e: &c, depth: x.depth + 1, start: x.start });
                    if f.quit {
                        return;
                    }
                }
            }
            Err(code) => f.r = f.out.fail("find", &format!("'{}': {}", x.path, os_error(code))),
        }
    }
    if f.depth_first && x.depth >= f.min_depth {
        eval(expr, f, x);
    }
}

pub fn find(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let mut args = split(tail);
    // -P says not to follow links, which is so in any case; -L and -H ask for what is not done here
    while args.first().is_some_and(|a| !a.given && a.text == "-P") {
        args.remove(0);
    }
    if let Some(a) = args.first().filter(|a| !a.given && matches!(a.text.as_str(), "-L" | "-H")) {
        return fail(cmd, &format!("{} is not supported: links are not followed here", a.text));
    }
    // the paths come first; the expression starts at the first word that looks like one
    let starts = args
        .iter()
        .position(|a| !a.given && ((a.text.starts_with('-') && a.text.len() > 1) || matches!(a.text.as_str(), "!" | "(" | "\\(")))
        .unwrap_or(args.len());
    let mut paths = operands(&args[..starts]);
    if paths.is_empty() {
        paths.push(".".to_string());
    }
    let mut x = Expr {
        t: &args[starts..],
        i: 0,
        acts: false,
        depth_first: false,
        depth_said: false,
        deletes: false,
        prunes: false,
        max_depth: usize::MAX,
        min_depth: 0,
        batches: Vec::new(),
        nested: 0,
    };
    let parsed = if x.t.is_empty() { Ok(Test::True) } else { x.or() };
    let mut expr = match parsed {
        Ok(_) if x.i < x.t.len() => return fail(cmd, &format!("unexpected `{}'", x.t[x.i].text)),
        Ok(t) => t,
        Err(e) => return fail(cmd, &e),
    };
    if x.deletes && x.prunes && !x.depth_said {
        // what -prune was to spare would be gone
        return fail(
            cmd,
            "The -delete action automatically turns on -depth, but -prune does nothing when -depth is in effect.  \
             If you want to carry on anyway, just explicitly use the -depth option.",
        );
    }
    if !x.acts {
        expr = Test::And(vec![expr, Test::Print]);
    }
    let mut f = Finder {
        sh,
        out: Out::new(),
        now: now_ft(),
        depth_first: x.depth_first,
        max_depth: x.max_depth,
        min_depth: x.min_depth,
        batches: x.batches,
        accounts: Accounts::new(),
        prune: false,
        quit: false,
        r: 0,
    };
    for p in &paths {
        match stat(p) {
            Some(mut e) => {
                e.name = base_name(p).to_string();
                visit(&expr, &mut f, &Found { path: p, real: p, e: &e, depth: 0, start: p.len() });
            }
            None => f.r = f.out.fail(cmd, &format!("'{p}': No such file or directory")),
        }
    }
    f.out.flush();
    // -exec ... {} +: the command once, with everything found (or as much as a command line holds)
    for b in std::mem::take(&mut f.batches) {
        let room = room_for(f.sh, &b.words);
        let fixed: usize = b.words.iter().map(|a| a.text.len() + 3).sum();
        let mut batch: Vec<Arg> = Vec::new();
        let (mut length, mut folder) = (fixed, None);
        for found in b.found.into_iter().map(Some).chain([None]) {
            let next = found.map(|(path, real)| if b.there { apart_path(&path, &real) } else { (String::new(), path) });
            let ends = next.as_ref().is_none_or(|(dir, name)| length + name.len() + 3 > room || folder.as_ref().is_some_and(|d| d != dir));
            if !batch.is_empty() && ends {
                if f.sh.unwind.is_some() || interrupted() {
                    return f.r.max(1);
                }
                let line: Vec<Arg> = b.words.iter().cloned().chain(std::mem::take(&mut batch)).collect();
                if !f.run(&line, folder.as_deref().filter(|_| b.there)) {
                    f.r = 1;
                }
                length = fixed;
            }
            if let Some((dir, name)) = next {
                length += name.len() + 3;
                batch.push(Arg::given(name));
                folder = Some(dir);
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
    // -h: a link is named as one and not followed, which is so in any case
    let o = options!(cmd, tail, &[], Numbers::Flags, "b brief h no-dereference");
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "usage: file [-b] file...");
    }
    let brief = o.any(&["b", "brief"]);
    let mut out = Out::new();
    let width = paths.iter().map(|p| p.chars().count()).max().unwrap_or(0) + 1;
    for p in &paths {
        let real = exact(p);
        let read = |size: Option<u64>| match Source::open(if p == "-" { "-" } else { &real }, false) {
            Ok(mut src) => {
                let first = src.chunk().unwrap_or(&[]).to_vec();
                kind_of(&first, size.unwrap_or(first.len() as u64))
            }
            Err(why) => format!("cannot open ({})", why.rsplit(": ").next().unwrap_or("")),
        };
        let what = match stat(&real) {
            None if p == "-" => read(None),
            None => "cannot open (No such file or directory)".to_string(),
            Some(e) if is_link(&real, e.attr) => format!("symbolic link to {}", reparse_target(&real).map_or(String::new(), |t| t.1)),
            Some(e) if e.is_dir() => "directory".to_string(),
            Some(e) => read(Some(e.size)),
        };
        if brief {
            out.line(&what);
        } else {
            out.line(&format!("{:<width$} {what}", format!("{}:", if p == "-" { "/dev/stdin" } else { p })));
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
        let named = std::mem::transmute::<*const c_void, Named>(named);
        let control = std::mem::transmute::<*const c_void, Control>(control);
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
/// gives. ICACLS does the work, handed the name as a word of its own, whatever is in it. False if it failed.
fn set_private(path: &str, private: bool, folder: bool) -> bool {
    let full = full_path(path);
    let mut icacls = std::process::Command::new(format!("{}\\System32\\icacls.exe", get_env("SystemRoot").unwrap_or_default()));
    icacls.arg(&full);
    if private {
        let user = match (get_env("USERDOMAIN"), get_env("USERNAME")) {
            (Some(domain), Some(name)) if !domain.is_empty() => format!("{domain}\\{name}"),
            (_, Some(name)) => name,
            _ => return false,
        };
        icacls.args(["/inheritance:r", "/grant:r", &format!("{user}:{}", if folder { "(OI)(CI)F" } else { "F" })]);
    } else if own_access_list(&full) {
        icacls.arg("/reset");
    } else {
        return true;
    }
    use std::process::Stdio;
    icacls.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn chmod(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // A mode such as -w or -x looks like an option: the first word that is no option is the mode either way.
    let (mut recursive, mut verbose, mut changes, mut quiet) = (false, false, false, false);
    let mut spec = None;
    let mut args = Vec::new();
    let mut options = true;
    for a in split(tail) {
        let t = a.text.as_str();
        if options && t.starts_with('-') && t.len() > 1 {
            let long = match t {
                "--" => Some(&mut options),
                "--recursive" => Some(&mut recursive),
                "--verbose" => Some(&mut verbose),
                "--changes" => Some(&mut changes),
                "--silent" | "--quiet" => Some(&mut quiet),
                _ => None,
            };
            if let Some(flag) = long {
                // after -- nothing is an option any more
                *flag = t != "--";
                continue;
            }
            if t[1..].chars().all(|c| "Rvcf".contains(c)) {
                recursive |= t.contains('R');
                verbose |= t.contains('v');
                changes |= t.contains('c');
                quiet |= t.contains('f');
                continue;
            }
            // -w, -x and their like are modes
            if spec.is_some() || write_bit(t).is_err() {
                return fail(cmd, &format!("invalid option '{t}'"));
            }
        }
        match spec {
            None => spec = Some(a.text),
            Some(_) => args.push(a),
        }
    }
    let (Some(spec), false) = (spec, args.is_empty()) else {
        return fail(cmd, "usage: chmod [-R] [-v] [-c] [-f] mode file...");
    };
    let Ok(writable) = write_bit(&spec) else {
        return fail(cmd, &format!("invalid mode: '{spec}'"));
    };
    let others = others_bit(&spec);
    sh.fs_touched = true;
    let mut out = Out::new();
    let mut r = 0;
    let mut complain = |out: &mut Out, what: &str| {
        if !quiet {
            out.fail(cmd, what);
        }
        r = 1;
    };
    // in the order they were named, a folder before what is in it
    let mut pending: Vec<String> = operands(&args).into_iter().rev().collect();
    while let Some(p) = pending.pop() {
        let real = exact(&p);
        let Some(a) = attrs(&real) else {
            complain(&mut out, &format!("cannot access '{p}': No such file or directory"));
            continue;
        };
        let folder = a & FILE_ATTRIBUTE_DIRECTORY != 0;
        let mut failed = false;
        if let Some(open) = others {
            if !set_private(&real, !open, folder) {
                complain(&mut out, &format!("changing permissions of '{p}': the access list could not be changed"));
                failed = true;
            }
        }
        let mut new = a;
        if let Some(writable) = writable {
            // read-only means nothing on a folder, so folders are left as they are
            if !folder {
                new = if writable { a & !FILE_ATTRIBUTE_READONLY } else { a | FILE_ATTRIBUTE_READONLY };
            }
            if new != a && unsafe { SetFileAttributesW(w(&real).as_ptr(), new) } == 0 {
                complain(&mut out, &format!("changing permissions of '{p}': {}", os_error(last_error())));
                (new, failed) = (a, true);
            }
        }
        if !failed && (verbose || (changes && new != a)) {
            let shown = |attr| {
                let (kind, bits) = mode(attr, &p, false);
                format!("{bits:04o} ({})", &mode_text(kind, bits)[1..])
            };
            out.line(&if new == a {
                format!("mode of '{p}' retained as {}", shown(a))
            } else {
                format!("mode of '{p}' changed from {} to {}", shown(a), shown(new))
            });
        }
        if recursive && folder && !is_link(&real, a) {
            match list(&real) {
                Ok(children) => pending.extend(children.iter().rev().map(|c| join(&p, &c.name))),
                Err(code) => complain(&mut out, &format!("cannot read directory '{p}': {}", os_error(code))),
            }
        }
    }
    r
}

pub fn basename(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &["s", "suffix"], Numbers::Flags, "a multiple z zero");
    let words = o.texts();
    let many = o.any(&["a", "multiple"]) || o.val(&["s", "suffix"]).is_some();
    let (names, suffix): (&[String], &str) = match (many, words.as_slice()) {
        (_, []) => return fail(cmd, "missing operand"),
        (true, all) => (all, o.val(&["s", "suffix"]).unwrap_or("")),
        (false, [one]) => (std::slice::from_ref(one), ""),
        (false, [one, suffix]) => (std::slice::from_ref(one), suffix.as_str()),
        (false, [_, _, extra, ..]) => return fail(cmd, &format!("extra operand '{extra}'")),
    };
    let mut out = Out::new();
    for n in names {
        let base = base_name(n);
        let base = if base.is_empty() { n.as_str() } else { base };
        out.text(base.strip_suffix(suffix).filter(|b| !b.is_empty() && !suffix.is_empty()).unwrap_or(base));
        out.bytes(if o.any(&["z", "zero"]) { b"\0" } else { b"\r\n" });
    }
    0
}

pub fn dirname(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let o = options!(cmd, tail, &[], Numbers::Flags, "z zero");
    let words = o.texts();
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
        out.text(if dir.is_empty() { &t[..1] } else { dir });
        out.bytes(if o.any(&["z", "zero"]) { b"\0" } else { b"\r\n" });
    }
    0
}

/// How much of a path has to be there.
#[derive(PartialEq, Clone, Copy)]
enum Needs {
    /// all of it
    All,
    /// all but the last name
    Folder,
    Nothing,
}

/// A path written out in full, with the links in it followed. None when something that has to be there is
/// not, or a link leads nowhere.
fn resolved(path: &str, needs: Needs) -> Option<String> {
    let full = full_path(path);
    let plain = |p: std::path::PathBuf| {
        let p = p.to_string_lossy().into_owned();
        match p.strip_prefix("\\\\?\\") {
            Some(rest) => rest.strip_prefix("UNC\\").map_or(rest.to_string(), |share| format!("\\\\{share}")),
            None => p,
        }
    };
    // the longest part of it that is there, and after it the names that are not
    let mut there = full.as_str();
    let mut missing: Vec<&str> = Vec::new();
    while !exists(&exact(there)) {
        let cut = there.trim_end_matches('\\').rfind('\\')?;
        missing.push(there[cut + 1..].trim_end_matches('\\'));
        there = &there[..=cut];
    }
    let allowed = match needs {
        Needs::All => 0,
        Needs::Folder => 1,
        Needs::Nothing => usize::MAX,
    };
    if missing.len() > allowed || (!missing.is_empty() && !is_dir(&exact(there))) {
        return None;
    }
    // Only a path with a link in it is another one in truth. One without is left as it was typed: a drive
    // that is a share stays a drive.
    let links = (1..=there.len())
        .filter(|&i| i == there.len() || there.as_bytes()[i] == b'\\')
        .any(|i| attrs(&there[..i]).is_some_and(|a| is_link(&there[..i], a)));
    let mut out = match std::fs::canonicalize(&*exact(there)) {
        _ if !links => there.to_string(),
        Ok(real) => plain(real),
        // a link to something that is not there: where it leads counts, if that much may be missing
        Err(_) => {
            let link = there.trim_end_matches('\\');
            let target = reparse_target(link).filter(|_| needs != Needs::All && missing.len() < allowed)?.1;
            let folder = link.rfind('\\').map_or("", |i| &link[..i]);
            let leads_to = if target.contains(':') || target.starts_with('\\') { target } else { join(folder, &target) };
            // a link that leads to itself in the end is given up on
            if leads_to.eq_ignore_ascii_case(link) {
                return None;
            }
            resolved(&leads_to, if missing.is_empty() { needs } else { Needs::Nothing })?
        }
    };
    for name in missing.iter().rev() {
        out = join(&out, name);
    }
    Some(if out.len() > 3 { out.trim_end_matches('\\').to_string() } else { out })
}

/// `path` as it is reached from the folder `from`; both written out in full.
fn relative(path: &str, from: &str) -> String {
    let parts = |p: &str| p.split('\\').filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (parts(path), parts(from));
    let same = a.iter().zip(&b).take_while(|(x, y)| x.eq_ignore_ascii_case(y)).count();
    // nothing leads from one drive to another
    if same == 0 {
        return path.to_string();
    }
    let up = std::iter::repeat_n("..".to_string(), b.len() - same);
    let all: Vec<String> = up.chain(a[same..].iter().cloned()).collect();
    if all.is_empty() {
        ".".to_string()
    } else {
        all.join("\\")
    }
}

pub fn realpath(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -P: links are followed in any case
    let o = options!(
        cmd,
        tail,
        &["relative-to", "relative-base"],
        Numbers::Flags,
        "e canonicalize-existing m canonicalize-missing s strip no-symlinks q quiet z zero P physical"
    );
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing operand");
    }
    let needs = match o.last(&["e", "canonicalize-existing", "m", "canonicalize-missing"]) {
        Some((name, _)) if name.starts_with('e') || name.ends_with("existing") => Needs::All,
        Some(_) => Needs::Nothing,
        None => Needs::Folder,
    };
    let as_typed = o.any(&["s", "strip", "no-symlinks"]);
    let full =
        |p: &str| if as_typed { Some(full_path(p)).filter(|f| needs != Needs::All || exists(&exact(f))) } else { resolved(p, needs) };
    let mut bases = Vec::new();
    for name in ["relative-to", "relative-base"] {
        match o.val(&[name]).map(|dir| (dir, full(&to_windows(dir)))) {
            None => bases.push(None),
            Some((_, Some(dir))) => bases.push(Some(dir)),
            Some((dir, None)) => return fail(cmd, &format!("{dir}: No such file or directory")),
        }
    }
    let mut out = Out::new();
    let mut r = 0;
    for p in &paths {
        let Some(found) = full(p) else {
            r = 1;
            if !o.any(&["q", "quiet"]) {
                out.fail(cmd, &format!("{p}: No such file or directory"));
            }
            continue;
        };
        // under the base it is written from there (or from --relative-to); elsewhere in full
        let inside = |base: &str| found.to_lowercase().starts_with(&base.to_lowercase());
        let shown = match (&bases[0], &bases[1]) {
            (Some(to), None) => relative(&found, to),
            (to, Some(base)) if inside(base) => relative(&found, to.as_ref().unwrap_or(base)),
            _ => found,
        };
        out.text(&shown);
        out.bytes(if o.any(&["z", "zero"]) { b"\0" } else { b"\r\n" });
    }
    r
}

pub fn readlink(_sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    // -q and -s: nothing is said about what is no link, unless -v asks for it
    let o = options!(
        cmd,
        tail,
        &[],
        Numbers::Flags,
        "f canonicalize e canonicalize-existing m canonicalize-missing n no-newline z zero q quiet s silent v verbose"
    );
    let paths = operands(&o.args);
    if paths.is_empty() {
        return fail(cmd, "missing operand");
    }
    let needs = o.last(&["f", "canonicalize", "e", "canonicalize-existing", "m", "canonicalize-missing"]).map(|(name, _)| match name {
        "f" | "canonicalize" => Needs::Folder,
        "e" | "canonicalize-existing" => Needs::All,
        _ => Needs::Nothing,
    });
    let end: &[u8] = match (o.any(&["z", "zero"]), o.any(&["n", "no-newline"]) && paths.len() == 1) {
        (true, _) => b"\0",
        (_, true) => b"",
        _ => b"\r\n",
    };
    let mut out = Out::new();
    let mut r = 0;
    for p in &paths {
        let found = match needs {
            Some(needs) => resolved(p, needs),
            None => reparse_target(&exact(p)).map(|t| t.1),
        };
        match found {
            Some(target) => {
                out.text(&target);
                out.bytes(end);
            }
            None => {
                r = 1;
                if o.any(&["v", "verbose"]) {
                    let why = if exists(&exact(p)) && needs.is_none() { "Invalid argument" } else { "No such file or directory" };
                    out.fail(cmd, &format!("{p}: {why}"));
                }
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
        assert_eq!(columns(&cells, 80, false), ["a  bbb  cc  d  eeeee"]);
        assert_eq!(columns(&cells, 12, false), ["a    d", "bbb  eeeee", "cc"]);
        assert_eq!(columns(&cells, 4, false), ["a", "bbb", "cc", "d", "eeeee"]);
        assert_eq!(columns(&cells, 12, true), ["a      bbb", "cc     d", "eeeee"]);
        assert_eq!(columns(&cells, 14, true), ["a  bbb    cc", "d  eeeee"]);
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
