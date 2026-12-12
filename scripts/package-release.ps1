param([Parameter(Mandatory)][ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+$')][string]$Tag)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $graph = cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE) { throw 'Unable to read the package version.' }
    $version = (($graph -join ' ') | ConvertFrom-Json).packages[0].version
    if ("v$version" -cne $Tag) { throw 'The release tag must match Cargo.toml.' }
    [xml]$manifest = Get-Content cmd-rs.manifest -Raw
    if ($manifest.assembly.assemblyIdentity.version -ne "$version.0") { throw 'Manifest version differs.' }
    & "$PSScriptRoot/update-notices.ps1" -Check
    $dist = Join-Path $PWD 'dist'
    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    $hashes = foreach ($name in 'x64','x86') {
        $cpu = if ($name -eq 'x64') { 'x86_64' } else { 'i686' }
        $expected = if ($name -eq 'x64') { 'x86_64' } else { 'x86' }
        $path = Join-Path $PWD "target/$cpu-pc-windows-msvc/release/cmd-rs.exe"
        $reported = & $path --cmd-rs-version
        if ($LASTEXITCODE -or $reported -cne "cmd-rs $version $expected") { throw "Unexpected $name build." }
        $bytes = [IO.File]::ReadAllBytes($path)
        foreach ($encoding in [Text.Encoding]::ASCII,[Text.Encoding]::Unicode) {
            $text = $encoding.GetString($bytes)
            foreach ($private in $env:USERPROFILE,$PWD.Path) {
                if ($private -and $text.IndexOf($private,[StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    throw "Local build path in $name executable. Use path remapping."
                }
            }
        }
        $asset = "cmd-rs-$name.exe"
        Copy-Item -LiteralPath $path -Destination "$dist/$asset" -Force
        $hash = (Get-FileHash "$dist/$asset" -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $asset"
    }
    & "$PSScriptRoot/build-setup.ps1" -Version $version
    $hashes += ("{0}  cmd-rs-setup.exe" -f (Get-FileHash "$dist/cmd-rs-setup.exe").Hash.ToLowerInvariant())
    $hashes | Set-Content "$dist/SHA256SUMS" -Encoding ascii
    $hashes
} finally { Pop-Location }
