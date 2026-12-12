"""Exercise process-tree activation in the offline Windows Sandbox fixture."""

import hashlib
import json
import os
import subprocess as sp
import sys
import tempfile
from pathlib import Path

if (
    Path.cwd() != Path("C:/Proof Lab")
    or os.environ.get("CMDRS_MSBUILD_LAB") != "isolated"
):
    raise SystemExit("Requires offline proof guest")
exe = Path("C:/SessionTest/cmd-rs.exe")
base = Path(tempfile.mkdtemp(prefix="Session Tests ", dir=Path.cwd()))
os.chdir(base)
native = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
env = dict(os.environ, LOCALAPPDATA=str(base / "User Apps"), ComSpec=str(native))
env.pop("CustomAfterMicrosoftCommonTargets", None)
env["PATH"] = r"C:\Callers;" + env["PATH"]


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


Path("identity.py").write_text(r"""
import ctypes as c,os,json,hashlib,sys
from ctypes import wintypes as w
from pathlib import Path
k=c.WinDLL("kernel32",use_last_error=True)
k.OpenProcess.restype=w.HANDLE
h=w.HANDLE(k.OpenProcess(4096,False,os.getppid()))
size=w.DWORD(32768)
buf=c.create_unicode_buffer(size.value)
assert k.QueryFullProcessImageNameW(h,0,buf,c.byref(size))
k.CloseHandle(h)
print(json.dumps(dict(shell=buf.value,hash=hashlib.sha256(Path(buf.value).read_bytes()).hexdigest(),comspec=os.environ['ComSpec'],path=os.environ['PATH'].split(';'),targets=os.environ.get('CustomAfterMicrosoftCommonTargets'))))
sys.exit(23)
""")
Path("pythonclient.py").write_text(
    'import subprocess,sys\nsys.exit(subprocess.call("python.exe identity.py",shell=True))'
)
Path("nodeclient.js").write_text(
    """const r=require('child_process').spawnSync('python.exe identity.py',{shell:true,stdio:'inherit'});process.exit(r.status??99);"""
)
Path("psclient.ps1").write_text(
    "cmd.exe /d /c 'python.exe identity.py'\nexit $LASTEXITCODE"
)
Path("batch.cmd").write_text(
    '@echo off\n"%ComSpec%" /d /c python.exe identity.py\nexit /b %errorlevel%\n'
)
commands = {
    "comspec": r'"%ComSpec%" /d /c python.exe identity.py',
    "bare": "cmd /d /c python.exe identity.py",
    "extension": "cmd.exe /d /c python.exe identity.py",
    "python": "python.exe pythonclient.py",
    "node": "node.exe nodeclient.js",
    "powershell": "powershell.exe -NoProfile -NonInteractive -File psclient.ps1",
    "batch": "call batch.cmd",
    "nested": str(exe) + " /session /d /c python.exe pythonclient.py",
    "basic-nested": str(exe) + " /session:basic /d /c python.exe pythonclient.py",
    "native": str(native) + " /d /c python.exe identity.py",
}
results = {}
for name, cmd in commands.items():
    p = sp.run(
        f'"{exe}" /session /d /s /c "{cmd}"',
        capture_output=True,
        text=True,
        env=env,
        timeout=30,
    )
    try:
        r = json.loads(p.stdout)
        private = Path(r["comspec"])
        expected = native if name == "native" else private
        ok = (
            p.returncode == 23
            and Path(r["shell"]) == expected
            and r["hash"] == digest(expected)
            and private.name == "cmd.exe"
            and digest(private) == digest(exe)
            and r["path"][0] == str(private.parent)
            and r["path"].count(str(private.parent)) == 1
            and r["targets"]
            == (
                None
                if name == "basic-nested"
                else str(private.with_name("CmdRs.targets"))
            )
        )
        r["path"] = r["path"][0]
    except Exception as e:
        ok = False
        r = dict(error=str(e), out=p.stdout)
    results[name] = dict(ok=ok, status=p.returncode, data=r, err=p.stderr)
    print(name, ok, p.returncode, r.get("shell"), p.stderr[:100])
other = Path(r"C:\Proof Lab\Shell Folder\cmd.exe")
Path("direct.py").write_text(
    "import subprocess,sys\nsys.exit(subprocess.call("
    + repr([str(native), "/d", "/c", "python.exe identity.py"])
    + "))\n"
)
Path("literal.cmd").write_text(
    f'@echo off\n"{native}" /d /c python.exe identity.py\nexit /b %errorlevel%\n'
)
Path("wait.cmd").write_text(
    f'@echo off\nstart "" /b /wait "{native}" /d /c python.exe identity.py\nexit /b %errorlevel%\n'
)
for label, command, expected in [
    ("literal", f"{native} /d /c python.exe identity.py", exe),
    ("quoted", f'"{native}" /d /c python.exe identity.py', exe),
    ("mixed-case", f"{str(native).upper()} /d /c python.exe identity.py", exe),
    ("variable", r'"%SystemRoot%\System32\cmd.exe" /d /c python.exe identity.py', exe),
    ("start", f'start "" /b /wait "{native}" /d /c python.exe identity.py', exe),
    ("start-errorlevel", "call wait.cmd", exe),
    ("batch-literal", "call literal.cmd", exe),
    ("pipeline", f'echo hi | "{native}" /d /c python.exe identity.py', exe),
    ("reset", f"{exe} /session /d /c {native} /d /c python.exe identity.py", native),
    ("direct-api", "python.exe direct.py", native),
    ("other-cmd", f'"{other}" /d /c python.exe identity.py', other),
]:
    p = sp.run(
        f'"{exe}" /session:redirect /d /s /c "{command}"',
        capture_output=True,
        text=True,
        env=env,
        timeout=30,
    )
    try:
        data = json.loads(p.stdout)
        # START succeeds (0) while its waited child's ERRORLEVEL is 23.
        ok = (
            p.returncode == (0 if label == "start" else 23)
            and Path(data["shell"]) == expected
            and data["hash"] == digest(expected)
        )
        data["path"] = data["path"][0]
    except ValueError:
        data, ok = {"out": p.stdout}, False
    results["redirect-" + label] = dict(
        ok=ok, status=p.returncode, expected=str(expected), data=data, err=p.stderr
    )
    print(label, ok, p.returncode, data.get("shell"), p.stderr[:100])

override = str(base / "Existing.targets")
p = sp.run(
    [exe, "/session", "/d", "/c", "set CustomAfterMicrosoftCommonTargets"],
    env=dict(env, CustomAfterMicrosoftCommonTargets=override),
    text=True,
    capture_output=True,
    timeout=20,
)
results["existing-import"] = dict(
    ok=override in p.stdout and "skipped" in p.stderr, out=p.stdout, err=p.stderr
)
p = sp.run(
    [exe, "/d", "/c", "set ComSpec"],
    env=env,
    text=True,
    capture_output=True,
    timeout=20,
)
results["inactive"] = dict(ok=str(native).lower() in p.stdout.lower(), out=p.stdout)
Path(sys.argv[1]).write_text(json.dumps(results, indent=2))
print(sum(r["ok"] for r in results.values()), "of", len(results))
sys.exit(int(not all(r["ok"] for r in results.values())))
