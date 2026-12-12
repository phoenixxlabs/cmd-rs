"""Offline project builds in the isolated Windows Sandbox application fixture."""

import json
import os
import subprocess as sp
import sys
import tempfile
from pathlib import Path

if os.environ.get("CMDRS_APP_LAB") != "isolated" or Path.cwd() != Path("C:/App Lab"):
    raise SystemExit("Requires the disposable application lab")
sp.run(
    [
        "powershell.exe",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        """
$ErrorActionPreference='Stop'
if ([Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces().Where({$_.NetworkInterfaceType -ne 'Loopback'}).Count) {throw 'Unexpected adapter'}
""",
    ],
    check=True,
)
lab = Path(tempfile.mkdtemp(dir=Path.cwd(), prefix="Project Build "))
print(lab)
shells = dict(
    native=r"C:\Windows\System32\cmd.exe",
    private=r"C:\App Lab\Private Shell\cmd.exe",
    branded=r"C:\App Lab\Release Files\cmd-rs.exe",
)
results = {}
for mode, shell in shells.items():
    project = lab / mode
    project.mkdir()
    env = dict(
        os.environ,
        ComSpec=shell,
        DOTNET_ROOT=r"C:\BuildTools\dotnet",
        DOTNET_CLI_TELEMETRY_OPTOUT="1",
        DOTNET_NOLOGO="1",
        DOTNET_SKIP_FIRST_TIME_EXPERIENCE="1",
        DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE="true",
        DOTNET_GENERATE_ASPNET_CERTIFICATE="false",
        MSBUILDDISABLENODEREUSE="1",
        DENO_NO_UPDATE_CHECK="1",
        CI="true",
        npm_config_offline="true",
        npm_config_update_notifier="false",
        npm_config_fund="false",
    )
    env["PATH"] = (
        r"C:\BuildTools\dotnet;C:\BuildTools;C:\Py;C:\Node;C:\Git\cmd;" + env["PATH"]
    )

    def run(label, command, token="", rc=0, parent=False, observe=False):
        if isinstance(command, str):
            command = f'"{shell}" /d /s /c "{command}"'
        try:
            proc = sp.run(
                command,
                cwd=project,
                env=env,
                input="",
                capture_output=True,
                text=True,
                errors="replace",
                timeout=100,
            )
            status, out, err = proc.returncode, proc.stdout, proc.stderr
        except Exception as exc:
            status, out, err = -1, "", repr(exc)
        used = [
            line.split("PARENT=", 1)[1].strip()
            for line in out.splitlines()
            if "PARENT=" in line and "print(" not in line
        ]
        ok = (
            status == rc
            and token in out
            and (
                not parent
                or bool(used)
                and all(p.lower() == shell.lower() for p in used)
            )
        )
        results[mode + "-" + label] = dict(
            ok=ok, status=status, parents=used, out=out, err=err, observe=observe
        )
        Path(sys.argv[1]).write_text(json.dumps(results, indent=2))
        print(
            mode,
            label,
            status,
            used,
            "OK" if ok else "FAIL " + repr((out + err)[-240:]),
            flush=True,
        )

    (project / "parent.py").write_text(r"""
import ctypes as c,os,sys
from ctypes import wintypes as w
k=c.WinDLL("kernel32",use_last_error=True)
k.OpenProcess.restype=w.HANDLE
h=w.HANDLE(k.OpenProcess(4096,False,os.getppid()))
size=w.DWORD(32768)
buf=c.create_unicode_buffer(size.value)
assert k.QueryFullProcessImageNameW(h,0,buf,c.byref(size))
k.CloseHandle(h)
print("PARENT="+buf.value)
print("ARGS="+repr(sys.argv[1:]))
""")
    (project / "NuGet.Config").write_text(
        "<configuration><packageSources><clear /></packageSources></configuration>"
    )
    (project / "Example.csproj").write_text("""
<Project Sdk="Microsoft.NET.Sdk">
<PropertyGroup>
<OutputType>Exe</OutputType><TargetFramework>net9.0</TargetFramework>
<NuGetAudit>false</NuGetAudit><UseSharedCompilation>false</UseSharedCompilation>
</PropertyGroup>
<Target Name="ShellCheck" BeforeTargets="Build">
<Exec Command="python parent.py msbuild"/>
</Target>
</Project>""")
    (project / "Program.cs").write_text(r"""
using System;
using System.Diagnostics;
var app = new ProcessStartInfo(Environment.GetEnvironmentVariable("ComSpec")!, "/d /c python parent.py dotnet");
app.UseShellExecute = false;
using var child = Process.Start(app)!;
child.WaitForExit();
return child.ExitCode;
""")
    run(
        "restore",
        "dotnet restore Example.csproj --configfile NuGet.Config /nr:false",
        "Restored",
    )
    run(
        "build",
        "dotnet build Example.csproj --no-restore /nr:false",
        "ARGS=['msbuild']",
        observe=True,
    )
    run("run", "dotnet bin\\Debug\\net9.0\\Example.dll", "ARGS=['dotnet']", parent=True)
    run(
        "publish",
        'dotnet publish Example.csproj --no-restore -c Release -o "output dir" /nr:false',
        "ARGS=['msbuild']",
        observe=True,
    )
    run("published", r'"output dir\Example.exe"', "ARGS=['dotnet']", parent=True)
    run("clean", "dotnet clean Example.csproj /nr:false", "Build succeeded")
    (project / "check.ts").write_text("""
const shell=Deno.env.get("ComSpec")!;
const proc=new Deno.Command(shell,{args:["/d","/c","python parent.py deno"]});
const result=await proc.output();
console.log(new TextDecoder().decode(result.stdout));
Deno.exit(result.code);
""")
    run(
        "deno",
        "deno run --no-config --no-remote --no-prompt --allow-env=ComSpec --allow-run check.ts",
        "ARGS=['deno']",
        parent=True,
    )
    for version, cli in [
        ("10", r"node C:\BuildTools\pnpm\10.34.5\bin\pnpm.cjs"),
        ("12", r"C:\BuildTools\pnpm\12.3.4\pnpm-native.exe"),
    ]:
        pkg = project / ("pnpm" + version)
        pkg.mkdir()
        (pkg / "package.json").write_text(
            json.dumps(
                dict(
                    name="sample",
                    version="1.0.0",
                    scripts=dict(
                        build="python ../parent.py build",
                        args="python ../parent.py",
                        fail="exit /b 31",
                    ),
                )
            )
        )
        prefix = cli + " --dir pnpm" + version + " "
        run(
            "pnpm" + version + "-install",
            prefix + "install --offline --ignore-scripts --no-frozen-lockfile",
        )
        run(
            "pnpm" + version + "-default",
            prefix + "run build",
            "ARGS=['build']",
            parent=True,
        )
        run(
            "pnpm" + version + "-default-args",
            prefix + 'run args "words here"',
            "ARGS=['words here']",
            parent=True,
        )
        run("pnpm" + version + "-default-error", prefix + "run fail", "", 31)
        (pkg / ".npmrc").write_text("script-shell=" + shell + "\n")
        run(
            "pnpm" + version + "-explicit",
            prefix + "run build",
            "ARGS=['build']",
            parent=True,
        )
        run(
            "pnpm" + version + "-args",
            prefix + 'run args "words here"',
            "ARGS=['words here']",
            parent=True,
        )
        run("pnpm" + version + "-error", prefix + "run fail", "", 31)
print(sum(row["ok"] for row in results.values()), "of", len(results))
sys.exit(int(not all(row["ok"] for row in results.values())))
