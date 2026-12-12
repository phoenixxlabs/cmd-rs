"""Observe shell compatibility on Windows. No installation or persistent settings.

Run python tests/replacement.py [path-to-cmd-rs.exe] after a release build.
Rows are observations, not assertions. Each result includes the actual exit code,
stdout and stderr. Node rows show the status and streams of Node's shell child.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def main():
    repo = Path(__file__).resolve().parents[1]
    exe = Path(sys.argv[1] if len(sys.argv) > 1 else repo / "target/release/cmd-rs.exe").resolve(strict=True)
    root = Path(os.environ["SystemRoot"])
    native = root / "System32/cmd.exe"
    node = shutil.which("node.exe")
    with tempfile.TemporaryDirectory(prefix="cmdrs-") as folder:
        work = Path(folder)
        (work / "local.txt").write_bytes(b"hi")
        (work / "ctrlz.cmd").write_bytes(b"@echo off\r\necho hi\x1aecho tail\r\necho next\r\n")
        (work / "nulbyte.cmd").write_bytes(b"@echo off\r\necho abc\x00def\r\necho next\r\n")
        (work / "fallback.cmd").write_bytes(b"@echo off\r\ntrue && echo ran\r\n")
        (work / "child.cmd").write_bytes(b"@echo off\r\necho [%~1]\r\nexit /b 7\r\n")
        (work / "start.cmd").write_bytes(
            b'@echo off\r\nset "AUDITMARK=after"\r\n'
            b'start "" /b /i /wait "%SystemRoot%\\System32\\cmd.exe" /d /c set AUDITMARK\r\n'
        )
        (work / "probe.js").write_text("""
const r = require('node:child_process').spawnSync('echo ok && exit /b 7',
    {shell: true, timeout: 5000, input: '', encoding: 'utf8'});
console.log(JSON.stringify([r.status, r.stdout, r.stderr, r.error?.code]));
""", encoding="ascii")
        variants = [("Windows", native, None), ("default", exe, None), ("bridge off", exe, "0")]
        for directory in ["private", "private shell"]:
            dest = work / directory / "cmd.exe"
            dest.parent.mkdir()
            shutil.copyfile(exe, dest)
            variants.append((str(dest), dest, "0"))
        if not node:
            print("Node unavailable, skipping Node probes")
        elif " " in folder:
            print("TEMP contains spaces. Both private paths contain spaces.")
        for name, shell, mode in variants:
            print("\n", name)
            env = dict(SystemRoot=str(root), windir=str(root), PATH=f"{root}\\System32;{root}",
                       PATHEXT=".COM;.EXE;.BAT;.CMD", ComSpec=str(shell), USERPROFILE=folder,
                       TMP=folder, TEMP=folder, AUDITMARK="before")
            if mode:
                env["CMDRS_BRIDGE"] = mode
            for switches in ["/c true && echo ran", "/c fallback.cmd", "/c start.cmd",
                             '/s /c ""%ComSpec%" /d /c exit 7"', '/s /c ""child.cmd" "a b""',
                             "/c echo a|findstr a", '/v:on /c "set a=b&echo !a!"',
                             "/u /c echo caf\u00e9", "/c dir /-n local.txt",
                             "/c ctrlz.cmd", "/c nulbyte.cmd", "/c echo " + "x" * 8200]:
                r = subprocess.run(f'"{shell}" /d {switches}', env=env, cwd=work,
                                   input=b"", capture_output=True, timeout=10)
                if len(switches) > 8000:
                    print("echo 8200 characters", r.returncode, len(r.stdout), "bytes", r.stderr)
                else:
                    print(ascii(switches), r.returncode, r.stdout, r.stderr)
            if node:
                r = subprocess.run([node, "probe.js"], env=env, cwd=work, input=b"",
                                   capture_output=True, timeout=10, check=True)
                print("Node shell child", ascii(json.loads(r.stdout)))


if __name__ == "__main__":
    main()
