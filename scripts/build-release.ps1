$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
$old = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        '-C', 'target-feature=+crt-static',
        "--remap-path-prefix=$env:USERPROFILE=/build",
        "--remap-path-prefix=$PWD=/cmd-rs"
    ) -join [char]31
    foreach ($arch in 'x86_64','i686') {
        cargo build --locked --release --target "$arch-pc-windows-msvc"
        if ($LASTEXITCODE) { throw "Build failed for $arch." }
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $old
    Pop-Location
}
