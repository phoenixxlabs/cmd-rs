# Exercise offline per-user and machine installers on a disposable desktop.
$ErrorActionPreference='Stop'
if (!(Test-Path 'C:\Input\tag.txt') -or !(Test-Path 'C:\Proof Lab\Packages & Tools') -or
    $env:USERNAME -ne 'WDAGUtilityAccount' -or
    [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces().Where({$_.NetworkInterfaceType -ne 'Loopback'}).Count) {
    throw 'Requires signed-in offline Sandbox'
}
whoami.exe
$root=Join-Path $env:TEMP 'Install & Verify'
New-Item -ItemType Directory -Force $root|Out-Null
Set-Location -LiteralPath $root
@'
@echo off
start "" /wait /b "%~1" /S
exit /b %errorlevel%
'@ | Set-Content -Encoding ascii .\setup-test.cmd
function Get-ProductRecord($pattern){
 Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |Where-Object {$_.DisplayName -match $pattern}|Select-Object -First 1
}
function Invoke-Trial($file,$dir){
 $start=New-Object Diagnostics.ProcessStartInfo
 $start.FileName="C:\Windows\$dir\cmd.exe"
 $start.WorkingDirectory=$root
 $start.UseShellExecute=$false
 $start.CreateNoWindow=$true
 $start.Arguments='/d /c call setup-test.cmd "'+$file+'"'
 $proc=[Diagnostics.Process]::Start($start)
 if(!$proc.WaitForExit(120000)){throw "Timeout $file"}
 $proc.ExitCode
}
foreach($product in 'ArtCraft','T3 Code','Cascadeur'){
 $pattern=@{'ArtCraft'='^ArtCraft(?!.*launcher)';'T3 Code'='^T3[ -]Code';'Cascadeur'='Cascadeur'}[$product]
 $setup=@{'ArtCraft'='ArtCraft_0.41.0_x64-setup.exe';'T3 Code'='T3-Code-0.1.11-x64.exe';'Cascadeur'='Cascadeur_2026.2.3.exe'}[$product]
 $dir=if($product -eq 'T3 Code'){'SysWOW64'}else{'System32'}
 if(Get-ProductRecord $pattern){throw "Pre-existing $product"}
 "Starting $product $dir"
 $result=Invoke-Trial "C:\Proof Lab\Packages & Tools\$setup" $dir
 $record=Get-ProductRecord $pattern
 "$product install exit=$result registered=$([bool]$record)"
 if(!$record){continue}
 $record|Format-List DisplayName,DisplayVersion,InstallLocation,UninstallString,DisplayIcon
 $exe=[regex]::Match($record.UninstallString,'(?i)^"?([A-Z]:\\.+?\.exe)"?').Groups[1].Value
 if(!$exe -or !(Test-Path -LiteralPath $exe)){continue}
 $folder=Split-Path -LiteralPath $exe
 $apps=@(Get-ChildItem -LiteralPath $folder -File -Filter *.exe|Where-Object {$_.FullName -ne $exe})
 $apps|Select-Object -First 5 Name,Length|Format-Table
 "$product executableCount=$($apps.Count)"
 $remove=Invoke-Trial $exe $dir
 for($i=0;$i -lt 40;$i++){
  $reg=[bool](Get-ProductRecord $pattern)
  $remaining=@($apps|Where-Object {Test-Path -LiteralPath $_.FullName}).Count
  if(!$reg -and !$remaining -and !(Test-Path -LiteralPath $exe)){break}
  Start-Sleep -Milliseconds 500
 }
 "$product uninstall exit=$remove registered=$reg binaries=$remaining uninstaller=$(Test-Path -LiteralPath $exe)"
}
