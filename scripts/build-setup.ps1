# -Testing builds a Setup that only sees the private folders of tests/installer_private.py.
param([Parameter(Mandatory)][string]$Version,[string]$Dist,[switch]$Testing)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
if(!$Dist){ $Dist="$root\dist" }
$net=Join-Path $env:WINDIR 'Microsoft.NET\Framework\v4.0.30319'
$src="$root\installer"
$icon="$root\docs\images\cmd-rs.ico"
$versionSource=if($Testing){ "$Dist\SetupVersion.cs" } else { "$root\target\SetupVersion.cs" }
"[assembly: System.Reflection.AssemblyVersion(""$Version.0"")]" | Set-Content $versionSource -Encoding ascii
$opts=@('/nologo','/target:winexe','/platform:anycpu','/optimize+','/utf8output',
    "/out:$Dist\cmd-rs-setup.exe","/win32icon:$icon","/resource:$icon,cmd-rs.ico",
    "/resource:$src\Setup.xaml,Setup.xaml","/win32manifest:$PSScriptRoot\setup.manifest",
    "/resource:$PSScriptRoot\getting-started.txt,Getting_started.txt",
    "/resource:$PSScriptRoot\terminal-profile.json,terminal-profile.json",
    "/resource:$root\LICENSE,LICENSE","/resource:$root\COMMERCIAL-LICENSE.md,COMMERCIAL-LICENSE.md",
    '/r:System.Xaml.dll','/r:Microsoft.CSharp.dll')
foreach($arch in 'x86','x64'){ $opts+="/resource:$Dist\cmd-rs-$arch.exe,cmd-rs-$arch.exe" }
foreach($lib in 'WindowsBase','PresentationCore','PresentationFramework'){ $opts+="/r:$net\WPF\$lib.dll" }
if($Testing){ $opts+='/define:TESTING','/main:InstallerTest',"$root\tests\installer_test.cs" }
& "$net\csc.exe" @opts "$src\Setup.cs" "$src\Install.cs" $versionSource
if($LASTEXITCODE){ throw 'Installer build failed.' }
