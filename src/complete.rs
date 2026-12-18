//! Reading a command at the prompt, with Tab completion.
//!
//! The console does the line editing (history, arrows, F7) exactly as it does for cmd.exe: the read is
//! asked to return early when Tab is pressed, the line is completed here and handed back to carry on.

use crate::bridge;
use crate::builtin;
use crate::io;
use crate::shell::{Shell, CTRL_C};
use crate::win::*;
use std::collections::HashSet;
use std::sync::atomic::Ordering;

/// The next Tab depends on how a unique match was found, not on whether
/// its spelling happens to name something in the working directory.
#[derive(Default, Clone, Copy, PartialEq)]
enum Next {
    #[default]
    Cycle,
    Folder,
    Value,
}

#[derive(Default)]
pub struct Completer {
    /// the line as the last completion left it: pressing Tab again on it moves to the next match
    last: String,
    /// where the completed word starts in it
    start: usize,
    matches: Vec<String>,
    index: usize,
    force_dirs: bool,
    next: Next,
}

pub enum Input {
    /// the line, and whether a line ending closed it (false: a file or pipe stopped in mid-line)
    Line(String, bool),
    /// A redirected input line terminated by LF only. Preserve it when echoing.
    Lf(String),
    /// Ctrl+C at the prompt
    Interrupted,
    Eof,
}

/// Characters that make cmd put a completed name in quotes.
const QUOTE_CHARS: &str = " &()[]{}^=;!%'+,`~";

fn quote(s: String, slash_style: bool, always: bool) -> String {
    let special = s.char_indices().any(|(i, c)| QUOTE_CHARS.contains(c) && !(slash_style && i == 0 && c == '~'));
    if special || always {
        format!("\"{s}\"")
    } else {
        s
    }
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Programs on PATH whose name starts with `prefix`, without their extension.
fn path_programs(prefix: &str, out: &mut Vec<String>) {
    let exts = Shell::pathext();
    let path = get_env("PATH").unwrap_or_default();
    let first = out.len();
    let mut seen: HashSet<_> = out.iter().map(|s| s.to_ascii_lowercase()).collect();
    for dir in path.split(';') {
        let dir = dir.trim_matches('"').trim_end_matches('\\');
        if dir.is_empty() {
            continue;
        }
        let Ok(it) = Find::new(&format!("{dir}\\{prefix}*")) else { continue };
        for e in it {
            if e.is_dir() {
                continue;
            }
            let Some(dot) = e.name.rfind('.') else { continue };
            if !exts.iter().any(|x| x.eq_ignore_ascii_case(&e.name[dot..])) {
                continue;
            }
            let stem = &e.name[..dot];
            // a short-name match can slip through the wildcard
            if stem.is_empty() || !starts_with_ci(stem, prefix) || !seen.insert(stem.to_ascii_lowercase()) {
                continue;
            }
            out.push(quote(stem.to_string(), false, false));
        }
    }
    out[first..].sort_by_key(|a| a.to_lowercase());
}

/// Read the synopsis only. Keep single-dash and double-dash options in
/// separate cycles, and never insert a placeholder like "when" or "glob".
fn options(command: &str, prefix: &str) -> Option<Vec<String>> {
    let command = match command {
        "la" | "ll" => "ls",
        "egrep" | "fgrep" => "grep",
        name => name,
    };
    let cmd = crate::unix::lookup(command)?;
    let mut completing_value = false;
    let mut found = Vec::new();
    let mut add = |flag: &str| {
        if flag.starts_with(prefix) && flag.starts_with("--") == prefix.starts_with("--") && !found.iter().any(|s| s == flag) {
            found.push(flag.to_owned());
        }
    };
    for flag in cmd.usage.lines().next().unwrap_or("").split([' ', '[', ']', '|']) {
        if !flag.starts_with('-') || flag == "-signal" || (flag == "--yes" && !prefix.starts_with("--y")) {
            continue;
        }
        if command == "grep" && flag.starts_with("-E") && flag.len() > 2 {
            for c in flag[1..].chars() {
                add(&format!("-{c}"));
            }
        } else if let Some((name, value)) = flag.split_once('=') {
            if value == "when" && prefix.strip_prefix(name).is_some_and(|s| s.starts_with('=')) {
                completing_value = true;
                for when in ["auto", "always", "never"] {
                    add(&format!("{name}={when}"));
                }
            } else {
                add(&format!("{name}="));
            }
        } else {
            add(flag);
        }
    }
    if command == "ls" {
        for flag in [
            "-g",
            "-o",
            "-n",
            "-U",
            "-f",
            "-C",
            "-G",
            "-w",
            "--all",
            "--almost-all",
            "--human-readable",
            "--reverse",
            "--recursive",
            "--directory",
            "--classify",
            "--group-directories-first",
            "--no-group",
            "--width=",
        ] {
            add(flag);
        }
    }
    add("--help");
    (completing_value || !found.is_empty()).then_some(found)
}

/// Common verbs are local data. Never run a program just to complete its name.
fn subcommands(command: &str) -> &'static str {
    match command {
        "session" => "list save restore undo delete off",
        "update" => "all windows apps store games self",
        "apt" => "install remove search show list update upgrade",
        "apt-get" => "install remove update upgrade",
        "git" => {
            "status add branch checkout clone commit diff fetch init log merge pull push rebase remote reset restore \
                  revert show stash switch tag worktree bisect blame cherry-pick clean config describe grep help mv reflog rm submodule"
        }
        "cargo" => {
            "build check test run add bench clean clippy doc fetch fix fmt help init install metadata new publish remove \
                    search tree uninstall update version"
        }
        "npm" | "pnpm" => "install run test start add config exec init list outdated pack publish remove uninstall update",
        _ => "",
    }
}

/// Whether another command begins after `before`, the command typed so far: after the DO of a FOR, or an ELSE.
fn leads_on(before: &str) -> bool {
    let before = before.trim_end();
    ["do", "else"].iter().any(|w| {
        let cut = before.len().saturating_sub(w.len());
        before.get(cut..).is_some_and(|end| end.eq_ignore_ascii_case(w)) && before[..cut].trim_end().ends_with(')')
    })
}

/// Whether a bracket after `before` holds commands. The one of FOR ... IN holds names, and among the
/// arguments of a command it is a character like any other.
fn opens_block(before: &str) -> bool {
    let mut words = before.trim_start_matches([' ', '\t', '@']).split_ascii_whitespace();
    match words.next() {
        None => true,
        Some(w) => leads_on(before) || (w.eq_ignore_ascii_case("if") && words.next().is_some()),
    }
}

/// Whether a quote after `before` begins the command that FOR /F is to run: for /f %i in ('git status') ...
fn runs_for(before: &str) -> bool {
    let mut words = before.trim_start_matches([' ', '\t', '@']).split_ascii_whitespace();
    before.trim_end().ends_with('(')
        && words.next().is_some_and(|w| w.eq_ignore_ascii_case("for"))
        && words.next().is_some_and(|w| w.eq_ignore_ascii_case("/f"))
}

/// A command with the alias it begins with replaced by what that stands for. An alias of several commands
/// is left alone: which of them the arguments go to is for the shell to say.
fn unalias(sh: &Shell, text: &str) -> String {
    let (name, rest) = text.split_once([' ', '\t']).unwrap_or((text, ""));
    let found = crate::unix::alias_list(sh)
        .into_iter()
        .find_map(|e| e.split_once('=').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, t)| t.trim_end_matches("$*").to_string()));
    match found {
        Some(target) if !target.contains(['$', '|', '&', '<', '>']) => format!("{} {rest}", target.trim()),
        _ => text.to_string(),
    }
}

/// What could complete the word at the end of the line, and where it starts.
fn candidates(sh: &Shell, line: &str, force_dirs: bool) -> (usize, Vec<String>, Next) {
    // Where the word to complete starts. cmd breaks at the characters that make it quote a name (so not
    // at < > |). With the bridge on, redirections and pipes start a word too, and ~ and % stay in it
    // (~/src, %PATH%).
    let strict = sh.bridge_mode == 0;
    let breaks = |c: char| {
        if strict {
            // a slash starts a word as well: to cmd it begins a switch, it is not part of a path
            c == '\t' || c == '/' || QUOTE_CHARS.contains(c)
        } else {
            matches!(c, ' ' | '\t' | '<' | '>' | '|' | '&' | '(' | ')' | '=')
        }
    };
    let mut start = 0;
    let mut cmd_start = 0;
    let mut token_start = 0;
    let mut inq = false;
    let mut opened = 0;
    for (i, c) in line.char_indices() {
        if c == '"' {
            inq = !inq;
            if inq {
                opened = i;
            }
        } else if !inq {
            if breaks(c) {
                start = i + 1;
                if c != '=' {
                    token_start = start;
                }
            }
            let before = &line[cmd_start..i];
            if matches!(c, '|' | '&')
                || (c == '(' && (strict || opens_block(before)))
                || (!strict && matches!(c, ' ' | '\t') && leads_on(before))
            {
                cmd_start = i + 1;
            } else if !strict && matches!(c, '\'' | '`') && runs_for(before) {
                cmd_start = i + 1;
                start = cmd_start;
                token_start = start;
            }
        }
    }
    // a quote left open starts the word, wherever it is, and the completed name closes it
    if inq {
        start = opened;
    }
    // a word typed with quotes in it comes back in quotes
    let quoted = line[start..].contains('"');
    // (in cmd's own rules a pipe does not start a word, so the command can begin after the word does)
    let cmd_start = cmd_start.min(start);
    let word = line[start..].replace('"', "");
    let before = line[cmd_start..start].trim_start_matches([' ', '\t', '@']);
    let first_word = before.trim().is_empty();
    let aliased = |text: &str| if sh.fancy && cmd_start == 0 && !first_word { unalias(sh, text) } else { text.to_string() };
    let before = aliased(before);
    let command = before.split([' ', '\t', '/', '.', '\\']).next().unwrap_or("").to_ascii_lowercase();
    let bridge = sh.bridge_mode >= 1;
    let redirect = bridge && line[..token_start].trim_end().ends_with(['<', '>']);
    let dirs_only = force_dirs || (!redirect && matches!(command.as_str(), "cd" | "chdir" | "md" | "mkdir" | "rd" | "rmdir" | "pushd"));
    let mut out: Vec<String> = Vec::new();

    if bridge {
        // '=' begins a path value, but a known enum completes the whole option.
        let token = &line[token_start..];
        let context = line[cmd_start..token_start].trim_start_matches([' ', '\t', '@']);
        let args = crate::unix::split(&aliased(context));
        if !force_dirs && !redirect && !quoted && !args.is_empty() && !args.iter().any(|a| !a.quoted && a.text == "--") {
            if token.starts_with('-') {
                if let Some(flags) = options(&command, token) {
                    let next = if flags.len() == 1 && flags[0] == "--color=" { Next::Value } else { Next::Cycle };
                    return (token_start, flags, next);
                }
            } else if args.len() == 1 && !token.contains('=') {
                let verbs = subcommands(&command);
                if !verbs.is_empty() {
                    let found = verbs.split_ascii_whitespace().filter(|v| v.starts_with(token)).map(str::to_owned).collect();
                    return (start, found, Next::Cycle);
                }
            }
        }
        // %PA<Tab> -> %PATH%
        if word.matches('%').count() % 2 == 1 {
            let p = word.rfind('%').unwrap_or(0);
            let prefix = &word[p + 1..];
            let mut names: Vec<String> = env_entries(&env_block())
                .into_iter()
                .map(|(k, _)| k)
                .filter(|k| !k.starts_with('=') && starts_with_ci(k, prefix))
                .collect();
            names.sort_by_key(|a| a.to_lowercase());
            let q = if quoted { "\"" } else { "" };
            return (start, names.into_iter().map(|n| format!("{q}{}%{n}%{q}", &word[..p])).collect(), Next::Cycle);
        }
        if word == "~" {
            return (start, vec!["~/".to_string()], Next::Folder);
        }
    }

    let cut = word.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
    let (typed_dir, partial) = word.split_at(cut);
    let slash_style = bridge && !word.contains('\\') && (typed_dir.contains('/') || typed_dir.starts_with('~'));
    let look = if bridge { bridge::to_windows(&sh.percent_expand(typed_dir)) } else { typed_dir.to_string() };
    let render = |name: &str, is_dir: bool| {
        let mut path = format!("{typed_dir}{name}");
        if is_dir && slash_style {
            path.push('/');
        }
        quote(path, slash_style, quoted)
    };

    let mut entries: Vec<(String, bool)> = Vec::new();
    if let Ok(it) = Find::new(&format!("{look}{partial}*")) {
        for e in it {
            if e.is_dots() || (dirs_only && !e.is_dir()) {
                continue;
            }
            let d = e.is_dir();
            entries.push((e.name, d));
        }
    }

    let command_arg = ["man", "help", "which", "sudo"].iter().any(|c| before.trim_end().eq_ignore_ascii_case(c));
    if bridge && (first_word || command_arg) && cut == 0 && !dirs_only && !quoted {
        // Bare command names only. A path prefix such as ./ opts into files.
        let exts = Shell::pathext();
        let runnable = |name: &str| name.rfind('.').is_some_and(|dot| exts.iter().any(|x| x.eq_ignore_ascii_case(&name[dot..])));
        for (name, d) in &entries {
            if !d && runnable(name) {
                out.push(render(name, false));
            }
        }
        if first_word && sh.fancy && cmd_start == 0 {
            for entry in crate::unix::alias_list(sh) {
                if let Some((name, _)) = entry.split_once('=') {
                    if starts_with_ci(name, partial) {
                        out.push(name.to_owned());
                    }
                }
            }
        }
        for name in builtin::TABLE.iter().map(|c| c.name).chain(crate::unix::names()) {
            if starts_with_ci(name, partial) && !out.iter().any(|s| s.eq_ignore_ascii_case(name)) {
                out.push(name.to_string());
            }
        }
        path_programs(partial, &mut out);
        // nothing of that name runs, but typing the name of a document opens it
        if out.is_empty() && first_word {
            out.extend(entries.iter().filter(|(_, d)| !d).map(|(name, _)| render(name, false)));
        }
        return (start, out, Next::Cycle);
    }

    for (name, d) in &entries {
        out.push(render(name, *d));
    }
    if slash_style && partial.len() <= 1 {
        // /c/ and /mnt/c/ name drives
        let prefix = if typed_dir == "/" {
            Some("/")
        } else if typed_dir.eq_ignore_ascii_case("/mnt/") {
            Some("/mnt/")
        } else {
            None
        };
        if let Some(prefix) = prefix {
            for letter in 'a'..='z' {
                if starts_with_ci(&letter.to_string(), partial)
                    && bridge::drive_exists(letter)
                    && (prefix != "/" || !is_dir(&format!("\\{letter}")))
                {
                    out.push(format!("{prefix}{letter}/"));
                }
            }
        }
    }
    // A slash can name a drive or start a cmd switch. Keep paths first,
    // especially for /c and /mnt, and never mix switches into folder keys.
    if bridge && !force_dirs && !redirect && !quoted && typed_dir == "/" && !before.split_whitespace().any(|s| s == "--") {
        if let Some(cmd) = builtin::TABLE.iter().find(|c| c.name == command) {
            let synopsis = cmd.help.lines().take_while(|s| !s.is_empty());
            for flag in synopsis.flat_map(|line| line.split([' ', '[', ']', '|'])) {
                if flag.starts_with('/') && flag != "/n" && starts_with_ci(flag, &word) && !out.iter().any(|s| s.eq_ignore_ascii_case(flag))
                {
                    out.push(flag.to_owned());
                }
            }
        }
    }
    let next =
        if out.len() == 1 && (entries.first().is_some_and(|(_, dir)| *dir) || out[0].ends_with('/')) { Next::Folder } else { Next::Cycle };
    (start, out, next)
}

impl Completer {
    pub fn reset(&mut self) {
        self.matches.clear();
        self.last.clear();
    }

    /// A second Tab on a unique folder can descend instead of repeating
    /// the same name. Keep a multiple-match cycle at its original level.
    pub fn at_cursor(&mut self, sh: &Shell, line: &mut Vec<char>, at: &mut usize, backwards: bool) {
        let mut head: String = line[..*at].iter().collect();
        if sh.bridge_mode >= 1 && !backwards && head == self.last && self.matches.len() == 1 {
            match self.next {
                Next::Cycle => {}
                Next::Value => self.reset(),
                Next::Folder => {
                    if !self.matches[0].trim_matches('"').ends_with(['/', '\\']) {
                        head.push('\\');
                    }
                    self.reset();
                }
            }
        }
        if let Some(new) = self.complete(sh, &head, backwards, false) {
            // A closing quote or a suffix already to the right of the
            // cursor belongs to this completion. Leave later words alone.
            let mut end = *at;
            while end < line.len() && !matches!(line[end], ' ' | '\t' | '|' | '&' | '<' | '>' | '/' | '\\') {
                end += 1;
            }
            let suffix: String = line[*at..end].iter().collect();
            if new.len() < head.len() + suffix.len() || !new.ends_with(&suffix) {
                end = *at;
            }
            line.splice(..end, new.chars());
            *at = new.chars().count();
        }
    }

    /// The line with its last word completed, or `None` when nothing matches.
    pub fn complete(&mut self, sh: &Shell, typed: &str, backwards: bool, force_dirs: bool) -> Option<String> {
        if !self.matches.is_empty() && typed == self.last && self.force_dirs == force_dirs {
            let n = self.matches.len();
            self.index = if backwards { (self.index + n - 1) % n } else { (self.index + 1) % n };
        } else {
            let (start, found, next) = candidates(sh, typed, force_dirs);
            self.next = next;
            if found.is_empty() {
                self.matches.clear();
                return None;
            }
            self.index = if backwards { found.len() - 1 } else { 0 };
            self.start = start;
            self.force_dirs = force_dirs;
            self.matches = found;
            self.last = typed.to_string();
        }
        let mut line = String::with_capacity(self.start + self.matches[self.index].len());
        line.push_str(&self.last[..self.start]);
        line.push_str(&self.matches[self.index]);
        self.last = line.clone();
        Some(line)
    }
}

/// The cells text takes on this console. Only text with something other than plain letters takes a try to tell.
fn cells(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    crate::terminal::extent(text.chars(), 0, usize::MAX, crate::terminal::joins())
}

/// Replace the text on the input line: `typed` ends at the cursor, `old_cells` is all that is shown.
fn redraw(typed: &str, old_cells: usize, new: &str) {
    let h = io::stdout();
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(h, &mut info) } == 0 || info.dwSize.x <= 0 {
        return;
    }
    let width = info.dwSize.x as i64;
    // the line began this many cells before the cursor
    let origin = (info.dwCursorPosition.y as i64 * width + info.dwCursorPosition.x as i64 - cells(typed) as i64).max(0);
    unsafe { SetConsoleCursorPosition(h, COORD { x: (origin % width) as i16, y: (origin / width) as i16 }) };
    io::out(new);
    let extra = old_cells.saturating_sub(cells(new));
    if extra > 0 && unsafe { GetConsoleScreenBufferInfo(h, &mut info) } != 0 {
        let mut n = 0u32;
        unsafe { FillConsoleOutputCharacterW(h, b' ' as u16, extra as u32, info.dwCursorPosition, &mut n) };
    }
}

/// Read one command line. `keys` are the control characters that complete file names and folder names
/// (both Tab unless the registry says otherwise; 0 turns one off).
pub fn read_command(sh: &Shell, comp: &mut Completer, keys: (u16, u16)) -> Input {
    comp.reset();
    let hin = io::stdin();
    if !io::is_console(hin) {
        return match io::read_line_full() {
            Some((l, true, false)) => Input::Lf(l),
            Some((l, complete, _)) => Input::Line(l, complete),
            None => Input::Eof,
        };
    }
    let mut mask = 0u32;
    if io::is_console(io::stdout()) {
        for k in [keys.0, keys.1] {
            if (1..32).contains(&k) {
                mask |= 1 << k;
            }
        }
    }
    let mut buf = vec![0u16; 8192];
    let mut initial = 0usize;
    loop {
        let mut ctl = CONSOLE_READCONSOLE_CONTROL {
            nLength: std::mem::size_of::<CONSOLE_READCONSOLE_CONTROL>() as u32,
            nInitialChars: initial as u32,
            dwCtrlWakeupMask: mask,
            dwControlKeyState: 0,
        };
        let mut n = 0u32;
        unsafe { SetLastError(0) };
        if unsafe { ReadConsoleW(hin, buf.as_mut_ptr(), buf.len() as u32, &mut n, &mut ctl) } == 0 {
            return Input::Eof;
        }
        if n == 0 {
            // Ctrl+C abandons the read, and that is the interruption. The handler thread only raises a
            // flag (and never runs when a parent left Ctrl+C ignored); it is cleared before the next command.
            if last_error() == ERROR_OPERATION_ABORTED || CTRL_C.swap(false, Ordering::SeqCst) {
                return Input::Interrupted;
            }
            return Input::Eof;
        }
        let got = &buf[..n as usize];
        let key_at = got.iter().position(|&u| u < 32 && u != 13 && u != 10 && mask & (1 << u) != 0);
        let Some(pos) = key_at else {
            let mut s = String::from_utf16_lossy(got);
            while s.ends_with('\n') || s.ends_with('\r') {
                s.pop();
            }
            // Ctrl+Z ends the line where it was typed
            if let Some(z) = s.find('\x1a') {
                s.truncate(z);
            }
            return Input::Line(s, true);
        };
        let key = got[pos];
        let typed = String::from_utf16_lossy(&got[..pos]);
        let shown = cells(&String::from_utf16_lossy(&got[..n as usize - 1]));
        let backwards = ctl.dwControlKeyState & SHIFT_PRESSED != 0;
        let force_dirs = key == keys.1 && keys.1 != keys.0;
        let new = comp.complete(sh, &typed, backwards, force_dirs).unwrap_or_else(|| typed.clone());
        redraw(&typed, shown.max(cells(&typed)), &new);
        let units: Vec<u16> = new.encode_utf16().take(buf.len() - 2).collect();
        buf[..units.len()].copy_from_slice(&units);
        initial = units.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_slots_stay_commands() {
        let sh = Shell::new();
        for (prefix, expected) in
            [("git sta", "status"), ("echo ok && git sta", "status"), ("cargo bu", "build"), ("npm ins", "install"), ("man gre", "grep")]
        {
            let (_, matches, next) = candidates(&sh, prefix, false);
            assert!(next == Next::Cycle);
            assert_eq!(matches[0], expected);
        }
        assert!(candidates(&sh, "git nosuchverb", false).1.is_empty());
        assert!(candidates(&sh, "git add src", false).1.contains(&"src".to_string()));
    }

    #[test]
    fn brackets_hold_names_or_commands() {
        // (the tests run in the folder of the project)
        let sh = Shell::new();
        let first = |line: &str| candidates(&sh, line, false).1.first().cloned().unwrap_or_default();
        for line in
            ["for %i in (COMMERC", "for /r . %i in (a COMMERC", "FOR /f %i in (COMMERC", "echo (COMMERC", "copy (COMMERC", "type COMMERC"]
        {
            assert_eq!(first(line), "COMMERCIAL-LICENSE.md", "{line}");
        }
        for line in [
            "(git sta",
            "if 1==1 (git sta",
            "if exist x (echo a) else (git sta",
            "if exist x (echo a) else git sta",
            "for %i in (a b) do git sta",
            "for %i in (a b) do (git sta",
            "for %i in (a b) do @git sta",
            "for /f %i in ('git sta",
            "for /f \"usebackq\" %i in (`git sta",
        ] {
            assert_eq!(first(line), "status", "{line}");
        }
        for line in ["if 1==1 (gre", "for %i in (a) do gre", "(gre"] {
            assert_eq!(first(line), "grep", "{line}");
        }
        // a first word is something to run, else a document, and never a folder without ./
        assert_eq!(first("COMMERC"), "COMMERCIAL-LICENSE.md");
        assert_eq!(first("if 1==1 (COMMERC"), "COMMERCIAL-LICENSE.md");
        assert_eq!(first("man COMMERC"), "");
        assert_eq!(first("instal"), "install.cmd");
        // (a file of one's own, ignored by git, may still begin so: only the folder is ruled out)
        assert!(!candidates(&sh, "installe", false).1.iter().any(|c| c.trim_end_matches(['/', '\\']).eq_ignore_ascii_case("installer")));
        assert_eq!(first("./installe"), "./installer/");
    }

    #[test]
    fn command_arguments() {
        let mut sh = Shell::new();
        let mut c = Completer::default();
        assert_eq!(c.complete(&sh, "ls -", false, false).unwrap(), "ls -l");
        assert_eq!(c.complete(&sh, "ls -l", false, false).unwrap(), "ls -a");
        assert_eq!(c.complete(&sh, "ls -a", true, false).unwrap(), "ls -l");
        c.reset();
        assert_eq!(c.complete(&sh, "ls -l", false, false).unwrap(), "ls -l");
        assert_eq!(c.complete(&sh, "ls --co", false, false).unwrap(), "ls --color=");
        assert_eq!(c.complete(&sh, "ls --color=al", false, false).unwrap(), "ls --color=always");
        assert_eq!(c.complete(&sh, "ls --color=z", false, false), None);
        assert_eq!(c.complete(&sh, "echo x|GREP --incl", false, false).unwrap(), "echo x|GREP --include=");
        assert_eq!(c.complete(&sh, "cd . && session res", false, false).unwrap(), "cd . && session restore");
        assert_eq!(c.complete(&sh, "mkdir -", false, false).unwrap(), "mkdir -p");
        assert!(candidates(&sh, "dir /b", false).1.contains(&"/B".to_string()));
        assert!(candidates(&sh, "grep -", false).1.contains(&"-i".to_string()));
        assert!(candidates(&sh, "ls -", false).1.iter().all(|s| !s.starts_with("--")));
        assert!(candidates(&sh, "ls --", false).1.iter().all(|s| s.starts_with("--")));
        for input in ["ls -- --col", "ls > --col", "ls \"--col", "other --col"] {
            assert!(!candidates(&sh, input, false).1.contains(&"--color=".to_string()));
        }
        sh.bridge_mode = 0;
        assert!(!candidates(&sh, "ls --col", false).1.contains(&"--color=".to_string()));
    }

    #[test]
    fn variable_in_folder() {
        let sh = Shell::new();
        let (_, found, _) = candidates(&sh, r"cd %SystemRoot%\System3", false);
        assert!(found.iter().any(|s| s.eq_ignore_ascii_case(r#""%SystemRoot%\System32""#)), "{found:?}");
    }

    #[test]
    fn cycling() {
        let sh = Shell::new();
        let mut c = Completer::default();
        // Use "set" because a local session.cmd takes priority over "se".
        let first = c.complete(&sh, "set", false, false).unwrap();
        assert_eq!(first, "set");
        let second = c.complete(&sh, &first, false, false).unwrap();
        assert_eq!(second, "setlocal");
        let back = c.complete(&sh, &second, true, false).unwrap();
        assert_eq!(back, "set");
    }

    #[test]
    fn slash_paths() {
        let sh = Shell::new();
        let (start, found, _) = candidates(&sh, "cd /c/Win", false);
        assert_eq!(start, 3);
        assert!(found.iter().any(|f| f == "/c/Windows/"), "{found:?}");
        let (_, found, _) = candidates(&sh, "cd C:\\Win", false);
        assert!(found.iter().any(|f| f == "C:\\Windows"), "{found:?}");
        let (_, found, _) = candidates(&sh, "dir /mnt/c/Win", false);
        assert!(found.iter().any(|f| f == "/mnt/c/Windows/"), "{found:?}");
        let (_, found, _) = candidates(&sh, "echo %SystemR", false);
        assert!(found.len() == 1 && found[0].eq_ignore_ascii_case("%SystemRoot%"), "{found:?}");
        let (_, found, _) = candidates(&sh, "cd ~", false);
        assert_eq!(found, vec!["~/"]);
    }

    #[test]
    fn names_with_spaces_are_quoted() {
        let sh = Shell::new();
        // as in cmd, a name with a space is completed from an opening quote
        let (_, found, _) = candidates(&sh, "cd \"/c/Program F", false);
        assert!(found.iter().any(|f| f == "\"/c/Program Files/\""), "{found:?}");
        // and the word can carry on after the closing quote
        let (start, found, _) = candidates(&sh, "cd \"/c/Program Files/\"Common", false);
        assert_eq!(start, 3);
        assert!(found.iter().any(|f| f == "\"/c/Program Files/Common Files/\""), "{found:?}");
    }
}
