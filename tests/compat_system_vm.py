"""Post-install observations only. No OS file modifications by this test."""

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
    raise SystemExit("Requires offline lab")


def sha(f):
    return hashlib.sha256(Path(f).read_bytes()).hexdigest()


lab = Path(tempfile.mkdtemp(prefix="Stock Caller "))
os.chdir(lab)
x64 = Path(r"C:\Windows\System32\cmd.exe")
wow = Path(r"C:\Windows\SysWOW64\cmd.exe")
sources = sys.argv[2:] or ["C:/SessionTest/cmd-rs.exe"] * 2
images = {x64: sha(sources[0]), wow: sha(sources[1])}
assert all(sha(path) == expected for path, expected in images.items())
assert Path(os.environ["ComSpec"]) == x64 and not os.environ.get(
    "CustomAfterMicrosoftCommonTargets"
)
assert not os.environ.get("CMDRS_REDIRECT_SYSTEM_CMD")
Path("probe.py").write_text(r"""
import ctypes as c,os,sys,hashlib,json
from ctypes import wintypes as w
from pathlib import Path
k=c.WinDLL('kernel32',use_last_error=True)
k.OpenProcess.restype=w.HANDLE
h=w.HANDLE(k.OpenProcess(4096,False,os.getppid()))
buf=c.create_unicode_buffer(32768)
n=w.DWORD(len(buf))
assert k.QueryFullProcessImageNameW(h,0,buf,c.byref(n))
k.CloseHandle(h)
print(json.dumps(dict(parent=buf.value,pid=os.getppid(),hash=hashlib.sha256(Path(buf.value).read_bytes()).hexdigest(),args=sys.argv[1:])))
sys.exit(23)
""")
Path("child.cmd").write_text(
    '@echo off\nC:\\Py\\python.exe probe.py "words here" "x&y"\nexit /b %errorlevel%\n'
)
Path("ps.ps1").write_text("""
Write-Output ([IntPtr]::Size)
& "$env:windir\\System32\\cmd.exe" /d /c child.cmd
exit $LASTEXITCODE
""")
Path("node.js").write_text(
    """const r=require('node:child_process').spawnSync("child.cmd",{shell:true,stdio:'inherit'});process.exit(r.status??99);"""
)
cases = {
    "python-absolute": ([x64, "/d", "/c", "child.cmd"], x64),
    "python-wow64": ([wow, "/d", "/c", "child.cmd"], wow),
    "python-shell": ("child.cmd", x64),
    "bare-cmd": (["cmd.exe", "/d", "/c", "child.cmd"], x64),
    "node": ([r"C:\Callers\node.exe", "node.js"], x64),
    "ps64": (
        [
            x64.parent / "WindowsPowerShell/v1.0/powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-File",
            "ps.ps1",
        ],
        x64,
    ),
    "ps32": (
        [
            wow.parent / "WindowsPowerShell/v1.0/powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-File",
            "ps.ps1",
        ],
        wow,
    ),
}
r = {}
for label, (cmd, expected) in cases.items():
    p = sp.run(
        cmd,
        shell=isinstance(cmd, str),
        input="",
        text=True,
        capture_output=True,
        timeout=25,
    )
    try:
        marker = json.loads(p.stdout.splitlines()[-1])
        ok = (
            Path(marker["parent"]) == expected
            and marker["hash"] == images[expected]
            and marker["args"] == ["words here", "x&y"]
            and p.returncode == 23
        )
        if label.startswith("ps"):
            ok = ok and p.stdout.splitlines()[0] == ("4" if label == "ps32" else "8")
    except (IndexError, ValueError, KeyError):
        ok = False
    r[label] = dict(
        ok=ok, expected=str(expected), out=p.stdout, err=p.stderr, status=p.returncode
    )
    print(label, ok, p.returncode, p.stdout.strip(), p.stderr[:150])
Path(sys.argv[1]).write_text(json.dumps(r, indent=2))
sys.exit(int(not all(v["ok"] for v in r.values())))
