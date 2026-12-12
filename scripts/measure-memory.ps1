param([string]$Executable)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
$previous = $env:RS
try {
    if ($Executable) { $env:RS = (Resolve-Path -LiteralPath $Executable).Path }
    python tests/bench/bench.py
    if ($LASTEXITCODE) { throw 'Benchmark failed.' }
} finally {
    $env:RS = $previous
    Pop-Location
}
