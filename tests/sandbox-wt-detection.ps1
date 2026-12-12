# Run with local copies of both executables in a clean Windows Sandbox.
param([Parameter(Mandatory)][string]$Setup,[Parameter(Mandatory)][string]$Wt)
$ErrorActionPreference='Stop'
$state='HKCU:\Software\PhoenixxLabs\cmd-rs'
$key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.wt-rs'
$standard="$env:LOCALAPPDATA\Programs\wt-rs"
if($env:USERNAME -ne 'WDAGUtilityAccount' -or (Test-Path $state) -or (Test-Path $key) -or (Test-Path $standard)){
    throw 'Expected a fresh Windows Sandbox account.'
}
$installer=[Reflection.Assembly]::LoadFile((Resolve-Path $Setup).Path).GetType('Install')
function Assert-Detection([string]$Expected,[string]$Label){
    $actual=$installer.GetMethod('FindWt').Invoke($null,@())
    if($actual -ne $Expected){throw "$Label returned $actual"}
    "PASS $Label"
}
$fixture=Join-Path $env:TEMP ([Guid]::NewGuid().ToString('N'))
$prior=$env:Path
try {
    foreach($dir in 'WindowsApps','portable copy','registered'){
        New-Item -ItemType Directory "$fixture\$dir" -Force|Out-Null
        Copy-Item -LiteralPath $Wt -Destination "$fixture\$dir\wt.exe"
    }
    $env:Path="$fixture\WindowsApps;$fixture\portable copy;$prior"
    Assert-Detection '' 'Ignore PATH aliases'
    New-Item -Path $state -Force|Out-Null
    Set-ItemProperty $state WtPath "$fixture\WindowsApps\wt.exe"
    Assert-Detection '' 'Reject stored WindowsApps alias'
    New-Item -ItemType Directory $standard -Force|Out-Null
    Copy-Item -LiteralPath $Wt -Destination "$standard\wt.exe"
    Assert-Detection "$standard\wt.exe" 'Default location'
    New-Item -Path $key -Force|Out-Null
    Set-ItemProperty $key InstallLocation "$fixture\registered"
    Assert-Detection "$fixture\registered\wt.exe" 'Registered location'
    Set-ItemProperty $state WtPath "$fixture\portable copy\wt.exe"
    Assert-Detection "$fixture\portable copy\wt.exe" 'Remember portable selection'
    Remove-Item -LiteralPath "$fixture\portable copy\wt.exe"
    Assert-Detection "$fixture\registered\wt.exe" 'Recover from moved portable copy'
    Remove-Item -LiteralPath "$fixture\registered\wt.exe"
    Assert-Detection "$standard\wt.exe" 'Ignore stale registration'
} finally {
    $env:Path=$prior
    Remove-Item -LiteralPath $key,$state -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath "$standard\wt.exe" -ErrorAction SilentlyContinue
    if(Test-Path $standard){[IO.Directory]::Delete($standard)}
    foreach($dir in 'WindowsApps','portable copy','registered'){
        Remove-Item -LiteralPath "$fixture\$dir\wt.exe" -ErrorAction SilentlyContinue
        if(Test-Path "$fixture\$dir"){[IO.Directory]::Delete("$fixture\$dir")}
    }
    if(Test-Path $fixture){[IO.Directory]::Delete($fixture)}
}
