# Run only inside the offline installer lab after staging the packages.
param([Parameter(Mandatory)][ValidateSet('Native','Candidate')][string]$Run)
$ErrorActionPreference = 'Stop'
if (!(Test-Path 'C:\Input\tag.txt') -or !(Test-Path 'C:\Results') -or
    [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces().Where({$_.NetworkInterfaceType -ne 'Loopback'}).Count -or
    (Get-CimInstance Win32_OperatingSystem).Caption -ne 'Microsoft Windows 11 Enterprise' -or
    !(Test-Path 'C:\Proof Lab\Packages & Tools')) {throw 'Requires offline lab'}
Set-Location 'C:\Proof Lab'
$wi = New-Object -ComObject WindowsInstaller.Installer
$codes = @{}
$report = "C:\Results\$Run-msi.jsonl"
if (Test-Path $report) {throw 'Refusing to overwrite results'}
function Write-Trial($Name,$Phase,$Result,$Status,$Good) {
    [ordered]@{name=$Name;phase=$Phase;exit=$Result;state=$Status;ok=[bool]$Good} |
        ConvertTo-Json -Compress | Add-Content -Encoding UTF8 $report
    "$Name $Phase exit=$Result state=$Status ok=$Good"
}
foreach ($file in Get-ChildItem '.\Packages & Tools' -Filter *.msi) {
    $db = $wi.OpenDatabase($file.FullName,0)
    $view = $db.OpenView("SELECT Value FROM Property WHERE Property='ProductCode'")
    $view.Execute()
    $code = $view.Fetch().StringData(1)
    $view.Close()
    if ($wi.ProductState($code) -ne -1) {throw "Pre-existing package $code"}
    $codes[$file.BaseName] = $code
}
@'
@echo off
start "" /wait /b msiexec.exe %1 "%~2" /qn /norestart /L*v "%~3"
exit /b %errorlevel%
'@ | Set-Content -Encoding ascii .\maintenance.cmd
function Invoke-PackageTrial($Name,$Phase) {
    $code = $codes[$Name]
    if (!$code) {throw "Missing package $Name"}
    $op = @{install='/i';repair='/fa';remove='/x'}[$Phase]
    $target = if ($Phase -eq 'install') {"C:\Proof Lab\Packages & Tools\$Name.msi"} else {$code}
    $dir = if ($Name -match 'x86|^launcher$') {'SysWOW64'} else {'System32'}
    $log = "C:\Proof Lab\$Name-$Phase.log"
    $p = New-Object Diagnostics.ProcessStartInfo
    $p.FileName = "C:\Windows\$dir\cmd.exe"
    $p.WorkingDirectory = 'C:\Proof Lab'
    $p.UseShellExecute = $false
    $p.CreateNoWindow = $true
    $p.Arguments = '/d /c call maintenance.cmd '+$op+' "'+$target+'" "'+$log+'"'
    $proc = [Diagnostics.Process]::Start($p)
    # Offline certificate verification alone can consume two minutes.
    if (!$proc.WaitForExit(300000)) {throw "Timeout $Name $Phase"}
    $state = $wi.ProductState($code)
    $good = $proc.ExitCode -eq 0 -and (Test-Path $log) -and $(if ($Phase -eq 'remove') {$state -eq -1} else {$state -eq 5})
    Write-Trial $Name $Phase $proc.ExitCode $state $good
    if (!$good -and (Test-Path $log)) {
        Select-String $log -Pattern 'Return value 3|Error [0-9]+|MainEngineThread is returning' | Select-Object -First 4 -ExpandProperty Line
    }
}
foreach ($name in 'artcraft-launcher-0.3.2-windows-x64','launcher','WinDirStat-x64') {
    Invoke-PackageTrial $name install
    if ($wi.ProductState($codes[$name]) -eq 5) {
        Invoke-PackageTrial $name repair
        Invoke-PackageTrial $name remove
    }
}
$stack = @()
foreach ($version in '6.0.36-win-x64','7.0.20-win-x64','7.0.5-win-x86') {
    foreach ($part in 'dotnet-host','dotnet-hostfxr','dotnet-runtime','windowsdesktop-runtime') {
        $name = "$part-$version"
        Invoke-PackageTrial $name install
        if ($wi.ProductState($codes[$name]) -eq 5) {
            $stack += $name
            Invoke-PackageTrial $name repair
        }
    }
    $root = if ($version.EndsWith('x86')) {'C:\Program Files (x86)'} else {'C:\Program Files'}
    $dir = if ($version.EndsWith('x86')) {'SysWOW64'} else {'System32'}
    $dotnet = "$root\dotnet\dotnet.exe"
    if (Test-Path $dotnet) {
        $lines = & "C:\Windows\$dir\cmd.exe" /d /c "call ""$dotnet"" --list-runtimes"
        $rc = $LASTEXITCODE
        $lines
        $ver = $version.Split('-')[0]
        $matched = @($lines | Where-Object {$_ -like "Microsoft.*.App $ver *"}).Count
        Write-Trial $version runtimes $rc $matched ($rc -eq 0 -and $matched -eq 2)
    } else {Write-Trial $version runtimes -1 0 $false}
}
[Array]::Reverse($stack)
foreach ($name in $stack) {
    if ($wi.ProductState($codes[$name]) -eq 5) {Invoke-PackageTrial $name remove}
    else {Write-Trial $name superseded 0 $wi.ProductState($codes[$name]) ($wi.ProductState($codes[$name]) -eq -1)}
}
foreach ($name in $codes.Keys | Sort-Object) {
    $state = $wi.ProductState($codes[$name])
    Write-Trial $name audit 0 $state ($state -eq -1)
}
