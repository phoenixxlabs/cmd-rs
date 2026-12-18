# Embedded in cmd-rs. No command-line text is interpolated into this script.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$repo = 'phoenixxlabs/cmd-rs'
$cdn = 'https://cdn.phoenixxlabs.com/cmd-rs'
$source = 'GitHub'
$lock = $null
$stage = $null
$file = $null
$restore = $null
$failed = $false

function Read-Release {
    if ($gh) {
        try {
            $data = & $gh api --hostname github.com "repos/$repo/releases/latest" 2>$null
            if ($LASTEXITCODE -eq 0) {
                $result = $data -join [Environment]::NewLine | ConvertFrom-Json
                $script:source = 'GitHub CLI'
                return $result
            }
        } catch {}
    }
    try {
        return Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -TimeoutSec 15
    } catch {
        try {
            $script:source = 'PhoenixxLabs CDN'
            return Invoke-RestMethod "$cdn/latest.json" -TimeoutSec 15 -MaximumRedirection 0
        } catch {
            throw 'No accessible release on GitHub or the PhoenixxLabs CDN. Private releases require GitHub CLI sign-in.'
        }
    }
}

# Use .NET directly. Get-FileHash is missing when another PowerShell's modules come first.
function Get-Digest($path) {
    $hasher = New-Object Security.Cryptography.SHA256CryptoServiceProvider
    $stream = [IO.File]::OpenRead($path)
    try { return [BitConverter]::ToString($hasher.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $hasher.Dispose() }
}

# Windows removes the empty lock file when its owner exits, even if it is killed.
# Only a power cut leaves one behind, and then nobody holds it open.
function Open-Lock($path) {
    $info = New-Object IO.FileInfo $path
    if ([IO.Directory]::Exists($path) -or
        ($info.Exists -and ($info.Length -or ($info.Attributes -band [IO.FileAttributes]::ReparsePoint)))) {
        throw "Move $path away before updating. It was not made by cmd-rs."
    }
    try {
        return [IO.FileStream]::new($path, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::Write,
            [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
    } catch [IO.IOException] {
        throw "Another update of this executable is running. ($($_.Exception.InnerException.Message))"
    }
}

function Test-Image($path, $expected) {
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $path
    $start.Arguments = '--cmd-rs-version'
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $proc = [Diagnostics.Process]::Start($start)
    try {
        if (!$proc.WaitForExit(10000)) {
            $proc.Kill()
            throw 'Version probe timed out.'
        }
        if ($proc.ExitCode -ne 0 -or $proc.StandardOutput.ReadToEnd().Trim() -cne $expected) {
            throw 'Unexpected executable version or architecture.'
        }
    } finally { $proc.Dispose() }
}

try {
    $exe = $env:CMDRS_UPDATE_PATH
    if ($exe.StartsWith('\\?\')) { $exe = $exe.Substring(4) }
    $exe = [IO.Path]::GetFullPath($exe)
    $parent = [IO.Path]::GetDirectoryName($exe)
    $cpu = $env:CMDRS_UPDATE_ARCH
    $arch = switch ($cpu) { 'x86_64' {'x64'} 'x86' {'x86'} default {throw 'Unsupported architecture.'} }
    $name = "cmd-rs-$arch.exe"
    if ($exe -notmatch '^[a-z]:\\' -or [IO.Path]::GetFileName($exe) -notin 'cmd-rs.exe','cmd.exe',$name -or
        $exe.StartsWith($env:SystemRoot.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Update a private cmd-rs.exe or cmd.exe outside the Windows directory.'
    }
    if ($parent -like '*\cmd-rs\sessions\*') {
        throw 'Run --self-update on the original executable, then open a new session.'
    }
    $current = [version]$env:CMDRS_UPDATE_VERSION
    $gh = $null
    foreach ($dir in @($env:ProgramW6432, $env:ProgramFiles)) {
        if ($dir -and [IO.File]::Exists("$dir\GitHub CLI\gh.exe")) {
            $gh = "$dir\GitHub CLI\gh.exe"
            break
        }
    }
    $env:GH_PROMPT_DISABLED = '1'
    $env:GH_NO_UPDATE_NOTIFIER = '1'
    $release = Read-Release
    $tag = [string]$release.tag_name
    if ($release.draft -or $release.prerelease -or $tag -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+$') {
        throw 'Expected a stable vMAJOR.MINOR.PATCH release.'
    }
    $next = [version]$tag.Substring(1)
    if ($next -le $current) {
        "cmd-rs $current ($arch) is up to date. Source: $source."
        return
    }
    $assets = @($release.assets | Where-Object { $_.name -ceq $name })
    if ($assets.Count -ne 1 -or $assets[0].digest -notmatch '^sha256:[a-f0-9]{64}$' -or
        $assets[0].size -lt 1 -or $assets[0].size -gt 67108864) {
        throw 'Missing or invalid release asset or SHA-256 digest.'
    }
    "cmd-rs $current -> $next ($arch) via $source"
    if ($env:CMDRS_UPDATE_CHECK -eq '1') { return }
    if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected) {
        'No interactive console. Run update self at a prompt to install.'
        return
    }
    [Console]::Write("Install cmd-rs $next now? [y/N] ")
    $answer = [Console]::ReadLine()
    if (!$answer -or $answer.Trim() -notin 'y','yes') {
        'Update declined. No changes made.'
        return
    }

    # Keep the directory, staging file and backup on one volume.
    $lock = Open-Lock "$exe.update-lock"
    Test-Image $exe "cmd-rs $current $cpu"
    $stage = [IO.Path]::Combine($parent, '.cmd-rs-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($stage)
    $file = [IO.Path]::Combine($stage, $name)
    # Use only fixed origins. A fallback must still match the displayed
    # release's size and digest, even if the other service has moved on.
    try {
        if ($source -eq 'GitHub CLI') {
            & $gh release download $tag --repo "github.com/$repo" --pattern $name --dir $stage
            if ($LASTEXITCODE) { throw 'Release download failed.' }
        } elseif ($source -eq 'PhoenixxLabs CDN') {
            Invoke-WebRequest "$cdn/$next/$name" -UseBasicParsing -OutFile $file -TimeoutSec 120 -MaximumRedirection 0
        } else {
            Invoke-WebRequest "https://github.com/$repo/releases/download/$tag/$name" -UseBasicParsing -OutFile $file -TimeoutSec 120
        }
    } catch {
        if ($source -eq 'PhoenixxLabs CDN') { throw 'CDN download failed. Retry later.' }
        if ([IO.File]::Exists($file)) { [IO.File]::Delete($file) }
        Invoke-WebRequest "$cdn/$next/$name" -UseBasicParsing -OutFile $file -TimeoutSec 120 -MaximumRedirection 0
    }
    if ((New-Object IO.FileInfo $file).Length -ne $assets[0].size -or
        (Get-Digest $file) -ne $assets[0].digest.Substring(7)) {
        throw 'Release integrity check failed.'
    }
    Test-Image $file "cmd-rs $next $cpu"
    $backup = "$exe.previous-$current"
    if ([IO.File]::Exists($backup)) {
        if ((Get-Digest $backup) -ne (Get-Digest $exe)) {
            throw "A different prior backup exists. Move $backup to a safe location before updating."
        }
        $backup += '-' + [guid]::NewGuid().ToString('N')
    }
    # The original image stays locked by open shells. Reserve an unlocked
    # rollback copy before publishing, while failure can still leave it intact.
    $restore = [IO.Path]::Combine($stage, 'rollback.exe')
    [IO.File]::Copy($exe, $restore)
    if ((Get-Digest $restore) -ne (Get-Digest $exe)) {
        throw 'Unable to verify rollback copy.'
    }
    try {
        [IO.File]::Replace($file, $exe, $backup)
        Test-Image $exe "cmd-rs $next $cpu"
    } catch {
        if ([IO.File]::Exists($backup)) {
            try {
                if ([IO.File]::Exists($exe)) { [IO.File]::Replace($restore, $exe, $file) }
                else { [IO.File]::Move($restore, $exe) }
            } catch {
                throw "Automatic recovery failed. Restore the saved executable from $backup"
            }
            throw "Update failed. Restored cmd-rs $current. Backup: $backup"
        }
        throw
    }
    # Windows Settings shows the version Setup wrote. Keep it true for that copy only.
    try {
        $entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.cmd-rs'
        if ("$((Get-ItemProperty -LiteralPath $entry).InstallLocation)\cmd-rs.exe" -eq $exe) {
            Set-ItemProperty -LiteralPath $entry -Name DisplayVersion -Value "$next"
        }
    } catch {}
    "Installed cmd-rs $next. Open a new shell to use it. This session stays open."
    "Backup: $backup"
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    $failed = $true
} finally {
    if ($restore -and [IO.File]::Exists($restore)) { [IO.File]::Delete($restore) }
    if ($file -and [IO.File]::Exists($file)) { [IO.File]::Delete($file) }
    if ($stage -and [IO.Directory]::Exists($stage)) { [IO.Directory]::Delete($stage) }
    if ($lock) { $lock.Dispose() }
}
if ($failed) { exit 1 }
