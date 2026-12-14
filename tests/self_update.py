"""Offline release tests. Supply a fixture directory with seed, release and GitHub CLI/gh.exe."""
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).parent / "console"))
import conpty


def run(root, arch, scenario):
    name = f"cmd-rs-{arch}.exe"
    previous = (root / "seed" / name).read_bytes()
    release = (root / "release" / name).read_bytes()
    with tempfile.TemporaryDirectory(prefix="cmd & update! ", dir=root) as tmp:
        wd = Path(tmp)
        env = dict(os.environ, ProgramW6432=str(root), ProgramFiles=str(root),
                   RELEASE_FIXTURE=tmp, CMDRS_BRIDGE="1")
        exe = wd / {"strict": "cmd.exe", "portable": name}.get(scenario, "cmd-rs.exe")
        exe.write_bytes(previous)
        if scenario == "wrong-arch":
            other = "x86" if arch == "x64" else "x64"
            release = (root / "release" / f"cmd-rs-{other}.exe").read_bytes()
        if scenario == "old-image":
            release = previous
        if scenario == "rollback":
            release = (root / "probe.exe").read_bytes()
        if scenario != "failed-download":
            (wd / "asset").write_bytes(release)
        digest = hashlib.sha256(release).hexdigest()
        tag = {"same": "v0.1.99", "older": "v0.1.0", "invalid": "v0.2.6/other"}.get(scenario, "v0.2.6")
        asset = dict(name=name, size=len(release), digest="sha256:" + digest)
        if scenario == "corrupt":
            asset["digest"] = "sha256:" + "0" * 64
        if scenario == "no-digest":
            del asset["digest"]
        if scenario == "wrong-size":
            asset["size"] += 1
        metadata = dict(tag_name=tag, prerelease=scenario == "preview",
                        assets=[] if scenario == "missing" else [asset])
        (wd / "release.json").write_text(json.dumps(metadata))
        backup = wd / (exe.name + ".previous-0.1.99")
        if scenario == "backup":
            backup.write_bytes(b"keep")
        if scenario == "busy":
            (wd / (exe.name + ".update-lock")).write_bytes(b"busy")
        args = ["/d", "/c", "update self"]
        if scenario == "check":
            args[-1] += " --check"
        if scenario == "strict":
            env["CMDRS_BRIDGE"] = "0"
            args = ["--self-update"]
        if scenario == "running":
            args[-1] += " && echo SESSION-ALIVE"
        if scenario in ("redirected", "check"):
            proc = sp.run([exe, *args], cwd=wd, env=env, input=b"yes\r\n", capture_output=True, timeout=45)
        else:
            reply = {"decline": "n", "default": "", "unexpected": "later", "strict": "YES"}.get(scenario, "y")
            line = f'"{exe}" ' + " ".join(args)
            text, status, _, _ = conpty.session(line, [reply + "\r"], str(wd), env, end="", raw=True)
            proc = sp.CompletedProcess(args, status, text.encode(), text.encode())
            if scenario in ("decline", "default", "unexpected", "running", "strict"):
                assert "Install cmd-rs 0.2.6 now?" in text, (scenario, text)
        skipped = scenario in ("decline", "default", "unexpected", "redirected")
        installs = scenario in ("running", "strict", "portable")
        good = installs or skipped or scenario in ("check", "same", "older")
        assert proc.returncode == (0 if good else 1), (scenario, proc)
        assert exe.read_bytes() == (release if installs else previous), (scenario, proc)
        if installs or scenario == "rollback":
            assert backup.read_bytes() == previous
        if installs:
            assert sp.check_output([exe, "--cmd-rs-version"], cwd=wd, env=env).startswith(b"cmd-rs 0.2.6 ")
        elif scenario == "rollback":
            assert b"Restored cmd-rs" in proc.stderr
        elif scenario == "backup":
            assert backup.read_bytes() == b"keep"
        else:
            assert not backup.exists()
        if scenario == "running":
            assert b"SESSION-ALIVE" in proc.stdout
        if scenario == "rollback":
            assert (wd / "attempted").is_file()
        if skipped or scenario in ("check", "same", "older", "invalid", "preview", "missing", "no-digest", "busy"):
            assert not (wd / "requested").exists()
        if scenario != "busy":
            assert not (wd / (exe.name + ".update-lock")).exists()
        assert not list(wd.glob(".cmd-rs-*"))
        print(arch, scenario, "OK", flush=True)


if __name__ == "__main__":
    directory = Path(sys.argv[1]).resolve(strict=True)
    assert (directory / "GitHub CLI/gh.exe").is_file()
    for bitness in ("x64", "x86"):
        for test in ("running", "strict", "check", "decline", "default", "unexpected", "redirected", "same", "older", "invalid", "preview",
                     "missing", "no-digest", "corrupt", "wrong-size", "failed-download",
                     "wrong-arch", "old-image", "backup", "busy", "portable", "rollback"):
            run(directory, bitness, test)
