"""Offline transport checks for the embedded PowerShell updater. Run inside the test VM."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).parent / "console"))
import conpty


# Define test transports in the test process only. No production URL overrides.
STUB = r"""
function Invoke-RestMethod($Uri, $TimeoutSec, $MaximumRedirection) {
    if ($Uri -ceq 'https://api.github.com/repos/phoenixxlabs/cmd-rs/releases/latest') {
        if ($env:CASE -ne 'fallback') { throw 'GitHub offline' }
    } elseif ($Uri -cne 'https://cdn.phoenixxlabs.com/cmd-rs/latest.json' -or
              $MaximumRedirection -ne 0 -or $env:CASE -eq 'offline') { throw 'Unavailable' }
    return (Get-Content -Raw -LiteralPath .\meta.json | ConvertFrom-Json)
}
function Invoke-WebRequest($Uri, [switch]$UseBasicParsing, $OutFile, $TimeoutSec, $MaximumRedirection) {
    if ($Uri -ceq "https://github.com/phoenixxlabs/cmd-rs/releases/download/v0.2.6/$env:ASSET") {
        Set-Content -LiteralPath .\github-request -Value 'seen'
        [IO.File]::WriteAllText($OutFile, 'partial')
        throw 'Download interrupted'
    }
    if ($Uri -cne "https://cdn.phoenixxlabs.com/cmd-rs/0.2.6/$env:ASSET" -or $MaximumRedirection -ne 0) {
        throw 'Unexpected source'
    }
    Set-Content -LiteralPath .\cdn-request -Value 'seen'
    Copy-Item -LiteralPath $env:PAYLOAD -Destination $OutFile
}
"""


def run(root, arch, case):
    asset = f"cmd-rs-{arch}.exe"
    original = (root / "seed" / asset).read_bytes()
    payload = root / "release" / asset
    binary = payload.read_bytes()
    with tempfile.TemporaryDirectory(dir=root) as folder:
        cwd = Path(folder)
        exe = cwd / "cmd-rs.exe"
        exe.write_bytes(original)
        # Run the embedded script at top level, as the Rust host does.
        (cwd / "stub.ps1").write_text(STUB + (root / "update.ps1").read_text(encoding="utf-8-sig"))
        digest = hashlib.sha256(binary).hexdigest() if case != "corrupt" else "0" * 64
        meta = dict(tag_name="v0.2.6", draft=False, prerelease=False, assets=[
            dict(name=asset, size=len(binary), digest="sha256:" + digest)])
        (cwd / "meta.json").write_text(json.dumps(meta))
        env = dict(os.environ, ProgramFiles=folder, ProgramW6432=folder, CMDRS_UPDATE_PATH=str(exe),
                   CMDRS_UPDATE_VERSION="0.1.99", CMDRS_UPDATE_ARCH="x86_64" if arch == "x64" else "x86",
                   CMDRS_UPDATE_CHECK="1" if case == "check" else "0", CASE=case, ASSET=asset, PAYLOAD=str(payload))
        ps = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        cmd = f'"{ps}" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File stub.ps1'
        text, code, _, _ = conpty.session(cmd, ["\r" if case == "decline" else "y\r"], folder, env, end="", raw=True)
        install = case in ("cdn", "fallback")
        assert code == (1 if case in ("corrupt", "offline") else 0), (case, code, text)
        assert exe.read_bytes() == (binary if install else original), (case, text)
        assert (cwd / "github-request").exists() == (case == "fallback"), (case, text)
        assert (cwd / "cdn-request").exists() == (install or case == "corrupt"), (case, text)
        assert (cwd / "cmd-rs.exe.previous-0.1.99").exists() == install
        assert not list(cwd.glob(".cmd-rs-*"))
        print(arch, case, "OK", flush=True)


if __name__ == "__main__":
    for architecture in ("x64", "x86"):
        for scenario in ("cdn", "fallback", "check", "decline", "offline", "corrupt"):
            run(Path(sys.argv[1]).resolve(strict=True), architecture, scenario)
