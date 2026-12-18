# Run in a fresh Windows Sandbox account with a local copy of Setup.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference='Stop'
$root="$env:LOCALAPPDATA\Programs\cmd-rs"
$desktop=Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'cmd-rs.lnk'
$menu=Join-Path ([Environment]::GetFolderPath('Programs')) 'cmd-rs'
$fragment="$env:LOCALAPPDATA\Microsoft\Windows Terminal\Fragments\PhoenixxLabs.cmd-rs\cmd-rs.json"
$key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.cmd-rs'
if($env:USERNAME -ne 'WDAGUtilityAccount' -or [Environment]::GetEnvironmentVariable('ComSpec','User')){
    throw 'Requires a disposable Windows Sandbox account.'
}
foreach($path in $root,$menu,$desktop,$fragment,$key,'HKCU:\Software\PhoenixxLabs\cmd-rs'){
    if(Test-Path -LiteralPath $path){throw 'Expected a clean account.'}
}
function Invoke-SetupCase([string]$Options,[int]$Expected=0){
    $p=Start-Process -FilePath $Setup -ArgumentList "--quiet $Options" -WindowStyle Hidden -PassThru
    if(!$p.WaitForExit(30000) -or $p.ExitCode -ne $Expected){throw "Unexpected result for $Options"}
}
function Assert-Setup([bool]$Ok,[string]$Label){
    if(!$Ok){throw $Label}
    "PASS $Label"
}
$custom=Join-Path $env:TEMP 'Custom shell.exe'
if(Test-Path $custom){throw 'Custom shell path in use.'}
Copy-Item "$env:SystemRoot\System32\cmd.exe" $custom
try {
    [Environment]::SetEnvironmentVariable('ComSpec',$custom,'User')
    "ComSpec before install = $([Environment]::GetEnvironmentVariable('ComSpec','User'))"
    Invoke-SetupCase ''
    Assert-Setup ((Test-Path "$menu\cmd-rs.lnk") -and (Test-Path "$menu\cmd-rs (CMD mode).lnk") -and !(Test-Path $desktop)) 'Default launchers'
    $shell="$root\cmd-rs.exe"
    $resume=(New-Object -ComObject WScript.Shell).CreateShortcut("$menu\Resume cmd-rs.lnk")
    Assert-Setup ($resume.TargetPath -eq $shell -and $resume.Arguments -eq '--restore') 'Resume shortcut'
    $hash=(Get-FileHash $shell).Hash
    $lock=[IO.File]::OpenRead($shell)
    try { Invoke-SetupCase '--uninstall' 1 } finally { $lock.Dispose() }
    Assert-Setup ((Test-Path "$menu\cmd-rs.lnk") -and (Test-Path $key) -and (Get-FileHash $shell).Hash -eq $hash) 'Busy shell is not removed'
    New-Item -ItemType Directory (Split-Path $fragment) -Force | Out-Null
    'unrelated' | Set-Content $fragment
    Invoke-SetupCase '--terminal --desktop' 1
    Assert-Setup ((Get-Content $fragment) -eq 'unrelated' -and !(Test-Path $desktop) -and (Get-FileHash $shell).Hash -eq $hash) 'Profile collision rolls back changes'
    Remove-Item -LiteralPath $fragment
    Invoke-SetupCase '--terminal --desktop'
    Assert-Setup ((Test-Path $desktop) -and (Get-Content $fragment -Raw | ConvertFrom-Json).profiles[0].name -eq 'cmd-rs') 'Profile and desktop shortcut'
    "ComSpec after install = $([Environment]::GetEnvironmentVariable('ComSpec','User'))"
    'keep'|Set-Content "$root\extra.txt"
    Invoke-SetupCase '--uninstall'
    "ComSpec after removal = $([Environment]::GetEnvironmentVariable('ComSpec','User'))"
    Assert-Setup ([Environment]::GetEnvironmentVariable('ComSpec','User') -eq $custom) 'Custom ComSpec preserved'
    foreach($path in $shell,$fragment,$key,$desktop,$menu){if(Test-Path $path){throw "Left behind $path"}}
    Assert-Setup ((Get-Content "$root\extra.txt") -eq 'keep') 'Removal preserves unrelated file'
    Remove-Item -LiteralPath "$root\extra.txt"
    [IO.Directory]::Delete($root)
} finally {
    [Environment]::SetEnvironmentVariable('ComSpec',$null,'User')
    Remove-Item -LiteralPath $custom
}
