"""Compare START with Windows using a child that reports its own CPU mask."""

import subprocess as sp
import sys
import os
import tempfile
from pathlib import Path

exe = Path(sys.argv[1] if len(sys.argv) > 1 else "target/release/cmd-rs.exe").resolve(
    strict=True
)
native = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
failures = 0
with tempfile.TemporaryDirectory() as d:
    Path(d, "read.py").write_text("""import ctypes as c
k=c.windll.kernel32
mask=c.c_size_t()
system=c.c_size_t()
assert k.GetProcessAffinityMask(c.c_void_p(-1),c.byref(mask),c.byref(system))
print(hex(mask.value))
""")
    cases = [
        "",
        "/affinity 1",
        "/affinity 0x3",
        "/affinity 10",
        "/affinity a",
        "/affinity 0",
        "/affinity -1",
        "/affinity xyz",
        "/affinity 1g",
        "/affinity 100000000",
        "/affinity ffffffffffffffff",
        "/affinity 1 /affinity 2",
        "/node 0",
        "/node 1",
        "/node 999",
        "/node -1",
        "/node xx",
        "/node 0 /affinity 4",
        "/node 0 /node 1",
        "/machine amd64",
        "/machine x86",
        "/machine bogus",
        '/affinity "2"',
        "/affinity +3",
        "/node 0a",
        "/node 0x0",
        "/machine x64",
        "/machine arm",
        "/machine arm64",
        "/machine AMD64",
        "/affinity 100000003",
        "/affinity 0Xf",
        "/affinity 10000000000000000",
        "/node 0 /affinity 100000000",
        "/machine amd64 /node 0 /affinity 2",
        "/affinity 3 /node 0 /machine amd64",
        "/machine x86 /machine amd64",
        "/machine amd64 /machine x86",
        "/node 00",
        "/node +0",
        "/node 65536",
        "/node 0 /node 0",
        "/affinity 0x",
        "/affinity 0x0",
        "/affinity 00000000000000001",
        "/affinity 000F",
        "/affinity 0xFF /i",
        "/affinity 0x2 /low",
        "/affinity 3 /normal /wait",
        "/affinity 3 /d .",
        "/affinity 3 /machine bogus",
        "/node 0 /affinity 0",
        "/node -0",
        "/node 000000000000",
        "/affinity 0x0000000000000001",
        "/affinity 0x00000000000000001",
    ]
    for flags in cases:
        cmd = f'start /b /wait {flags} "Probe.exe" "{sys.executable}" -I -S read.py'

        def run(shell):
            p = sp.run(
                f'"{shell}" /d /c ' + cmd,
                cwd=d,
                capture_output=True,
                timeout=6,
                creationflags=sp.CREATE_NO_WINDOW,
                env=dict(os.environ, CMDRS_BRIDGE="0"),
            )
            return p.returncode, p.stdout, p.stderr

        a, b = run(native), run(exe)
        if a != b:
            print(flags, a, b)
            failures += 1
print(f"{len(cases)} START cases, {failures} differences")
sys.exit(bool(failures))
