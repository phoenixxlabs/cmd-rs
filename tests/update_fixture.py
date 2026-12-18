"""Build the offline fixture for self_update.py and update_cdn.py.

Run python tests/update_fixture.py X64_EXE X86_EXE NEW_DIRECTORY. The two builds
under test become the installed version. Small C# programs stand in for the newer
release and for GitHub CLI, so nothing is downloaded or installed.
"""
import ctypes
from contextlib import contextmanager
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys

NEXT = "99.0.0"
HERE = Path(__file__).resolve().parent
CSC = Path(os.environ["SystemRoot"]) / "Microsoft.NET/Framework/v4.0.30319/csc.exe"


def version(exe):
    return sp.check_output([exe, "--cmd-rs-version"], text=True, timeout=10).split()[1]


def environment(**changes):
    """os.environ has uppercase names on Windows. Another spelling would add a
    second entry, and the child could still see the real Program Files."""
    return os.environ | {name.upper(): value for name, value in changes.items()}


@contextmanager
def exclusive(path):
    """Hold a file the way a running updater holds its lock."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.restype = ctypes.c_void_p
    handle = kernel.CreateFileW(str(path), 0x40000000, 0, None, 3, 0, None)
    assert handle != ctypes.c_void_p(-1).value, ctypes.get_last_error()
    try:
        yield
    finally:
        kernel.CloseHandle(ctypes.c_void_p(handle))


def newer_modules(folder):
    """The part of PowerShell 7 that hides Get-FileHash from Windows PowerShell."""
    module = folder / "Modules/Microsoft.PowerShell.Utility"
    module.mkdir(parents=True)
    (module / "Microsoft.PowerShell.Utility.psd1").write_text("""@{
GUID = '1DA87E53-152B-403E-98DC-74D7B4D63D59'
ModuleVersion = '7.0.0.0'
CompatiblePSEditions = @('Core')
PowerShellVersion = '3.0'
CmdletsToExport = @('Get-FileHash', 'ConvertFrom-Json', 'Invoke-RestMethod', 'Invoke-WebRequest', 'New-Object')
NestedModules = @('Microsoft.PowerShell.Commands.Utility.dll')
}""")
    return module.parent


def build(x64, x86, root):
    for name in ("seed", "release", "GitHub CLI"):
        (root / name).mkdir(parents=True)
    shutil.copyfile(x64, root / "seed/cmd-rs-x64.exe")
    shutil.copyfile(x86, root / "seed/cmd-rs-x86.exe")
    shutil.copyfile(HERE.parent / "src/unix/update.ps1", root / "update.ps1")

    def compile(out, source, *options):
        sp.check_call([CSC, "/nologo", f"/out:{out}", *options, HERE / source], cwd=root)
    compile("GitHub CLI\\gh.exe", "release_fixture.cs")
    for arch in ("x64", "x86"):
        compile(f"release\\cmd-rs-{arch}.exe", "release_probe.cs", f"/define:{arch.upper()}")
        compile(f"probe-{arch}.exe", "release_probe.cs", f"/define:{arch.upper()};FAILS")


if __name__ == "__main__":
    build(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]).resolve())
