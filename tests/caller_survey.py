"""Run fixed local commands through real Windows callers and record interpreter identity.
Usage: python tests/caller_survey.py [candidate.exe]. No persistent shell settings.
"""

import os
import sys
import subprocess as sp
import tempfile
import shutil
import json
from pathlib import Path
from xml.sax.saxutils import quoteattr


def main():
    exe = Path(
        sys.argv[1]
        if len(sys.argv) > 1
        else Path(__file__).resolve().parents[1] / "target/release/cmd-rs.exe"
    ).resolve(strict=True)
    failures = []
    root = Path(os.environ["SystemRoot"])
    native = root / "System32/cmd.exe"
    node = shutil.which("node.exe")
    msbuild = next(
        Path(os.environ["ProgramFiles"]).glob("Microsoft Visual Studio/*/*/MSBuild/Current/Bin/MSBuild.exe"),
        None,
    )
    with tempfile.TemporaryDirectory(prefix="cmdaudit-") as d:
        base = Path(d)
        if " " in d:
            print("Note: TEMP contains spaces, so all candidate copies have spaced paths.")
        aliases = []
        for folder in ["private", "private space"]:
            path = base / folder / "cmd.exe"
            path.parent.mkdir()
            shutil.copyfile(exe, path)
            aliases.append(path)
        variants = list(
            zip(["Windows", "named", "alias", "spaced", "alias-path"], [native, exe, *aliases, aliases[0]])
        )
        # Optional control: record the exact command line delivered by each caller.
        compiler = root / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
        if compiler.is_file():
            src = base / "args.cs"
            src.write_text(
                'using System; using System.IO; class Recorder { static int Main(){ File.WriteAllText("raw.txt",Environment.CommandLine); return 7; } }'
            )
            sp.run([str(compiler), "/nologo", "/out:recorder.exe", "args.cs"], check=True, cwd=base)
            for label, filename in [
                ("trace-name", "trace/cmd-rs.exe"),
                ("trace-space", "trace space/cmd.exe"),
                ("trace-alias", "trace/cmd.exe"),
            ]:
                copy = base / filename
                copy.parent.mkdir(exist_ok=True)
                shutil.copyfile(base / "recorder.exe", copy)
                variants.append((label, copy))
        for mode, shell in variants:
            w = base / (mode + " work")
            w.mkdir()
            command = "echo %__APPDIR__%>proof.txt & exit /b 7"
            env = os.environ.copy()
            for k in list(env):
                if k.startswith(("NPM_CONFIG_", "CMDRS_", "NODE_OPTIONS", "NODE_PATH", "MSBUILD")):
                    env.pop(k)
            env.update(
                COMSPEC=str(shell),
                TEMP=str(w),
                TMP=str(w),
                USERPROFILE=str(w),
                HOME=str(w),
                APPDATA=str(w),
                LOCALAPPDATA=str(w),
                NPM_CONFIG_OFFLINE="true",
                NPM_CONFIG_CACHE=str(w / "cache"),
                NPM_CONFIG_UPDATE_NOTIFIER="false",
                NPM_CONFIG_USERCONFIG=str(w / "empty.npmrc"),
                DOTNET_CLI_TELEMETRY_OPTOUT="1",
            )
            env["PATH"] = os.pathsep.join(
                map(
                    str,
                    ([shell.parent] if mode == "alias-path" else [])
                    + [root / "System32", root]
                    + ([Path(node).parent] if node else []),
                )
            )
            (w / "empty.npmrc").write_text("")
            (w / "proof.cmd").write_text("@echo off\necho %__APPDIR__%>proof.txt\nexit /b 7\n")
            cases = {
                "direct": [str(shell), "/d", "/s", "/c", command],
                "bare-cmd": f'"{shell}" /d /c cmd /d /c proof.cmd',
                "via-comspec": f'"{shell}" /d /s /c ""%ComSpec%" /d /c proof.cmd"',
                "python": [
                    sys.executable,
                    "-I",
                    "-c",
                    f"import subprocess;raise SystemExit(subprocess.call({command!r},shell=True))",
                ],
                "msvcrt": [
                    sys.executable,
                    "-I",
                    "-c",
                    f'import ctypes;raise SystemExit(ctypes.CDLL("msvcrt").system({command.encode()!r}))',
                ],
            }
            if node:
                quoted = 'echo %__APPDIR__%>proof.txt & echo "x & y">"space file.txt" & exit /b 7'
                (w / "quoted.js").write_text(
                    "const r=require('child_process').spawnSync("
                    + json.dumps(quoted)
                    + ",{shell:true,timeout:6000,input:''}); process.exit(r.status ?? 99)"
                )
                cases["node-quoted"] = [node, "quoted.js"]
                (w / "probe.js").write_text(
                    "const r=require('child_process').spawnSync("
                    + json.dumps(command)
                    + ",{shell:true,timeout:6000,input:''}); process.exit(r.status ?? 99)"
                )
                cases["node"] = [node, "probe.js"]
                npm = Path(node).parent / "node_modules/npm/bin/npm-cli.js"
                if npm.is_file():
                    (w / "package.json").write_text(
                        json.dumps(
                            {
                                "name": "local-shell-test",
                                "version": "1.0.0",
                                "scripts": {"probe": command, "quoted": quoted},
                            }
                        )
                    )
                    cases["npm"] = [node, str(npm), "--offline", "--silent", "run", "probe"]
                    cases["npm-quoted"] = [node, str(npm), "--offline", "--silent", "run", "quoted"]
            if msbuild:
                (w / "test.proj").write_text(
                    '<Project xmlns="http://schemas.microsoft.com/developer/msbuild/2003"><Target Name="Test"><Exec Command='
                    + quoteattr(command)
                    + ' IgnoreExitCode="true"><Output TaskParameter="ExitCode" PropertyName="Observed" /></Exec><WriteLinesToFile File="code.txt" Lines="$(Observed)" Overwrite="true"/></Target></Project>'
                )
                cases["msbuild"] = [str(msbuild), "test.proj", "/t:Test", "/nologo", "/v:q", "/nr:false"]
                amd = msbuild.parent / "amd64/MSBuild.exe"
                if amd.is_file():
                    cases["msbuild64"] = [str(amd), *cases["msbuild"][1:]]
            marker = w / "proof.txt"
            for name, args in cases.items():
                marker.unlink(missing_ok=True)
                (w / "space file.txt").unlink(missing_ok=True)
                (w / "code.txt").unlink(missing_ok=True)
                (w / "raw.txt").unlink(missing_ok=True)
                if mode.startswith("trace") and name not in ["python", "msvcrt", "node", "npm"]:
                    continue
                try:
                    result = sp.run(args, cwd=w, env=env, input=b"", capture_output=True, timeout=15)
                    if mode.startswith("trace"):
                        recorder = w / "raw.txt"
                        print(
                            mode,
                            name,
                            repr(recorder.read_text(encoding="utf-8")) if recorder.exists() else "no record",
                            flush=True,
                        )
                        continue
                    code = result.returncode
                    if name.startswith("msbuild") and (w / "code.txt").is_file():
                        code = (w / "code.txt").read_text(encoding="utf-8-sig").strip()
                    proof = (
                        marker.read_bytes().strip().decode("ascii", "replace").rstrip("\\")
                        if marker.is_file()
                        else ""
                    )
                    source = (
                        "missing"
                        if not proof
                        else "Windows"
                        if proof.lower() == str(native.parent).lower()
                        else "candidate"
                        if proof.lower() == str(shell.parent).lower()
                        else repr(proof)
                    )
                    if name.endswith("-quoted"):
                        output = w / "space file.txt"
                        if not output.exists() or output.read_bytes().strip() != b'"x & y"':
                            failures.append((mode, name, "quoted redirection"))
                    if str(code) != "7" or source == "missing":
                        failures.append((mode, name, "status or marker"))
                    if (
                        mode != "Windows"
                        and not name.startswith("msbuild")
                        and (name != "bare-cmd" or mode == "alias-path")
                        and source != "candidate"
                    ):
                        failures.append((mode, name, "wrong interpreter"))
                    print(mode, name, code, source, flush=True)
                    if source == "missing" and result.stderr:
                        print("  stderr", repr(result.stderr[:160]))
                except sp.TimeoutExpired:
                    print(mode, name, "timeout", flush=True)
                    failures.append((mode, name, "timeout"))
    if failures:
        raise SystemExit(str(failures))


if __name__ == "__main__":
    main()
