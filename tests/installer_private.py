"""Run Setup's real code in a private folder, with a private registry file.

Run python tests/installer_private.py X64_EXE X86_EXE. This compiles a test build
of Setup that can only see that folder, so the account's own installation,
shortcuts, ComSpec and registry are never read or changed.
"""
import ctypes
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parents[1]
POWERSHELL = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.cmd-rs|"


def setup(folder, version, x64, x86, extra):
    """A Setup of this version. Extra bytes make its shell a different build."""
    folder.mkdir()
    for name, source in (("cmd-rs-x64.exe", x64), ("cmd-rs-x86.exe", x86)):
        (folder / name).write_bytes(source.read_bytes() + extra)
    sp.check_call([POWERSHELL, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", REPO / "scripts/build-setup.ps1",
                   "-Version", version, "-Dist", folder, "-Testing"],
                  env={k: v for k, v in os.environ.items() if k != "PSMODULEPATH"})  # CI steps run in PowerShell 7
    return folder / "cmd-rs-setup.exe"


def backdate(path):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.restype = ctypes.c_void_p
    handle = ctypes.c_void_p(kernel.CreateFileW(str(path), 0x100, 7, None, 3, 0, None))
    created = ctypes.c_uint64(125911584000000000)  # 2000-01-01
    assert kernel.SetFileTime(handle, ctypes.byref(created), None, None), ctypes.get_last_error()
    kernel.CloseHandle(handle)


def main(x64, x86):
    with tempfile.TemporaryDirectory(prefix="setup & test! ", ignore_cleanup_errors=True) as tmp:
        tmp = Path(tmp).resolve()  # TEMP can be a short name, Windows reports the long one
        base = tmp / "profile"
        temp = tmp / "temp"
        base.mkdir()
        temp.mkdir()
        env = os.environ | dict(CMDRS_SETUP_TEST=str(base), TEMP=str(temp), TMP=str(temp))
        current = sp.check_output([x64, "--cmd-rs-version"], text=True).split()[1]
        same = setup(tmp / "same", current, x64, x86, b"")
        older = setup(tmp / "older", "0.0.1", x64, x86, b"older")
        newer = setup(tmp / "newer", "99.0.0", x64, x86, b"newer")
        root = base / "LocalApplicationData/Programs/cmd-rs"
        shell, installed = root / "cmd-rs.exe", root / "cmd-rs-setup.exe"
        desktop, menu = base / "DesktopDirectory/cmd-rs.lnk", base / "Programs/cmd-rs"
        bundled = (same.parent / "cmd-rs-x64.exe").read_bytes()

        def run(exe, *options):
            return sp.run([exe, "--quiet", *options], env=env, cwd=tmp, capture_output=True, text=True, timeout=60)

        def values():
            rows = sp.check_output([same, "--dump"], env=env, text=True, timeout=30).splitlines()
            return dict(row.split("=", 1) for row in rows)

        def check(ok, label, detail=None):
            assert ok, (label, detail)
            print("PASS", label, flush=True)

        def hidden_shell():
            return sp.Popen(f'"{shell}" /d /k rem a server', env=env, stdin=sp.PIPE, stdout=sp.DEVNULL,
                            creationflags=sp.CREATE_NO_WINDOW)

        sp.check_call([same, "--comspec", r"C:\Custom\shell.exe"], env=env)
        check(run(same, "--uninstall").returncode == 1, "Uninstall without an installation fails")
        p = run(same)
        check(p.returncode == 0 and shell.read_bytes() == bundled and (menu / "cmd-rs.lnk").exists(), "Fresh install", p)
        check(values()[KEY + "DisplayVersion"] == current, "Version shown in Windows Settings")

        busy = hidden_shell()
        try:
            p = run(same, "--desktop")
            check(p.returncode == 0 and desktop.exists(), "Options change while the shell runs", p)
            p = run(newer)
            check(p.returncode == 1 and shell.read_bytes() == bundled, "A running shell is not replaced", p)
            check(f"cmd-rs.exe (process {busy.pid}) /d /k rem a server, started by python" in p.stderr, "The blocking process is named", p)
            p = run(installed, "--uninstall")
            check(p.returncode == 1 and shell.exists() and installed.exists(), "Quiet uninstall reports that it is blocked", p)
        finally:
            busy.kill()
            busy.wait()

        p = run(older)
        check(p.returncode == 0 and shell.read_bytes() == bundled and installed.read_bytes() == same.read_bytes(),
              "An older Setup keeps the newer shell and Setup", p)
        check(values()[KEY + "DisplayVersion"] == current, "The kept version stays on record")
        p = run(newer)
        check(p.returncode == 0 and shell.read_bytes() == bundled + b"newer" and installed.read_bytes() == newer.read_bytes(),
              "A newer Setup replaces both", p)
        check(values()[KEY + "DisplayVersion"] == "99.0.0", "The new version is on record")

        abandoned, recent, unrelated = [temp / f"cmd-rs-setup-{name}.exe" for name in ("0" * 32, "1" * 32, "notes")]
        for path in (abandoned, recent, unrelated):
            path.write_bytes(b"copy")
        backdate(abandoned)
        backdate(unrelated)
        busy = hidden_shell()
        try:
            p = run(installed, "--desktop")
            check(p.returncode == 0, "The installed Setup changes options while the shell runs", p)
        finally:
            busy.kill()
            busy.wait()
        check(not abandoned.exists() and recent.exists() and unrelated.exists(), "Only abandoned copies in TEMP are removed")
        recent.unlink()
        unrelated.unlink()

        p = run(installed, "--uninstall")
        left = values()
        check(p.returncode == 0 and not root.exists() and not menu.exists() and not desktop.exists(),
              "Quiet uninstall has finished when it returns", (p, list(root.parent.rglob("*"))))
        check(left == {r"Environment|ComSpec": r"C:\Custom\shell.exe"}, "Only the custom ComSpec remains in the registry", left)
        deadline = time.monotonic() + 40
        while list(temp.glob("cmd-rs-setup-*")) and time.monotonic() < deadline:
            time.sleep(0.2)
        check(not list(temp.glob("cmd-rs-setup-*")), "No copy of Setup stays in TEMP", list(temp.iterdir()))


if __name__ == "__main__":
    main(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:3]))
