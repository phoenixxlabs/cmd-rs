"""Update a running per-user cmd-rs copy in a private temporary folder."""
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import time


def exercise(installer, old, release, shell):
    with tempfile.TemporaryDirectory(prefix="active & old! ") as tmp:
        root = Path(tmp)
        app = root / "profile"
        exe = app / "Programs/cmd-rs/cmd-rs.exe"
        src = root / "target/release/cmd-rs.exe"
        src.parent.mkdir(parents=True)
        exe.parent.mkdir(parents=True)
        assert old.read_bytes() != release.read_bytes()
        shutil.copyfile(old, exe)
        shutil.copyfile(release, src)
        shutil.copyfile(installer, root / "install.cmd")
        env = dict(os.environ, LOCALAPPDATA=str(app), CMDRS_BRIDGE="0", ComSpec=str(shell))
        env.pop("NODEFAULTCURRENTDIRECTORYINEXEPATH", None)  # some hosts set this, and install.cmd is a bare name
        (root / "wait.cmd").write_bytes(
            b"@echo off\r\necho waiting>ready.txt\r\nset /p answer=\r\necho [%answer%]\r\nexit /b 23\r\n"
        )
        current = sp.Popen([exe, "/d", "/c", "wait.cmd"], cwd=root, env=env,
                           stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE)
        try:
            deadline = time.monotonic() + 10
            while not (root / "ready.txt").exists():
                if current.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("original shell did not become ready")
                time.sleep(0.05)
            p = sp.run([shell, "/d", "/c", "install.cmd"], env=env, cwd=root, timeout=20,
                       input=b"", capture_output=True)
            assert p.returncode == 0 and exe.read_bytes() == release.read_bytes(), p
            assert current.poll() is None
            new = sp.run([exe, "/d", "/c", "exit", "37"], cwd=root, env=env,
                         capture_output=True, input=b"", timeout=10)
            assert new.returncode == 37, new
            stdout, stderr = current.communicate(b"still here\r\n", timeout=10)
            assert current.returncode == 23 and b"[still here]" in stdout and not stderr, (stdout, stderr)
            # A failed restore in a different upgrade must survive this cleanup.
            recovery = exe.parent / ".upgrade-12-34" / "previous.exe"
            recovery.parent.mkdir()
            recovery.write_bytes(b"recovery")
            other = root / "other"
            other.mkdir()
            unrelated = other / "cmd-rs.retired.exe"
            unrelated.write_bytes(b"unrelated")
            junction = exe.parent / ".upgrade-56-78"
            sp.run([str(Path(os.environ["SystemRoot"]) / "System32/cmd.exe"),
                    "/d", "/c", "mklink", "/j", junction, other], cwd=root,
                   check=True, capture_output=True, timeout=10)
            again = sp.run([shell, "/d", "/c", "install.cmd"], env=env, cwd=root, timeout=20,
                           input=b"", capture_output=True)
            assert again.returncode == 0 and exe.read_bytes() == release.read_bytes(), again
            assert recovery.read_bytes() == b"recovery"
            assert unrelated.read_bytes() == b"unrelated" and junction.is_dir()
            junction.rmdir()
            leftovers = [f for f in exe.parent.rglob("*") if f not in (exe, recovery, recovery.parent)]
            assert not leftovers, (leftovers, again)
            print(shell, "old=23 new=37 retired=clean recovery=preserved junction=preserved", flush=True)
        finally:
            if current.poll() is None:
                current.kill()
                current.wait()


if __name__ == "__main__":
    script, previous, candidate, *hosts = map(Path, sys.argv[1:])
    assert hosts
    for host in hosts:
        exercise(script, previous, candidate, host)
