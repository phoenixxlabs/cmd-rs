param([switch]$Check)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $graph = cargo metadata --locked --offline --format-version 1
    if ($LASTEXITCODE) { throw 'Unable to read the locked dependency graph.' }
    $packages = @((($graph -join ' ') | ConvertFrom-Json).packages)
    if ($packages.Count -ne 1 -or $packages[0].name -ne 'cmd-rs') {
        throw 'Review the new dependencies and add their notices before packaging.'
    }
    $path = Join-Path $PWD 'docs/dependency-notices.txt'
    $expected = "cmd-rs has no third-party Cargo package dependencies." + [char]10
    if ($Check) {
        if ([IO.File]::ReadAllText($path).Replace([string][char]13,'') -cne $expected) {
            throw 'Dependency notice differs from the locked graph.'
        }
    } else {
        [IO.File]::WriteAllText($path, $expected, [Text.UTF8Encoding]::new($false))
    }
    'Checked Cargo package notices.'
} finally { Pop-Location }
