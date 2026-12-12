# Windows Installer failure paths. Run only in the disposable guest.
$ErrorActionPreference='Stop'
if (!(Test-Path 'C:\Input\tag.txt') -or !(Test-Path 'C:\Proof Lab\Packages & Tools') -or
    [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces().Where({$_.NetworkInterfaceType -ne 'Loopback'}).Count) {
    throw 'Requires offline lab'
}
Set-Location 'C:\Proof Lab'
$unused = '{D9711C29-5E45-4BA4-B281-3E4E87B7EE40}'
$wi = New-Object -ComObject WindowsInstaller.Installer
if ($wi.ProductState($unused) -ne -1) {throw 'Unexpected existing product'}
@'
@echo off
setlocal
start "" /wait /b "%SystemRoot%\System32\msiexec.exe" %* /qn /norestart
set "rc=%errorlevel%"
endlocal & exit /b %rc%
'@ | Set-Content -Encoding ascii 'try setup.cmd'
$cases=[ordered]@{
    absent='/x '+$unused
    missing='/i "C:\Proof Lab\Packages & Tools\missing package.msi"'
    repair='/fa '+$unused
}
foreach($dir in 'System32','SysWOW64') {
    $shell="C:\Windows\$dir\cmd.exe"
    foreach($name in $cases.Keys) {
        $argsText=$cases[$name]
        foreach($method in 'direct','call','chain') {
            $start=New-Object Diagnostics.ProcessStartInfo
            $start.FileName=$shell
            $start.WorkingDirectory='C:\Proof Lab'
            $start.UseShellExecute=$false
            $start.CreateNoWindow=$true
            $start.RedirectStandardOutput=$true
            $start.RedirectStandardError=$true
            $command=switch($method){
                direct {"msiexec.exe $argsText /qn /norestart"}
                call {'call "try setup.cmd" '+$argsText}
                chain {'call "try setup.cmd" '+$argsText+' && echo unexpected || echo failed=!errorlevel!'}
            }
            $start.Arguments='/d /v:on /c '+$command
            $proc=[Diagnostics.Process]::Start($start)
            if(!$proc.WaitForExit(60000)){throw "timeout $method $name"}
            $expected=if($name -eq 'missing'){1619}else{1605}
            # MSI writes UTF-16LE diagnostics, followed by the shell's single-byte ECHO.
            $bytes=New-Object IO.MemoryStream
            $proc.StandardOutput.BaseStream.CopyTo($bytes)
            $bytes.Position=0
            $hash=(Get-FileHash -InputStream $bytes).Hash
            $stdout=[Text.Encoding]::ASCII.GetString($bytes.ToArray()).Replace([string][char]0,'').Trim()
            $bytes.Dispose()
            $stderr=$proc.StandardError.ReadToEnd().Trim()
            $ok=if($method -eq 'chain') {
                $proc.ExitCode -eq 0 -and $stdout.EndsWith("failed=$expected")
            } else {
                $proc.ExitCode -eq $expected -and $stdout.Length -gt 0
            }
            [ordered]@{shell=$dir;test=$name;method=$method;exit=$proc.ExitCode;stdoutHash=$hash;stderr=$stderr;ok=($ok -and !$stderr)}|ConvertTo-Json -Compress
        }
    }
}
