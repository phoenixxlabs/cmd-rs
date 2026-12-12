"""Compare COPY output, file bytes and attributes in isolated local directories."""

import ctypes
import os
from pathlib import Path
import subprocess
import sys
import tempfile

NATIVE = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
CANDIDATE = Path(sys.argv[1] if len(sys.argv) > 1 else "target/release/cmd-rs.exe").resolve(strict=True)


def run(shell, command, mask, existing):
    with tempfile.TemporaryDirectory(prefix="copy attributes ") as temp:
        root = Path(temp)
        (root / "folder").mkdir()
        (root / "two.dat").write_bytes(b"other")
        source = root / "src.dat"
        source.write_bytes(b"abc")
        if existing:
            (root / "out.dat").write_bytes(b"old")
        if not ctypes.windll.kernel32.SetFileAttributesW(str(source), mask):
            raise ctypes.WinError()
        p = subprocess.run(
            f'"{shell}" /d /c copy {command}',
            cwd=root,
            env=dict(os.environ, CMDRS_BRIDGE="0"),
            capture_output=True,
            input=b"",
            timeout=8,
        )
        files = {
            str(f.relative_to(root)): (f.stat().st_file_attributes, f.read_bytes())
            for f in root.rglob("*")
            if f.is_file()
        }
        return p.returncode, p.stdout, p.stderr, files


def cases():
    for mask in [0x20, 0x21, 1, 2, 4, 6, 0x22, 0x24, 0x27, 0x80]:
        for flags in ["/y", "/y /b", "/y /z", "/y /a"]:
            for existing in [False, True]:
                yield f"{flags} src.dat out.dat", mask, existing
    for mask in [0x21, 2, 4]:
        for operands in [
            "src.dat+two.dat out.dat",
            "two.dat+src.dat out.dat",
            "*.dat out.dat",
            "*.dat folder",
            "s*.dat folder",
            "s*.dat out.dat",
            "src.dat folder",
        ]:
            yield f"/y {operands}", mask, False


if __name__ == "__main__":
    bad = 0
    tests = list(cases())
    for args in tests:
        a, b = [run(shell, *args) for shell in [NATIVE, CANDIDATE]]
        if a != b:
            bad += 1
            print(args, a, b)
    print(len(tests), "COPY attribute comparisons,", bad, "differences")
    sys.exit(bool(bad))
