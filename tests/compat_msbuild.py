"""Offline .NET SDK 9 MSBuild Exec comparison. Run inside the disposable proof guest."""

import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import uuid

root = Path.cwd()
if root != Path(r"C:\Proof Lab") or os.environ.get("CMDRS_MSBUILD_LAB") != "isolated":
    raise SystemExit("Requires the offline Sandbox proof fixture")
lab = Path(tempfile.mkdtemp(prefix="Build check ", dir=root))
shells = root / "Shell Folder"
windows = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
candidate = shells / "cmd-rs.exe"
private = shells / "cmd.exe"
missing = shells / "no-such-shell.exe"
sdk = Path("C:/SDK/dotnet.exe")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


session = sys.argv[2] if len(sys.argv) > 2 else None
if session == "system":
    selected = Path(os.environ["ComSpec"])
    assert selected == windows
    assert not os.environ.get("CustomAfterMicrosoftCommonTargets")
    assert not os.environ.get("CMDRS_REDIRECT_SYSTEM_CMD")
    assert digest(windows) == digest(Path("C:/SessionTest/cmd-rs.exe"))
    assert digest(windows) != digest(root / "Microsoft-cmd-x64.exe")
elif session:
    assert session in ("basic", "auto", "redirect")
    selected = Path(os.environ["ComSpec"])
    assert selected.name.lower() == "cmd.exe"
    assert selected.parent == Path(os.environ["PATH"].split(";")[0])
    assert (
        digest(selected) == digest(Path("C:/SessionTest/cmd-rs.exe")) != digest(windows)
    )
else:
    assert (
        digest(candidate)
        == digest(private)
        == digest(Path("C:/Input/cmd-rs.exe"))
        != digest(windows)
    )
assert not missing.exists()
out = Path(sys.argv[1])
results = []
witness = r"""
import json,os,subprocess as sp,sys
from pathlib import Path
pid=os.getppid()
# Query only the two live parents of this process. The selected shell must
# launch the witness directly, with dotnet as its own immediate parent.
code=r'''
$ErrorActionPreference='Stop'
$parent=Get-CimInstance Win32_Process -Filter "ProcessId=PID_VALUE"
$caller=Get-CimInstance Win32_Process -Filter "ProcessId=$($parent.ParentProcessId)"
[pscustomobject]@{
    shell=$parent.ExecutablePath
    pid=$parent.ProcessId
    command=$parent.CommandLine
    hash=(Get-FileHash -LiteralPath $parent.ExecutablePath -Algorithm SHA256).Hash
    caller=$caller.ExecutablePath
    caller_pid=$caller.ProcessId
} | ConvertTo-Json -Compress
'''.replace('PID_VALUE',str(pid))
data=json.loads(sp.check_output(['powershell.exe','-NoProfile','-NonInteractive','-Command',code],text=True,timeout=20))
assert data['pid']==pid
data.update(args=sys.argv[1:],comspec=os.environ['ComSpec'])
Path('witness.json').write_text(json.dumps(data))
print("parent="+data['shell'])
sys.exit(int(sys.argv[2]))
"""
project = """<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net9.0</TargetFramework>
    <UseSharedCompilation>false</UseSharedCompilation>
    <NuGetAudit>false</NuGetAudit>
    <ProofCommand>python.exe witness.py $(Stamp) $(ChildCode) &quot;two words&quot; &quot;a&amp;b&quot;</ProofCommand>
  </PropertyGroup>
  <Target Name="VerifyShell" BeforeTargets="Build">
    <Exec Condition="'$(ShellFile)' == ''" Command="$(ProofCommand)" />
    <Exec Condition="'$(ShellFile)' != ''" ToolPath="$(ShellFolder)" ToolExe="$(ShellFile)" Command="$(ProofCommand)" />
  </Target>
</Project>
"""


def run(args, env):
    proc = sp.Popen(
        [str(sdk), *args],
        cwd=lab,
        env=env,
        stdin=sp.DEVNULL,
        stdout=sp.PIPE,
        stderr=sp.STDOUT,
        text=True,
        errors="replace",
    )
    try:
        log = proc.communicate(timeout=100)[0]
    except sp.TimeoutExpired:
        proc.kill()
        proc.wait()
        raise
    return proc.pid, proc.returncode, log


if session == "system":
    # The default Exec receives only the command. No private shell directory on PATH.
    project = project.replace("python.exe witness.py", r"C:\Py\python.exe witness.py")
(lab / "Example.csproj").write_text(project)
(lab / "NuGet.Config").write_text(
    "<configuration><packageSources><clear /></packageSources></configuration>"
)
(lab / "witness.py").write_text(witness)
(lab / "Program.cs").write_text('System.Console.WriteLine("PROOF "+args[0]);')
base_env = (
    os.environ.copy()
    if session == "system"
    else dict(os.environ, ComSpec=str(selected if session else windows))
)
pid, rc, log = run(
    ["restore", "Example.csproj", "--configfile", "NuGet.Config", "/nr:false"], base_env
)
print(log)
assert rc == 0
trials = [
    ("windows", windows, None, windows),
    ("comspec-private", private, None, windows),
    ("comspec-branded", candidate, None, windows),
    ("explicit-private", windows, private, private),
    ("explicit-branded", windows, candidate, candidate),
    ("missing", candidate, missing, None),
]
if session:
    trials = [(session, selected, None, windows if session == "basic" else selected)]
    if session == "system":
        trials += [
            ("absolute-system", windows, windows, windows),
            ("missing", windows, missing, None),
        ]
    if session == "redirect":
        trials += [
            ("system-path", selected, windows, selected),
            ("other-copy", selected, private, private),
            ("missing", selected, missing, None),
        ]
    if session == "auto":
        trials += [
            ("respect-explicit", selected, windows, windows),
            ("missing", selected, missing, None),
        ]
for mode, comspec, tool, expected in trials:
    env = (
        base_env.copy() if session == "system" else dict(base_env, ComSpec=str(comspec))
    )
    if mode.startswith("comspec-"):
        env["PATH"] = str(shells) + ";" + env["PATH"]
    for action in ["build"] if mode == "missing" else ["build", "publish", "failure"]:
        stamp = uuid.uuid4().hex
        code = 37 if action == "failure" else 0
        marker = lab / "witness.json"
        marker.unlink(missing_ok=True)
        folder = lab / ("output " + stamp)
        args = [
            "publish" if action == "publish" else "build",
            "Example.csproj",
            "--no-restore",
            "-c",
            "Release",
            "-o",
            str(folder),
            "/nr:false",
            "/p:Stamp=" + stamp,
            "/p:ChildCode=" + str(code),
        ]
        if tool:
            args.extend(
                ["/p:ShellFolder=" + str(tool.parent), "/p:ShellFile=" + tool.name]
            )
        pid, rc, log = run(args, env)
        record = json.loads(marker.read_text()) if marker.exists() else {}
        runtime = None
        if expected is None:
            ok = rc != 0 and "MSB6004" in log and missing.name in log and not record
        else:
            ok = (
                record.get("args") == [stamp, str(code), "two words", "a&b"]
                and Path(record["comspec"]) == comspec
                and Path(record["caller"]) == sdk
                and record["caller_pid"] == pid
                and Path(record["shell"]) == expected
                and record["hash"].lower() == digest(expected)
            )
            if code:
                ok = ok and rc != 0 and "MSB3073" in log and "code 37" in log
            else:
                ok = ok and rc == 0 and (folder / "Example.dll").is_file()
                if ok:
                    _, run_rc, runtime = run([str(folder / "Example.dll"), stamp], env)
                    ok = run_rc == 0 and runtime.strip() == "PROOF " + stamp
        results.append(
            dict(
                mode=mode,
                action=action,
                ok=ok,
                stamp=stamp,
                expected=str(expected) if expected else None,
                dotnet_pid=pid,
                args=args,
                status=rc,
                record=record,
                log=log,
                runtime=runtime,
            )
        )
        out.write_text(json.dumps(results, indent=2))
        print(
            mode,
            action,
            rc,
            record.get("shell"),
            "OK" if ok else "FAIL " + log[-450:],
            flush=True,
        )
print(sum(r["ok"] for r in results), "of", len(results))
sys.exit(int(not all(r["ok"] for r in results)))
