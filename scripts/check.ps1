<#
Runs the checks of CI, here as there: the workflow calls this script and nothing else.

    .\scripts\check.ps1                     everything, about 25 minutes
    .\scripts\check.ps1 code                formatting, Clippy, Rust tests and notices
    .\scripts\check.ps1 build scans         package both builds in dist, then test the scanners
    .\scripts\check.ps1 commands -List      show the steps without running them

A failing step does not stop the ones after it, so that one run shows all there is to fix.
#>
param(
    [Parameter(Position = 0, ValueFromRemainingArguments)]
    [ValidateSet('code', 'build', 'scans', 'commands', 'updates', 'cases', 'unix', 'dress')]
    [string[]]$Group = @('code', 'build', 'scans', 'commands', 'updates', 'cases', 'unix', 'dress'),
    [switch]$List
)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

# The same surroundings everywhere. Programs on PATH go before our own commands, so Git's df or ls would be tested
# instead of ours, and the names are in the prompt: long ones here find the lines that wrap.
$python = (Get-Command python.exe -CommandType Application | Select-Object -First 1).Source
$cargo = Split-Path (Get-Command cargo.exe -CommandType Application | Select-Object -First 1).Source
$windows = $env:SystemRoot
$env:PATH = "$windows\System32;$windows;$windows\System32\WindowsPowerShell\v1.0;$(Split-Path $python);$cargo"
# (GitHub gives TEMP in the short form, C:\Users\RUNNER~1)
$env:TEMP = $env:TMP = & $python -c 'import os, tempfile; print(os.path.realpath(tempfile.gettempdir()))'
$env:USERNAME = 'a-long-user-name'
$env:COMPUTERNAME = 'A-LONG-MACHINE'
$env:PYTHONIOENCODING = 'utf-8'
$env:PYTHONDONTWRITEBYTECODE = '1'
Get-ChildItem Env: | Where-Object {
    $_.Name -match '^(CMDRS_|EMBER|DESKTOP_RS|WT_|LC_)' -or
    $_.Name -in 'NO_COLOR', 'LANG', 'HOME', 'TERM', 'PS1', 'PROMPT', 'XMAS', 'LESS', 'LS_COLORS', 'COPYCMD', 'DIRCMD',
        'NoDefaultCurrentDirectoryInExePath', 'CARGO_TARGET_DIR', 'RS', 'GNU'
} | ForEach-Object { Remove-Item "Env:$($_.Name)" }

$x64 = Join-Path $PWD 'dist\cmd-rs-x64.exe'
$x86 = Join-Path $PWD 'dist\cmd-rs-x86.exe'
$named = Join-Path $PWD 'target\named\cmd-rs.exe'
$updates = Join-Path $PWD "target\updates-$PID"
$cmd = "$windows\System32\cmd.exe"

function Build-Package {
    ./scripts/build-release.ps1
    # A release must carry the version of its tag.
    $version = (cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json).packages[0].version
    $tag = if ($env:GITHUB_REF_TYPE -eq 'tag') { $env:GITHUB_REF_NAME } else { "v$version" }
    ./scripts/package-release.ps1 -Tag $tag
}
function Invoke-Console($suite) {
    # some cases look for the name it is installed under
    New-Item -ItemType Directory -Force (Split-Path $named) | Out-Null
    Copy-Item $x64 $named -Force
    $env:RS = $named
    & $python -B tests/console/runner.py "tests/console/$suite.py"
}

$steps = [ordered]@{
    code     = @(
        { cargo fmt --check }
        { cargo clippy --locked --release --all-targets -- -D warnings }
        { cargo test --locked --release --no-fail-fast }
        { ./scripts/update-notices.ps1 -Check }
    )
    build    = @({ Build-Package })
    scans    = foreach ($exe in $x64, $x86) {
        { & $python -B tests/largest.py $exe }.GetNewClosure()
        { & $python -B tests/scanner.py $exe }.GetNewClosure()
        { & $python -B tests/largest_watch.py $exe }.GetNewClosure()
        { & $python -B tests/largest_reuse.py $exe --stress }.GetNewClosure()
        { & $python -B tests/console/largest_layout.py $exe }.GetNewClosure()
        { & $python -B tests/console/output.py $exe }.GetNewClosure()
        { & $python -B tests/console/recovery.py $exe }.GetNewClosure()
    }
    commands = @(
        { & $python -B tests/compat_survey.py --exe $x64 }
        { & $python -B tests/compat_files.py --exe $x64 }
        { & $python -B tests/compat_legacy.py --exe $x64 }
        { $env:RS = $x64; & $python -B tests/unix/gnu.py }
        { & $python -B tests/unix/safety.py $x64 }
        { $env:RS = $x64; & $python -B tests/unix/text_tools.py }
    )
    updates  = @(
        { & $python -B tests/update_fixture.py $x64 $x86 $updates }
        { & $python -B tests/self_update.py $updates }
        { & $python -B tests/update_cdn.py $updates }
        { & $python -B tests/installer_private.py $x64 $x86 }
        { & $python -B tests/installer_rollback.py install.cmd $x64 $cmd $x64 }
        { & $python -B tests/installer_running.py install.cmd $x86 $x64 $cmd $x64 }
    )
    cases    = @({ Invoke-Console cases })
    unix     = @({ Invoke-Console unix })
    dress    = @({ Invoke-Console dress })
}

$failed = @()
$ran = 0
foreach ($name in $Group) {
    foreach ($step in $steps[$name]) {
        $text = "$name`: $(("$step" -split "`n" | ForEach-Object Trim) -join ' ')"
        if ($List) { $text; continue }
        if ($env:GITHUB_ACTIONS) { "::group::$text" } else { "`n=== $text" }
        $ran++
        $global:LASTEXITCODE = 0
        $problem = $null
        # (a program may write to its error output and still succeed: what counts is its exit code)
        $ErrorActionPreference = 'Continue'
        try { & $step } catch { $problem = "$_" }
        $ErrorActionPreference = 'Stop'
        if ($env:GITHUB_ACTIONS) { '::endgroup::' }
        if (-not $problem -and $LASTEXITCODE) { $problem = "exit code $LASTEXITCODE" }
        if ($problem) {
            $failed += "$text ($problem)"
            if ($env:GITHUB_ACTIONS) { "::error::$text ($problem)" } else { "FAILED: $problem" }
        }
    }
}
if ($List) { exit 0 }
"`n$($ran - $failed.Count) of $ran steps passed"
$failed | ForEach-Object { "  FAILED  $_" }
exit [int]($failed.Count -gt 0)
