param([Parameter(Mandatory)][string]$Version)
$ErrorActionPreference='Stop'
Push-Location $PSScriptRoot
try {
    $nsis = $env:MAKENSIS
    if (!$nsis) { $nsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
    if (!(Test-Path -LiteralPath $nsis)) { throw 'Install NSIS 3 or set MAKENSIS to the compiler path.' }
    $compiler = "$env:SystemRoot\Microsoft.NET\Framework\v4.0.30319\csc.exe"
    $source = (Get-Content Setup.cs -Raw -Encoding UTF8).Replace('APP_VERSION',$Version)
    $source | Set-Content ..\target\Setup.cs -Encoding UTF8
    & $nsis /V2 "/DVERSION=$Version" setup.nsi
    if ($LASTEXITCODE) { throw 'NSIS packaging failed.' }
    & $compiler /nologo /target:winexe /platform:anycpu /optimize+ /out:..\dist\cmd-rs-setup.exe /win32manifest:setup.manifest /win32icon:..\docs\images\phoenixxlabs.ico /resource:..\dist\cmd-rs-engine.exe,engine /resource:..\docs\images\phoenixxlabs.png,logo /resource:..\LICENSE,licence ..\target\Setup.cs
    if ($LASTEXITCODE) { throw 'Setup compilation failed.' }
} finally {
    Remove-Item -LiteralPath ..\dist\cmd-rs-engine.exe -ErrorAction SilentlyContinue
    Pop-Location
}
