//! Human-readable output only. Redirects, --plain and -b keep the TSV contract.
use super::*;

pub(super) fn table(o: &Options) -> bool {
    !o.plain && !o.bytes && crate::terminal::styled()
}

fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

use crate::terminal::{fit, safe, width, Palette};

pub(super) fn results(best: &Ranked, o: &Options, out: &mut Out) {
    let p = Palette::new(out.colours());
    let (cyan, bold, dim, reset) = (p.accent, p.bold, p.muted, p.off);
    let cols = crate::terminal::columns();
    let count = best.len().min(o.limit);
    let mode = if o.allocated { "Allocated" } else { "Logical" };
    let title = if o.watch { "Largest files  /  Live" } else { "Largest files" };
    out.line("");
    if count == 0 {
        out.line(&format!("  {cyan}No matching files{reset}"));
        out.flush();
        return;
    }
    let detail = if cols >= 56 { format!("   {dim}{mode} size  /  {} shown{reset}", group(count as u64)) } else { String::new() };
    out.line(&format!("  {bold}{title}{reset}{detail}"));
    // Once the root is visible there is no need to repeat it for each row.
    let root =
        o.roots.first().filter(|root| o.roots.len() == 1 && root.parent().is_some() && best.first().is_some_and(|(_, p)| p != *root));
    if let Some(root) = root {
        out.line(&format!("  {dim}{}{reset}", fit(&root.to_string_lossy(), cols.saturating_sub(2))));
    }
    let rank = count.to_string().len().max(2);
    let bars = if cols >= 85 { 10 } else { 0 };
    let prefix = 2 + rank + 2 + 11 + 2 + if bars > 0 { bars + 2 } else { 0 };
    let available = cols.saturating_sub(prefix);
    let folders = available >= 47;
    let longest = best.iter().take(count).filter_map(|(_, p)| p.file_name()).map(|s| width(&s.to_string_lossy())).max().unwrap_or(0);
    let name_col = if folders { longest.clamp(14, available / 2) } else { available };
    let folder_col = available.saturating_sub(name_col + 2);
    let label = if folders { format!("{:<name_col$}  Folder", "File") } else { "Path".to_owned() };
    let gap = if bars > 0 { "  Relative    " } else { "  " };
    if cols >= 32 {
        out.line(&format!("  {dim}{:>rank$}  {:>11}{gap}{label}{reset}", "#", "Size"));
        p.rule(out, cols - 2);
    }
    let max = best.first().map_or(0, |(Reverse(n), _)| *n);
    let mut clipped = false;
    for (i, (Reverse(n), path)) in best.iter().take(count).enumerate() {
        if out.stop() {
            break;
        }
        let mut line = format!("  {dim}{:>rank$}{reset}  {cyan}{:>11}{reset}  ", i + 1, display_size(*n));
        if bars > 0 {
            p.bar(&mut line, *n, max, bars, cyan);
            line.push_str("  ");
        }
        let path = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
        if cols < 32 {
            out.line(line.trim_end());
            line = "  ".to_string();
            line.push_str(&safe(&path.to_string_lossy()));
        } else if folders {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_string_lossy();
            clipped |= width(&name) > name_col || width(&folder) > folder_col;
            let text = fit(&name, name_col);
            let padding = " ".repeat(name_col.saturating_sub(width(&text)) + 2);
            line.push_str(&format!("{bold}{text}{reset}{padding}{dim}{}{reset}", fit(&folder, folder_col)));
        } else {
            let path = path.to_string_lossy();
            clipped |= width(&path) > available;
            let file = Path::new(path.as_ref()).file_name().unwrap_or_default().to_string_lossy();
            if width(&path) > available && width(&file) + 4 <= available {
                line.push_str(&format!("...\\{file}", file = safe(&file)));
            } else {
                line.push_str(&fit(&path, available));
            }
        }
        out.line(&line);
    }
    if clipped && !o.watch {
        out.line(&format!("  {dim}Use --plain for full paths{reset}"));
    }
    out.flush();
}

pub(super) fn style(o: &Options) -> bool {
    table(o) && crate::terminal::enabled(io::stderr())
}

fn metrics(files: u64, dirs: u64, elapsed: Duration) -> [(&'static str, String); 4] {
    let seconds = elapsed.as_secs_f64();
    let time = if seconds < 1.0 { format!("{:.2} ms", seconds * 1000.0) } else { format!("{seconds:.2} s") };
    let rate = if seconds < 0.001 || files == 0 { "-".into() } else { group((files as f64 / seconds).round() as u64) };
    [("Files", group(files)), ("Folders", group(dirs)), ("Avg files/s", rate), ("Elapsed", time)]
}

fn summary(fields: &[(&str, String)], cols: usize, p: Palette) -> Vec<String> {
    let widest = fields.iter().map(|(k, v)| k.len().max(v.len())).max().unwrap_or(1);
    let per_row = if cols >= 4 * widest + 12 {
        4
    } else if cols >= 2 * widest + 4 {
        2
    } else {
        1
    };
    let stride = widest + 4;
    let mut lines = Vec::new();
    for row in fields.chunks(per_row) {
        let mut labels = String::new();
        let mut values = String::new();
        for (k, v) in row {
            labels.push_str(&format!("{k:<stride$}"));
            values.push_str(&format!("{v:<stride$}"));
        }
        lines.push(format!("  {}{}{}", p.muted, fit(labels.trim_end(), cols), p.off));
        lines.push(format!("  {}{}{}{}", p.bold, p.accent, fit(values.trim_end(), cols), p.off));
    }
    lines
}

pub(super) fn status(o: &Options, s: &State, start: Instant, done: bool) -> bool {
    if !table(o) || !io::is_console(io::stderr()) {
        return false;
    }
    let colour = style(o);
    let p = Palette::new(colour);
    let clear = if colour { "\r\x1b[2K" } else { "" };
    let cols = crate::terminal::columns().saturating_sub(2);
    let fields = metrics(s.files.load(Relaxed), s.dirs.load(Relaxed), start.elapsed());
    if done {
        let lines = summary(&fields, cols, p);
        io::errln(&format!("{clear}{}", lines.join("\r\n")));
        return true;
    }
    let mut text = format!("Scanning  {}  {} files", fields[3].1, fields[0].1);
    let mut add = |extra: String| {
        if text.len() + extra.len() + 3 <= cols {
            text.push_str("   ");
            text.push_str(&extra);
        }
    };
    if fields[2].1 != "-" {
        add(format!("{} files/s", fields[2].1));
    }
    add(format!("{} folders", fields[1].1));
    if let Some((Reverse(n), _)) = s.best.lock().unwrap().first() {
        add(format!("Largest {}", display_size(*n)));
    }
    let line = format!("{clear}  {}{}{}", p.accent, fit(&text, cols), p.off);
    if colour {
        io::err(&line)
    } else {
        io::errln(&line)
    }
    true
}

pub(super) fn warn(o: &Options, text: &str) {
    if style(o) {
        io::errln(&format!("\r\x1b[2K  \x1b[93mPartial results\x1b[0m  {}", safe(text)));
    } else {
        io::errln(&format!("largest: incomplete scan ({text})"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn summary_keeps_counts_and_rate_on_narrow_terminals() {
        let fields = metrics(9452629, 937471, Duration::from_millis(18770));
        for cols in [18, 42, 77, 117] {
            let lines = summary(&fields, cols, Palette::new(false));
            assert!(lines.iter().all(|l| l.len() <= cols + 2));
            for value in ["9,452,629", "937,471", "503,603", "18.77 s"] {
                assert!(lines.join(" ").contains(value));
            }
        }
        assert_eq!(metrics(1, 0, Duration::ZERO)[2].1, "-");
    }

    #[test]
    fn names_fit_without_splitting_wide_characters() {
        for n in 0..50 {
            assert!(width(&fit(r"C:\写真\example folder\movie.mp4", n)) <= n);
        }
        assert_eq!(fit("abc\x1b[0m", 20), "abc?[0m");
        assert_eq!(group(9458738), "9,458,738");
    }
}
