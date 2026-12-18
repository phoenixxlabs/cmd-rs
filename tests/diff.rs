//! Differential tests: every `tests/cases/*.bat` is run by the real cmd.exe and by cmd-rs in the same
//! folder with the same environment, and stdout, stderr and the exit code must match byte for byte.
//!
//! `name.in` beside a case is fed to stdin; `name.args` is appended to the command line.
//! Run one case with `CASE=name cargo test --test diff -- --nocapture`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Outcome {
    stdout: String,
    stderr: String,
    code: i32,
}

/// Things that legitimately differ between two runs: the clock and the free space on the disk.
fn normalise(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let b = line.as_bytes();
        let digit = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_digit());
        // "10/12/2026  14:54 ..." in a DIR listing
        if b.len() >= 17 && digit(0) && b[2] == b'/' && b[5] == b'/' && &b[10..12] == b"  " && digit(12) && b[14] == b':' && digit(15) {
            out.push_str(&line[..12]);
            out.push_str("HH:MM");
            out.push_str(&line[17..]);
            continue;
        }
        // a bare "14:54" from TIME /T
        let t = line.trim_end();
        if t.len() == 5 && digit(0) && digit(1) && b[2] == b':' && digit(3) && digit(4) {
            out.push_str("HH:MM");
            out.push_str(&line[5..]);
            continue;
        }
        if let Some(pos) = line.find(" bytes free") {
            let start = line[..pos].rfind(|c: char| !(c.is_ascii_digit() || c == ',')).map_or(0, |i| i + 1);
            let width = pos - start;
            out.push_str(&line[..start]);
            out.push_str(&format!("{:>width$}", "N"));
            out.push_str(&line[pos..]);
            continue;
        }
        out.push_str(line);
    }
    out
}

fn fresh(dir: &Path) {
    for _ in 0..50 {
        // junctions and read-only files are removed the same way cmd does it
        let _ = Command::new("cmd.exe").args(["/d", "/c", "rd", "/s", "/q"]).arg(dir).stdout(Stdio::null()).stderr(Stdio::null()).status();
        if !dir.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // what an earlier case left behind would change the result of this one
    assert!(!dir.exists(), "{} cannot be emptied (is CARGO_TARGET_DIR a Windows path, with backslashes?)", dir.display());
    fs::create_dir_all(dir).unwrap();
}

fn run(shell: &str, sandbox: &Path, tmp: &Path, script: &str, args: &str, input: &[u8]) -> Outcome {
    fresh(sandbox);
    fresh(tmp);
    fs::write(sandbox.join("t.bat"), script.replace("\r\n", "\n").replace('\n', "\r\n")).unwrap();
    fs::write(tmp.join("stdin.txt"), input).unwrap();
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let mut cmd = Command::new(shell);
    cmd.raw_arg(format!("/d /c t.bat {args}"));
    cmd.current_dir(sandbox).env_clear();
    for (k, v) in [
        ("SystemRoot", root.clone()),
        ("windir", root.clone()),
        ("SystemDrive", root[..2].to_string()),
        ("ComSpec", format!("{root}\\system32\\cmd.exe")),
        ("PATH", format!("{root}\\system32;{root}")),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD".to_string()),
        ("TEMP", tmp.display().to_string()),
        ("TMP", tmp.display().to_string()),
        ("USERPROFILE", tmp.display().to_string()),
        ("USERNAME", "tester".to_string()),
        ("OS", "Windows_NT".to_string()),
        ("PROCESSOR_ARCHITECTURE", "AMD64".to_string()),
        ("NUMBER_OF_PROCESSORS", "4".to_string()),
        // the shell being tested, for cases that start it themselves
        ("SUT", shell.to_string()),
    ] {
        cmd.env(k, v);
    }
    let stdin = fs::File::open(tmp.join("stdin.txt")).unwrap();
    let child = cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // a script that never ends (in either shell) must not hang the whole run
    let pid = child.id();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = done.clone();
    let watchdog = std::thread::spawn(move || {
        for _ in 0..300 {
            if flag.load(std::sync::atomic::Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = Command::new("taskkill").args(["/t", "/f", "/pid", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        true
    });
    let mut out = child.wait_with_output().unwrap();
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    if watchdog.join().unwrap() {
        out.stdout.extend_from_slice(b"\r\n<<< TIMED OUT after 30 s >>>\r\n");
    }
    // the one line that names the shell under test is the only place its path may differ
    let clean = |b: &[u8]| {
        let text = normalise(b);
        let mut kept = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            if line.starts_with("SUT=") {
                kept.push_str(&line.replace(shell, "SUT"));
            } else {
                kept.push_str(line);
            }
        }
        kept
    };
    Outcome { stdout: clean(&out.stdout), stderr: clean(&out.stderr), code: out.status.code().unwrap_or(-1) }
}

use std::os::windows::process::CommandExt;

fn visible(s: &str) -> String {
    s.replace("\r\n", "\u{23ce}\n").replace('\r', "<CR>")
}

fn first_difference(a: &str, b: &str) -> String {
    let (la, lb): (Vec<&str>, Vec<&str>) = (a.split_inclusive('\n').collect(), b.split_inclusive('\n').collect());
    for i in 0..la.len().max(lb.len()) {
        let (x, y) = (la.get(i).copied().unwrap_or("<nothing>"), lb.get(i).copied().unwrap_or("<nothing>"));
        if x != y {
            return format!("  line {}:\n    cmd.exe: {:?}\n    cmd-rs : {:?}", i + 1, x, y);
        }
    }
    String::new()
}

#[test]
fn matches_cmd_exe() {
    let cases_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("cases");
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diff");
    let (sandbox, tmp): (PathBuf, PathBuf) = (work.join("sb"), work.join("tmp"));
    let ours = env!("CARGO_BIN_EXE_cmd-rs");
    let only = std::env::var("CASE").ok();
    let verbose = std::env::var("SHOW").is_ok();
    let mut names: Vec<String> = fs::read_dir(&cases_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".bat")).map(str::to_string))
        .filter(|n| only.as_deref().is_none_or(|o| o.split(',').any(|x| x == n)))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no cases found");
    let mut failed: Vec<String> = Vec::new();
    for name in &names {
        let script = fs::read_to_string(cases_dir.join(format!("{name}.bat"))).unwrap();
        let args = fs::read_to_string(cases_dir.join(format!("{name}.args"))).unwrap_or_default();
        let input = fs::read(cases_dir.join(format!("{name}.in"))).unwrap_or_default();
        let theirs = run("cmd.exe", &sandbox, &tmp, &script, args.trim(), &input);
        let mine = run(ours, &sandbox, &tmp, &script, args.trim(), &input);
        let mut report = String::new();
        if theirs.stdout != mine.stdout {
            report.push_str(&format!(" stdout differs\n{}\n", first_difference(&theirs.stdout, &mine.stdout)));
        }
        if theirs.stderr != mine.stderr {
            report.push_str(&format!(" stderr differs\n{}\n", first_difference(&theirs.stderr, &mine.stderr)));
        }
        if theirs.code != mine.code {
            report.push_str(&format!(" exit code: cmd.exe {} / cmd-rs {}\n", theirs.code, mine.code));
        }
        if report.is_empty() {
            println!("ok    {name}");
            continue;
        }
        println!("FAIL  {name}\n{report}");
        if verbose || only.is_some() {
            println!("---- cmd.exe stdout ----\n{}", visible(&theirs.stdout));
            println!("---- cmd-rs stdout ----\n{}", visible(&mine.stdout));
            println!("---- cmd.exe stderr ----\n{}", visible(&theirs.stderr));
            println!("---- cmd-rs stderr ----\n{}", visible(&mine.stderr));
        }
        failed.push(name.clone());
    }
    fresh(&sandbox);
    println!("\n{} of {} cases match cmd.exe", names.len() - failed.len(), names.len());
    assert!(failed.is_empty(), "cases that differ from cmd.exe: {failed:?}");
}
