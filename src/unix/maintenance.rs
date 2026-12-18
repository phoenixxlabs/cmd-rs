//! Read-only Windows checks and explicit cmd-rs updates.
use super::{fail, interrupted, io, nap, split, Shell};
use crate::win::{get_env, reg_string, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const WINDOWS: &str = r#"
$session = New-Object -ComObject Microsoft.Update.Session
$searcher = $session.CreateUpdateSearcher()
$searcher.Online = $true
$result = $searcher.Search('IsInstalled=0 and IsHidden=0')
if ($result.ResultCode -notin 2,3) { throw "Search failed (result $($result.ResultCode))" }
"Visible updates offered by this device's Windows Update service: $($result.Updates.Count)"
foreach ($u in $result.Updates) {
    $kind = if ($u.Type -eq 2) { 'Driver' } else { 'Software' }
    "  [$kind] $($u.Title)"
}
if ($result.ResultCode -eq 3) { throw 'Windows returned only partial results.' }
"#;
const RESTART: &str = r#"
$pending = (New-Object -ComObject Microsoft.Update.SystemInfo).RebootRequired
if ($pending) { 'Windows Update requires a restart.' } else { 'Windows Update reports no required restart.' }
"#;
const SYSTEM: &str = r#"
$os = Get-CimInstance Win32_OperatingSystem
"$($os.Caption)  $($os.Version)  $($os.OSArchitecture)"
"CPU       " + ((Get-CimInstance Win32_Processor).Name -join ', ')
"Graphics  " + ((Get-CimInstance Win32_VideoController).Name -join ', ')
'Memory    {0:N1} GiB free of {1:N1} GiB' -f ($os.FreePhysicalMemory/1MB), ($os.TotalVisibleMemorySize/1MB)
$d = [IO.DriveInfo]::new($os.SystemDrive)
'Disk {0}  {1:N1} GiB free of {2:N1} GiB' -f $os.SystemDrive, ($d.AvailableFreeSpace/1GB), ($d.TotalSize/1GB)
"Last boot $($os.LastBootUpTime)"
"#;
const BATTERY: &str = r#"
Add-Type -AssemblyName System.Windows.Forms
$p = [System.Windows.Forms.SystemInformation]::PowerStatus
"AC power: $($p.PowerLineStatus)"
if ($p.BatteryChargeStatus -eq 'NoSystemBattery') { 'No system battery detected.' }
elseif ($p.BatteryChargeStatus -eq 'Unknown' -or $p.BatteryLifePercent -gt 1) { 'Battery charge unavailable.' }
else { 'Battery: {0:P0} ({1})' -f $p.BatteryLifePercent, $p.BatteryChargeStatus }
"#;

// Capture UTF-8 so the usual shell output and /U redirection rules still apply.
// Drain both streams while waiting. A full WinGet listing can exceed a pipe buffer.
fn drain(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<std::io::Result<String>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    })
}

fn check(mut command: Command, seconds: u64) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start {:?}: {e}", command.get_program()))?;
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < Duration::from_secs(seconds) && nap(100) => continue,
            other => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match other {
                    Err(e) => e.to_string(),
                    _ if interrupted() => "Cancelled.".into(),
                    _ => format!("Timed out after {seconds}s. Try this check separately."),
                });
            }
        }
    };
    let mut printed = false;
    for (stream, error) in [(stdout, false), (stderr, true)] {
        let text = stream.join().map_err(|_| "Output reader stopped")?.map_err(|e| e.to_string())?;
        for line in text.lines() {
            let line = line.rsplit('\r').next().unwrap_or("").trim_end();
            if matches!(line.trim(), "" | "-" | "\\" | "|" | "/") {
                continue;
            }
            if error {
                io::errln(line)
            } else {
                printed = true;
                io::outln(line)
            }
        }
    }
    if !status.success() {
        return Err(format!("Provider exited with 0x{:08X}.", status.code().unwrap_or(-1) as u32));
    }
    if !printed {
        return Err("Provider returned no report.".into());
    }
    Ok(())
}

/// Windows PowerShell with the modules it was shipped with. Started from PowerShell 7
/// it would inherit a module path that puts version 7's copies first, and lose
/// commands such as Get-FileHash. The other variables choose what it loads too.
fn windows_powershell() -> Result<Command, String> {
    let root = get_env("SystemRoot").ok_or("Missing SystemRoot")?;
    let home = Path::new(&root).join(r"System32\WindowsPowerShell\v1.0");
    let mut cmd = Command::new(home.join("powershell.exe"));
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]).env("PSModulePath", home.join("Modules"));
    for name in ["PSModuleAnalysisCachePath", "PSExecutionPolicyPreference", "COMPLUS_Version", "COR_ENABLE_PROFILING"] {
        cmd.env_remove(name);
    }
    Ok(cmd)
}

fn powershell(script: &str, timeout: u64) -> Result<(), String> {
    let mut cmd = windows_powershell()?;
    cmd.arg(format!("$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); try {{\n{script}\n}} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}"));
    check(cmd, timeout)
}

fn winget(source: &str) -> Result<(), String> {
    let local = get_env("LOCALAPPDATA").ok_or("Missing LOCALAPPDATA")?;
    let mut cmd = Command::new(Path::new(&local).join(r"Microsoft\WindowsApps\winget.exe"));
    cmd.args(["list", "--upgrade-available", "--include-pinned", "--source", source, "--disable-interactivity"]);
    check(cmd, 90).map_err(|e| format!("{e} Check App Installer and the {source} source in WinGet."))
}

// Read only simple quoted pairs from Steam's local KeyValues files.
fn pair(line: &str) -> Option<(&str, &str)> {
    let s = line.trim().strip_prefix('"')?;
    let (key, tail) = s.split_once('"')?;
    Some((key, tail.trim().strip_prefix('"')?.strip_suffix('"')?))
}
fn libraries(root: &Path, text: &str) -> Vec<PathBuf> {
    let normalize = |p: &Path| PathBuf::from(p.to_string_lossy().replace('/', r"\")).join("steamapps");
    let mut paths = vec![normalize(root)];
    for (key, value) in text.lines().filter_map(pair) {
        if key != "path" && key.parse::<u32>().is_err() {
            continue;
        }
        let path = PathBuf::from(value.replace(r"\\", r"\"));
        if !path.is_absolute() {
            continue;
        }
        let dir = normalize(&path);
        if !paths.iter().any(|p| p.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy())) {
            paths.push(dir);
        }
    }
    paths
}
fn steam_state(text: &str) -> Option<(&str, bool)> {
    let field = |key: &str| text.lines().filter_map(pair).find(|(k, _)| *k == key).map(|(_, v)| v);
    let flags = field("StateFlags")?.parse::<u32>().ok()?;
    Some((field("name")?, flags & 2 != 0))
}

fn games() -> Result<(), String> {
    io::outln("Steam uses local update flags only. Refresh Downloads in Steam for live status.");
    io::outln("Manual checks: Xbox / Microsoft Store Library, Epic, EA, GOG, Ubisoft, Battle.net and other launchers.");
    let Some(root) = reg_string(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")
        .or_else(|| reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"))
    else {
        io::outln("No local Steam installation detected. No game versions verified.");
        return Ok(());
    };
    let root = PathBuf::from(root);
    let mut missed = 0;
    let index = std::fs::read_to_string(root.join(r"steamapps\libraryfolders.vdf")).unwrap_or_else(|e| {
        io::errln(&format!("Steam library index unavailable: {e}"));
        missed += 1;
        String::new()
    });
    let dirs = libraries(&root, &index);
    let (mut scanned, mut flagged) = (0, 0);
    for dir in &dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                io::errln(&format!("{}: {e}", dir.display()));
                missed += 1;
                continue;
            }
        };
        for entry in entries {
            if interrupted() {
                return Err("Cancelled.".into());
            }
            let Ok(entry) = entry else {
                missed += 1;
                continue;
            };
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if let Some((game, pending)) = steam_state(&text) {
                scanned += 1;
                if pending {
                    flagged += 1;
                    io::outln(&format!("  Update required: {game}"));
                }
            } else {
                missed += 1;
                io::errln(&format!("Could not read {}", path.display()));
            }
        }
    }
    io::outln(&format!("Steam: {flagged} flagged for update in {scanned} readable manifests ({} libraries listed).", dirs.len()));
    if missed > 0 {
        Err(format!("{missed} unreadable Steam entries or libraries."))
    } else {
        Ok(())
    }
}

const SOURCES: [(&str, &str); 4] = [
    ("apps", "Applications | WinGet community catalog"),
    ("store", "Microsoft Store | WinGet matches only, check Store Library for other packages"),
    ("games", "Games | local Steam libraries"),
    ("windows", "Windows Update | visible software and drivers, allow up to two minutes"),
];

fn selection(tail: &str) -> Option<String> {
    let args = split(tail);
    let name = match args.as_slice() {
        [] => "all".to_string(),
        [a] => a.text.to_ascii_lowercase(),
        _ => return None,
    };
    (name == "all" || SOURCES.iter().any(|(s, _)| *s == name)).then_some(name)
}

pub(crate) fn update_self(check_only: bool) -> i32 {
    let result = (|| -> Result<(), String> {
        let exe = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| e.to_string())?;
        let root = get_env("SystemRoot").ok_or("Missing SystemRoot")?;
        let mut ps = windows_powershell()?;
        ps.current_dir(&root)
            .env("CMDRS_UPDATE_PATH", exe)
            .env("CMDRS_UPDATE_VERSION", crate::VERSION)
            .env("CMDRS_UPDATE_ARCH", std::env::consts::ARCH)
            .env("CMDRS_UPDATE_CHECK", if check_only { "1" } else { "0" })
            .arg(include_str!("update.ps1"));
        // The updater needs live console input and output for confirmation.
        // Keep the bounded, redirected provider checks separate.
        let status = ps.status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Update did not complete.".into());
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => fail("update self", &e),
    }
}

pub fn run(_: &mut Shell, cmd: &str, tail: &str) -> i32 {
    if cmd != "update" {
        if !tail.trim().is_empty() {
            io::errln(&format!("Usage: {cmd}"));
            return 2;
        }
        let script = match cmd {
            "sysinfo" => SYSTEM,
            "battery" => BATTERY,
            "restartneeded" => RESTART,
            _ => return 2,
        };
        return match powershell(script, 20) {
            Ok(()) => 0,
            Err(e) => fail(cmd, &e),
        };
    }
    let args = split(tail);
    if args.first().is_some_and(|a| a.text.eq_ignore_ascii_case("self")) {
        match args.as_slice() {
            [_] => return update_self(false),
            [_, flag] if flag.text.eq_ignore_ascii_case("--check") => return update_self(true),
            _ => {}
        }
    }
    let Some(wanted) = selection(tail) else {
        io::errln("Usage: update [all|windows|apps|store|games] | update self [--check]");
        return 2;
    };
    io::outln("Checking only. Nothing will be installed. Unlisted software may need its own updater.");
    let mut failed = Vec::new();
    for (source, title) in SOURCES {
        if wanted != "all" && wanted != source {
            continue;
        }
        if interrupted() {
            return 130;
        }
        let p = crate::terminal::Palette::new(crate::dress::colour());
        io::outln(&format!("\r\n{}[{title}]{}", p.accent, p.off));
        let result = match source {
            "apps" => winget("winget"),
            "store" => winget("msstore"),
            "windows" => powershell(&format!("{WINDOWS}\n{RESTART}"), 120),
            "games" => games(),
            _ => unreachable!(),
        };
        if let Err(e) = result {
            crate::terminal::diagnostic(&format!("update {source}"), &e.to_string());
            failed.push(source);
        }
        if interrupted() {
            return 130;
        }
    }
    if failed.is_empty() {
        io::outln("\r\nChecks finished. Results cover only the sources shown.");
        0
    } else {
        fail(cmd, &format!("Incomplete checks: {}", failed.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_check_targets() {
        assert_eq!(selection("").as_deref(), Some("all"));
        assert_eq!(selection(" WINDOWS").as_deref(), Some("windows"));
        for bad in ["--install", "apps --all", "games windows", "unknown", "-y", "\"\""] {
            assert!(selection(bad).is_none());
        }
    }
    #[test]
    fn deduplicates_steam_libraries() {
        let paths = libraries(
            Path::new(r"C:/Steam"),
            r#"
        "path" "c:\\steam"
        "path" "A:\\My Games"
        "path" "relative"
        "1" "42"
        "#,
        );
        assert_eq!(paths, vec![PathBuf::from(r"C:\Steam\steamapps"), PathBuf::from(r"A:\My Games\steamapps")]);
    }
    #[test]
    fn steam_flag_not_download_size() {
        let manifest = "\"name\" \"Test Game\"\n\"StateFlags\" \"4\"\n\"BytesToDownload\" \"100\"";
        assert_eq!(steam_state(manifest), Some(("Test Game", false)));
        assert_eq!(steam_state(&manifest.replace("\"4\"", "\"6\"")), Some(("Test Game", true)));
        assert_eq!(steam_state("\"name\" \"missing\""), None);
    }
}
