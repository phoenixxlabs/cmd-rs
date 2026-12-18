"""Exercise install.cmd under a private LOCALAPPDATA in a disposable directory."""

from pathlib import Path
from contextlib import nullcontext
import os
import shutil
import subprocess
import sys
import tempfile


def trial(shell, release, installer, case):
    with tempfile.TemporaryDirectory(prefix="upgrade & test! ") as tmp:
        root = Path(tmp)
        app = root / "local & data!"
        dst = app / "Programs/cmd-rs/cmd-rs.exe"
        src = root / "target/release/cmd-rs.exe"
        src.parent.mkdir(parents=True)
        dst.parent.mkdir(parents=True)
        old = b"original bytes"
        if case != "fresh":
            dst.write_bytes(old)
        if case == "empty":
            src.touch()
        elif case != "missing":
            shutil.copyfile(release, src)
        script = installer.read_text(encoding="ascii")
        if case in ("rollback", "recovery"):
            # Remove only the staged file after the old executable has moved.
            marker = "\n:publish\n"
            assert script.count(marker) == 1
            script = script.replace(marker, marker + 'del "%WORK%\\new.exe"\n')
            if case == "recovery":
                # Model an unavailable restore path without losing the backup.
                restore = 'move /y "%WORK%\\previous.exe" "%DST%\\cmd-rs.exe"'
                assert script.count(restore) == 1
                script = script.replace(restore, 'move /y "%WORK%\\previous.exe" "%WORK%\\absent\\file"')
        if case == "corrupt":
            marker = '"%SystemRoot%\\System32\\fc.exe"'
            assert script.count(marker) == 1
            script = script.replace(marker, 'echo mismatch>>"%WORK%\\new.exe"\n' + marker)
        (root / "install.cmd").write_text(script, encoding="ascii")
        env = dict(os.environ, LOCALAPPDATA=str(app), ComSpec=str(shell), CMDRS_BRIDGE="0")
        env.pop("NODEFAULTCURRENTDIRECTORYINEXEPATH", None)  # some hosts set this, and install.cmd is a bare name
        with dst.open("rb") if case == "locked" else nullcontext():
            proc = subprocess.run([shell, "/d", "/c", "install.cmd"], cwd=root, env=env,
                                  capture_output=True, stdin=subprocess.DEVNULL, timeout=15)
        success = case in ("fresh", "upgrade")
        assert proc.returncode == (0 if success else 1), (case, proc)
        if case == "recovery":
            backup, = dst.parent.glob(".upgrade-*/previous.exe")
            assert backup.read_bytes() == old and not dst.exists(), (case, proc)
            assert str(backup).encode("oem") in proc.stderr, (case, proc)
        else:
            assert dst.read_bytes() == (release.read_bytes() if success else old), (case, proc)
            assert list(dst.parent.iterdir()) == [dst], (case, proc)
        print(shell, case, "OK", flush=True)


if __name__ == "__main__":
    installer, release, *shells = map(Path, sys.argv[1:])
    assert shells
    for shell in shells:
        for case in ("fresh", "upgrade", "missing", "empty", "corrupt", "locked", "rollback", "recovery"):
            trial(shell, release, installer, case)
