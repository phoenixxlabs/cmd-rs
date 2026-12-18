//! zip and unzip. The packing and unpacking is done by the tar that comes with Windows; what it cannot do is
//! done here: entries are taken out of an archive or put beside the ones it has by copying them as they are,
//! and nothing that exists, neither an archive nor a file, is touched before its replacement is complete.

use super::*;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

/// An entry of a zip file.
struct Member {
    name: String,
    /// its record in the directory at the end of the archive
    record: Vec<u8>,
    /// its header and data: where in the file, and how much
    at: u64,
    length: u64,
    /// how much of the front of its name is left out when it is written again
    cut: usize,
}

impl Member {
    /// Drop the first bytes of the name as the archive has it: `./`, or every folder for -j.
    fn shorten(&mut self, cut: usize) {
        let length = u16_at(&self.record, 28) - cut;
        self.record.drain(46..46 + cut);
        self.record[28..30].copy_from_slice(&(length as u16).to_le_bytes());
        self.cut += cut;
        self.name = self.read_name();
    }

    /// Names are UTF-8 where a flag says so, and in the old code page of MS-DOS otherwise.
    fn read_name(&self) -> String {
        let raw = &self.record[46..46 + u16_at(&self.record, 28)];
        let name = if u16_at(&self.record, 8) & 0x800 != 0 { String::from_utf8_lossy(raw).into_owned() } else { io::decode(raw, 1) };
        name.replace('\\', "/")
    }

    /// Its header and its data, from the one file to the other. The number of bytes written.
    fn copy(&self, from: &mut File, to: &mut impl Write) -> std::io::Result<u64> {
        from.seek(SeekFrom::Start(self.at))?;
        let mut written = 0;
        let mut taken = 0;
        if self.cut > 0 {
            let mut head = vec![0u8; 30];
            from.read_exact(&mut head)?;
            let name = u16_at(&head, 26);
            head.resize(30 + name, 0);
            from.read_exact(&mut head[30..])?;
            taken = head.len() as u64;
            head.drain(30..30 + self.cut.min(name));
            head[26..28].copy_from_slice(&((name - self.cut.min(name)) as u16).to_le_bytes());
            to.write_all(&head)?;
            written = head.len() as u64;
        }
        let rest = self.length.saturating_sub(taken);
        if std::io::copy(&mut Read::take(&mut *from, rest), to)? != rest {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(written + rest)
    }
}

const RECORD: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;

fn u16_at(b: &[u8], i: usize) -> usize {
    usize::from(u16::from_le_bytes([b[i], b[i + 1]]))
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn io_error(e: std::io::Error) -> String {
    e.raw_os_error().map_or_else(|| e.to_string(), |code| os_error(code as u32))
}

/// The directory of a zip file. The ones past 4 GB or 65535 entries are written another way, and are not
/// taken apart here.
fn members(f: &mut File) -> Result<Vec<Member>, String> {
    let size = f.metadata().map_err(io_error)?.len();
    // the end record is followed by a comment of up to 64 KB
    let tail = size.min(22 + 65535);
    let mut end = vec![0u8; tail as usize];
    f.seek(SeekFrom::Start(size - tail)).and_then(|_| f.read_exact(&mut end)).map_err(io_error)?;
    let none = || "this is not a zip file".to_string();
    let at = (0..end.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(&end, i) == END && i + 22 + u16_at(&end, i + 20) == end.len())
        .ok_or_else(none)?;
    let (count, length, start) = (u16_at(&end, at + 10), u32_at(&end, at + 12), u32_at(&end, at + 16));
    if count == 0xFFFF || length == u32::MAX || start == u32::MAX {
        return Err("it is too large to be changed here".to_string());
    }
    let (length, start) = (u64::from(length), u64::from(start));
    if start + length != size - tail + at as u64 {
        return Err("it has something in it besides its files (a program that unpacks itself, a signature)".to_string());
    }
    let mut directory = vec![0u8; length as usize];
    f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut directory)).map_err(io_error)?;
    let mut out = Vec::new();
    let mut i = 0;
    for _ in 0..count {
        if i + 46 > directory.len() || u32_at(&directory, i) != RECORD {
            return Err(none());
        }
        let name = u16_at(&directory, i + 28);
        let whole = 46 + name + u16_at(&directory, i + 30) + u16_at(&directory, i + 32);
        let record = directory.get(i..i + whole).ok_or_else(none)?.to_vec();
        let at = u64::from(u32_at(&record, 42));
        let mut m = Member { name: String::new(), record, at, length: 0, cut: 0 };
        m.name = m.read_name();
        out.push(m);
        i += whole;
    }
    // each reaches to where the next one begins
    let mut starts: Vec<u64> = out.iter().map(|m| m.at).chain([start]).collect();
    starts.sort_unstable();
    for m in &mut out {
        m.length = starts.iter().find(|s| **s > m.at).ok_or_else(none)? - m.at;
    }
    Ok(out)
}

/// Write an archive of entries that others have. Their data is copied as it is; only where it lies changes.
fn write_archive(to: &str, parts: &mut [(File, Vec<Member>)]) -> Result<(), String> {
    let too_large = || "it would be too large for an ordinary zip file".to_string();
    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(io_error)?;
    let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
    let mut at = 0u64;
    let mut directory: Vec<u8> = Vec::new();
    let mut count = 0usize;
    for (from, list) in parts {
        for m in list {
            let offset = u32::try_from(at).map_err(|_| too_large())?;
            at += m.copy(from, &mut out).map_err(io_error)?;
            if interrupted() {
                return Err("stopped".to_string());
            }
            m.record[42..46].copy_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(&m.record);
            count += 1;
        }
    }
    let start = u32::try_from(at).map_err(|_| too_large())?;
    let length = u32::try_from(directory.len()).map_err(|_| too_large())?;
    let count = u16::try_from(count).ok().filter(|n| *n < u16::MAX).ok_or_else(too_large)?.to_le_bytes();
    let mut end = END.to_le_bytes().to_vec();
    end.extend([0; 4]);
    end.extend([count, count].concat());
    end.extend(length.to_le_bytes());
    end.extend(start.to_le_bytes());
    end.extend([0; 2]);
    out.write_all(&directory).and_then(|()| out.write_all(&end)).and_then(|()| out.flush()).map_err(io_error)
}

/// The tar of Windows, which knows zip files; one on PATH may be GNU's, which does not.
fn tar_program() -> Arg {
    let own = format!("{}\\System32\\tar.exe", get_env("SystemRoot").unwrap_or_default());
    Arg::given(if exists(&own) { own } else { "tar".to_string() })
}

/// Files that are deleted again, whichever way this ends.
struct Scratch(Vec<String>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// `-x a b` and `-i a b` take every word up to the next option (or a lone `@`).
fn lists(args: Vec<Arg>) -> (Vec<Arg>, Vec<String>, Vec<String>) {
    let (mut rest, mut without, mut only) = (Vec::new(), Vec::new(), Vec::new());
    let mut it = args.into_iter().peekable();
    while let Some(a) = it.next() {
        let list = match a.text.as_str() {
            "-x" | "--exclude" => &mut without,
            "-i" | "--include" => &mut only,
            _ => {
                rest.push(a);
                continue;
            }
        };
        while let Some(p) = it.next_if(|p| !p.text.starts_with('-') && p.text != "@") {
            list.push(p.text.replace('\\', "/"));
        }
        it.next_if(|p| p.text == "@");
    }
    (rest, without, only)
}

pub fn zip(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    const BAD_OPTION: i32 = 16;
    const NOTHING_TO_DO: i32 = 12;
    const NOT_MADE: i32 = 15;
    let (args, without, only) = lists(split(tail));
    // -r: folders are taken whole in any case
    let o = match getopt(args, &[], Numbers::Flags, Some("r recurse-paths j junk-paths q quiet v verbose d delete D no-dir-entries @ #")) {
        Ok(o) => o,
        Err(e) => return fail(cmd, &format!("{e} (encryption, moving and the like are not supported)")).max(BAD_OPTION),
    };
    let mut args = o.args.iter();
    let Some(archive) = args.next() else {
        return fail(cmd, "usage: zip [-r] [-x pattern...] archive file...   or   zip -d archive name...").max(BAD_OPTION);
    };
    let mut archive = operands(std::slice::from_ref(archive)).remove(0);
    if !base_name(&archive).contains('.') {
        archive.push_str(".zip");
    }
    // a link stays one: the archive it leads to is the one to change
    if attrs(&archive).is_some_and(|a| is_link(&archive, a)) {
        match std::fs::canonicalize(&archive) {
            Ok(p) => archive = p.to_string_lossy().into_owned(),
            Err(e) => return fail(cmd, &format!("{archive}: {}", io_error(e))).max(NOT_MADE),
        }
    }
    let delete = o.any(&["d", "delete"]);
    let rest: Vec<Arg> = args.cloned().collect();
    let mut scratch = Scratch(Vec::new());
    let mut parts: Vec<(File, Vec<Member>)> = Vec::new();
    let there = exists(&archive);
    if there || delete {
        let mut f = match File::open(&archive) {
            Ok(f) => f,
            Err(e) => return fail(cmd, &format!("{archive}: {}", io_error(e))).max(NOT_MADE),
        };
        match members(&mut f) {
            Ok(m) => parts.push((f, m)),
            // a file of no length is an archive somebody is about to fill
            Err(_) if !delete && f.metadata().is_ok_and(|m| m.len() == 0) => {}
            Err(why) => return fail(cmd, &format!("{archive}: {why}; it is left as it is")).max(NOT_MADE),
        }
    }
    let (verbose, flat) = (o.any(&["v", "verbose"]), o.any(&["j", "junk-paths"]));
    let mut out = Out::new();
    let fits = |patterns: &[String], name: &str| patterns.iter().any(|p| wild_str(p, name, true));
    if delete {
        let patterns: Vec<String> = rest.iter().map(|a| a.text.replace('\\', "/")).collect();
        let old = &mut parts[0].1;
        let before = old.len();
        for p in patterns.iter().filter(|p| !old.iter().any(|m| wild_str(p, &m.name, true))) {
            out.fail(cmd, &format!("name not matched: {p}"));
        }
        old.retain(|m| {
            let goes = fits(&patterns, &m.name) && !fits(&without, &m.name);
            if goes && verbose {
                out.line(&format!("deleting: {}", m.name));
            }
            !goes
        });
        if old.len() == before {
            return out.fail(cmd, "nothing to do").max(NOTHING_TO_DO);
        }
    } else {
        let mut names = operands(&rest);
        if o.has("@") {
            match text_of("-") {
                Ok(d) => names.extend(decode(&d).lines().filter(|l| !l.is_empty()).map(str::to_string)),
                Err(e) => return out.fail(cmd, &e).max(NOTHING_TO_DO),
            }
        }
        if names.is_empty() {
            return out.fail(cmd, "nothing to do: no files named").max(NOTHING_TO_DO);
        }
        if let Some(n) = names.iter().find(|n| !exists(n)) {
            return out.fail(cmd, &format!("name not matched: {n}; no archive is written")).max(NOTHING_TO_DO);
        }
        let fresh = beside(&archive);
        let mut words: Vec<Arg> = vec![tar_program(), Arg::typed("--format"), Arg::typed("zip")];
        if let Some(level) = o.digits() {
            let how = if level % 10 == 0 { "compression=store".to_string() } else { format!("compression-level={}", level % 10) };
            words.extend([Arg::typed("--options"), Arg::typed(&format!("zip:{how}"))]);
        }
        words.extend([Arg::typed("-cf"), Arg::given(fresh.clone())]);
        let ascii = names.iter().all(|n| n.is_ascii());
        // @name would be an archive to copy from, and -name an option
        words.extend(names.into_iter().map(|n| Arg::given(if n.starts_with(['@', '-']) { format!(".\\{n}") } else { n })));
        scratch.0.push(fresh.clone());
        sh.fs_touched = true;
        match run_exactly(sh, cmd, &words) {
            Ok(0) => {}
            _ => {
                let left = if there { "the old one is as it was" } else { "no archive is written" };
                // it goes down without a word over a name that the system's code page does not have
                let why = if ascii { "" } else { " (letters of other languages in a name may be too much for it)" };
                return out.fail(cmd, &format!("tar could not pack all of it{why}: {left}")).max(NOT_MADE);
            }
        }
        let mut f = match File::open(&fresh) {
            Ok(f) => f,
            Err(e) => return out.fail(cmd, &format!("{fresh}: {}", io_error(e))).max(NOT_MADE),
        };
        match members(&mut f) {
            Ok(mut new) => {
                // what is being written may be in a folder that is being packed
                let itself = [&archive, &fresh].map(|p| full_path(p).to_lowercase());
                new.retain(|m| !itself.contains(&full_path(&m.name.replace('/', "\\")).to_lowercase()));
                for m in &mut new {
                    if m.name.starts_with("./") {
                        m.shorten(2);
                    }
                }
                let files_only = flat || o.any(&["D", "no-dir-entries"]);
                new.retain(|m| {
                    !m.name.is_empty()
                        && !(files_only && m.name.ends_with('/'))
                        && !fits(&without, &m.name)
                        && (only.is_empty() || fits(&only, &m.name))
                });
                let mut names = std::collections::HashSet::new();
                for m in &mut new {
                    if flat {
                        let name = u16_at(&m.record, 28);
                        let folders = m.record[46..46 + name].iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1);
                        m.shorten(folders);
                    }
                    if !names.insert(m.name.to_lowercase()) {
                        return out
                            .fail(cmd, &format!("two files would both be called {}; no archive is written", m.name))
                            .max(NOTHING_TO_DO);
                    }
                }
                if new.is_empty() {
                    return out.fail(cmd, "nothing to do: every file is left out").max(NOTHING_TO_DO);
                }
                // what is packed now takes the place of what the archive had under the same name
                if let Some((_, old)) = parts.first_mut() {
                    old.retain(|m| !names.contains(&m.name.to_lowercase()));
                }
                if verbose {
                    new.iter().for_each(|m| out.line(&format!("  adding: {}", m.name)));
                }
                parts.push((f, new));
            }
            Err(why) => {
                // as tar made it, which is all there is to it when nothing is to be left out or kept
                drop(f);
                if !parts.is_empty() || !without.is_empty() || !only.is_empty() || flat || o.any(&["D", "no-dir-entries"]) {
                    return out.fail(cmd, &format!("{fresh}: {why}")).max(NOT_MADE);
                }
                return match put_in_place(&fresh, &archive) {
                    Ok(()) => 0,
                    Err(why) => out.fail(cmd, &format!("{archive}: {why}")).max(NOT_MADE),
                };
            }
        }
    }
    sh.fs_touched = true;
    let whole = beside(&archive);
    scratch.0.push(whole.clone());
    let written = write_archive(&whole, &mut parts);
    drop(parts);
    match written.and_then(|()| put_in_place(&whole, &archive)) {
        Ok(()) => 0,
        Err(why) => out.fail(cmd, &format!("{archive}: {why}")).max(NOT_MADE),
    }
}

/// A finished file gets the name of the one it replaces.
fn put_in_place(from: &str, to: &str) -> Result<(), String> {
    if attrs(to).is_some_and(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
        return Err(os_error(ERROR_ACCESS_DENIED));
    }
    if unsafe { MoveFileExW(w(from).as_ptr(), w(to).as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
        return Err(os_error(last_error()));
    }
    Ok(())
}

/// What becomes of files that exist already.
#[derive(Clone, Copy, PartialEq)]
enum Existing {
    Ask,
    Replace,
    Keep,
}

struct Unpack<'a> {
    cmd: &'a str,
    existing: Existing,
    /// -j: everything in one folder
    flat: bool,
    verbose: bool,
    /// something was not replaced because nobody was there to say so
    unanswered: bool,
    out: Out,
    r: i32,
}

impl Unpack<'_> {
    fn complain(&mut self, what: &str) {
        self.r = self.out.fail(self.cmd, what);
    }

    fn may_replace(&mut self, path: &str) -> bool {
        while self.existing == Existing::Ask {
            self.out.flush();
            io::err(&format!("replace {path}? [y]es, [n]o, [A]ll, [N]one: "));
            match io::read_line().as_deref().map(str::trim_start).map(|a| a.chars().next()) {
                Some(Some('y')) => return true,
                Some(Some('n')) => return false,
                Some(Some('A')) => self.existing = Existing::Replace,
                Some(Some('N')) => self.existing = Existing::Keep,
                Some(_) => {}
                None => {
                    io::errln("");
                    self.unanswered = true;
                    self.existing = Existing::Keep;
                }
            }
        }
        self.existing == Existing::Replace
    }

    /// Move what was unpacked in one folder to the folder it is for.
    fn settle(&mut self, from: &str, to: &str) {
        let entries = match list(from) {
            Ok(v) => v,
            Err(code) => return self.complain(&format!("{from}: {}", os_error(code))),
        };
        for e in entries {
            if interrupted() {
                self.r = 1;
                return;
            }
            let (a, b) = (child(from, &e.name), child(to, &e.name));
            let old = attrs(&b);
            let folder = e.is_dir() && !is_link(&a, e.attr);
            if folder && self.flat {
                self.settle(&a, to);
            } else if folder && old.is_some() {
                if old.is_some_and(|x| x & FILE_ATTRIBUTE_DIRECTORY == 0) {
                    self.complain(&format!("{b}: there is a file where a folder is to be"));
                } else {
                    self.settle(&a, &b);
                }
            } else if old.is_some_and(|x| x & FILE_ATTRIBUTE_DIRECTORY != 0) {
                self.complain(&format!("{b}: Is a directory"));
            } else if old.is_none() || self.may_replace(&b) {
                match put_in_place(&a, &b) {
                    Ok(()) if self.verbose => self.out.line(&format!("  extracted: {b}")),
                    Ok(()) => {}
                    Err(why) => self.complain(&format!("{b}: {why}")),
                }
            }
        }
    }
}

pub fn unzip(sh: &mut Shell, cmd: &str, tail: &str) -> i32 {
    let (args, without, _) = lists(split(tail));
    let known = Some("l t p v n o j q quiet");
    let o = match getopt(args, &["d"], Numbers::Flags, known) {
        Ok(o) => o,
        Err(e) => return fail(cmd, &format!("{e} (encrypted archives are not supported)")).max(10),
    };
    let Some(archive) = o.args.first() else {
        return fail(cmd, "usage: unzip [-l | -t | -p] [-o | -n] [-j] archive [file...] [-x file...] [-d folder]").max(10);
    };
    let mut archive = operands(std::slice::from_ref(archive)).remove(0);
    if !exists(&archive) && exists(&format!("{archive}.zip")) {
        archive.push_str(".zip");
    }
    if !is_file(&archive) {
        return fail(cmd, &format!("cannot find or open {archive}, {archive}.zip")).max(9);
    }
    // the files to take and to leave, as tar reads them: patterns in which * goes over separators too
    let mut chosen: Vec<Arg> = Vec::new();
    for p in &without {
        chosen.extend([Arg::typed("--exclude"), Arg::given(p.clone())]);
    }
    if o.args.len() > 1 {
        chosen.push(Arg::typed("--"));
        chosen.extend(o.args[1..].iter().map(|a| Arg::given(a.text.replace('\\', "/"))));
    }
    let tar = |sh: &mut Shell, how: &[Arg]| {
        let words: Vec<Arg> = [&[tar_program()], how, &chosen].concat();
        run_exactly(sh, cmd, &words).unwrap_or(2)
    };
    if o.any(&["l", "v", "p"]) {
        let how = if o.has("p") { "-xOf" } else { "-tvf" };
        return tar(sh, &[Arg::typed(how), Arg::given(archive)]);
    }
    let dest = o.val(&["d"]).map_or(".".to_string(), to_windows);
    let test = o.has("t");
    if !test && !is_dir(&dest) {
        let made = std::fs::create_dir_all(&dest);
        if let Err(e) = made {
            return fail(cmd, &format!("cannot create extraction directory {dest}: {}", io_error(e))).max(2);
        }
    }
    sh.fs_touched = true;
    // everything goes to a folder of its own first, in the place it is for: a damaged archive, an answer
    // of no or a full disk then costs none of the files that are there
    let temp = beside(&join(if test { "." } else { &dest }, "x"));
    if unsafe { CreateDirectoryW(w(&temp).as_ptr(), null()) } == 0 {
        return fail(cmd, &format!("{dest}: {}", os_error(last_error()))).max(2);
    }
    let code = tar(sh, &[Arg::typed("-xf"), Arg::given(archive.clone()), Arg::typed("-C"), Arg::given(temp.clone())]);
    let existing = if o.has("n") || code != 0 {
        Existing::Keep
    } else if o.has("o") {
        Existing::Replace
    } else {
        Existing::Ask
    };
    let mut u = Unpack { cmd, existing, flat: o.has("j"), verbose: false, unanswered: false, out: Out::new(), r: 0 };
    if code == 0 && test {
        u.out.line(&format!("No errors detected in compressed data of {archive}."));
    } else if !test {
        u.settle(&temp, &dest);
    }
    if u.unanswered {
        u.complain("files that were there already are not replaced: -o replaces them, -n leaves them and says nothing");
    }
    if code != 0 {
        u.complain(&format!("{archive}: not all of it could be unpacked"));
        u.r = if code == 1 && !chosen.is_empty() { 11 } else { 2 };
    }
    super::files::remove_all(&temp);
    u.r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip file with files that are stored as they are, and something between the entries as some
    /// programs leave it.
    fn make(path: &std::path::Path, files: &[(&str, &str)]) {
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (name, text) in files {
            let at = out.len() as u32;
            let sizes = [(text.len() as u32).to_le_bytes(), (text.len() as u32).to_le_bytes()].concat();
            let common = [&[20u8, 0, 0, 8, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4][..], &sizes, &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend(&common);
            out.extend(name.as_bytes());
            out.extend(text.as_bytes());
            out.extend(b"gap");
            directory.extend(RECORD.to_le_bytes());
            directory.extend([20, 0]);
            directory.extend(&common);
            directory.extend([0; 10]);
            directory.extend(at.to_le_bytes());
            directory.extend(name.as_bytes());
        }
        let (start, length, count) = (out.len() as u32, directory.len() as u32, files.len() as u16);
        out.extend(directory);
        out.extend(END.to_le_bytes());
        out.extend([0; 4]);
        out.extend([count.to_le_bytes(), count.to_le_bytes()].concat());
        out.extend([length.to_le_bytes(), start.to_le_bytes()].concat());
        out.extend([2, 0]);
        out.extend(b"hi");
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn entries_are_copied_whole() {
        let dir = std::env::temp_dir().join(format!("cmdrs-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.zip"), dir.join("b.zip"), dir.join("c.zip"));
        make(&a, &[("./one.txt", "1"), ("sub/two.txt", "22"), ("three", "333")]);
        make(&b, &[("four", "4444")]);
        let open = |p: &std::path::Path| {
            let mut f = File::open(p).unwrap();
            let m = members(&mut f).unwrap();
            (f, m)
        };
        let (mut first, mut second) = (open(&a), open(&b));
        assert_eq!(first.1.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["./one.txt", "sub/two.txt", "three"]);
        first.1[0].shorten(2);
        first.1.remove(1);
        second.1[0].name.push('!');
        let _ = std::fs::remove_file(&c);
        write_archive(c.to_str().unwrap(), &mut [first, second]).unwrap();
        let (mut f, all) = open(&c);
        assert_eq!(all.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["one.txt", "three", "four"]);
        // the header, the name and the data, and what was behind them
        let want = [("one.txt", "1"), ("three", "333"), ("four", "4444")];
        for (m, (name, text)) in all.iter().zip(want) {
            let mut raw = Vec::new();
            assert_eq!(m.copy(&mut f, &mut raw).unwrap(), m.length);
            assert_eq!(u16_at(&raw, 26), name.len());
            assert_eq!(&raw[30..], format!("{name}{text}gap").as_bytes());
        }
        std::fs::write(&b, "no archive").unwrap();
        assert!(members(&mut File::open(&b).unwrap()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_of_names() {
        let (rest, without, only) = lists(split("-r a.zip d -x *.log sub\\*.tmp -q -i *.txt @ e"));
        assert_eq!(rest.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["-r", "a.zip", "d", "-q", "e"]);
        assert_eq!((without, only), (vec!["*.log".to_string(), "sub/*.tmp".to_string()], vec!["*.txt".to_string()]));
    }
}
