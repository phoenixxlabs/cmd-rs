"""Application smoke tests for the disposable, offline Windows Sandbox fixture."""

import json
import os
import shutil
import subprocess as sp
import sys
import tempfile
from pathlib import Path

if os.environ.get("CMDRS_APP_LAB") != "isolated" or Path.cwd() != Path(r"C:\App Lab"):
    raise SystemExit("Requires the disposable application lab")
root = Path.cwd()
sp.run(
    [
        "powershell.exe",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "$ErrorActionPreference='Stop'; if ([Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces().Where({$_.NetworkInterfaceType -ne 'Loopback'}).Count) {throw 'Expected offline Sandbox'}",
    ],
    check=True,
)
shells = [
    r"C:\Windows\System32\cmd.exe",
    r"C:\App Lab\Private Shell\cmd.exe",
    str(root / "Release Files" / "cmd-rs.exe"),
]
results = {}
work = Path(tempfile.mkdtemp(prefix="Build Test ", dir=root))
print(work)
os.chdir(work)


def write(name, s):
    Path(name).write_text(s, encoding="utf8")


write(
    "witness.py",
    r"""
import ctypes as c,os,sys
from ctypes import wintypes as w
k=c.WinDLL("kernel32",use_last_error=True)
k.OpenProcess.restype=w.HANDLE
h=w.HANDLE(k.OpenProcess(4096,False,os.getppid()))
size=w.DWORD(32768)
buf=c.create_unicode_buffer(size.value)
assert k.QueryFullProcessImageNameW(h,0,buf,c.byref(size))
k.CloseHandle(h)
print("PARENT",buf.value,"ARGS",sys.argv[1:])
if not os.path.samefile(buf.value,os.environ["ComSpec"]):sys.exit(77)
""",
)
write("child script.cmd", '@echo off\npython witness.py "%~1"\nexit /b %errorlevel%\n')
write(
    "node-test.js",
    r"""
const cp=require('node:child_process');
const r=cp.spawnSync(process.argv[2],{shell:true,encoding:'utf8',timeout:8000});
process.stdout.write(r.stdout||'');process.stderr.write(r.stderr||'');
process.exit(r.status??99);
""",
)
write(
    "py-test.py",
    "import subprocess,sys\nsys.exit(subprocess.call(sys.argv[1],shell=True))\n",
)
write(
    "package.json",
    json.dumps(
        dict(
            name="shell-fixture",
            version="1.2.3",
            scripts={
                "preinstall": "python witness.py preinstall",
                "install": "python witness.py install",
                "postinstall": "python witness.py postinstall",
                "build": 'python witness.py "hello world" && echo packaged>artifact.txt',
                "test": 'call "child script.cmd" "test argument"',
                "args": "python witness.py",
                "fail": "exit /b 23",
            },
        )
    ),
)
write(
    "probe.cmake",
    r"""
execute_process(COMMAND "$ENV{ComSpec}" /d /c "python witness.py cmake" RESULT_VARIABLE code)
if(NOT code EQUAL 0)
  message(FATAL_ERROR "shell failed")
endif()
""",
)
write(
    "build.ps1",
    r"""& $env:ComSpec /d /c 'python witness.py powershell'
exit $LASTEXITCODE""",
)
write(
    "return status.cmd",
    '@echo off\nstart "" /wait /b "C:\\Py\\python.exe" -c "import sys; sys.exit(%1)"\n'
    'set "rc=%errorlevel%"\necho completed=%rc%\nexit /b %rc%\n',
)
cases = []


def case(name, command, token="", code=0, **kw):
    cases.append((name, command, token, code, kw))


for client, program in [
    ("python", ["python.exe", "py-test.py"]),
    ("node", ["node.exe", "node-test.js"]),
]:
    for key, cmd, token, rc in [
        ("simple", "python witness.py ok", "['ok']", 0),
        (
            "args",
            'python witness.py "two words" "x&y" "a(b)c"',
            r"['two words', 'x&y', 'a(b)c']",
            0,
        ),
        ("batch", 'call "child script.cmd" "quoted value"', "['quoted value']", 0),
        ("pipe", "echo hello|findstr hello", "hello", 0),
        ("status", "exit /b 13", "", 13),
        ("env", "echo %LAB_VAR%", "abc xyz", 0),
        (
            "quoted",
            r'"C:\Py\python.exe" witness.py "spaced path"',
            "['spaced path']",
            0,
        ),
    ]:
        case(client + "-" + key, program + [cmd], token, rc)
case(
    "powershell",
    ["powershell.exe", "-NoProfile", "-NonInteractive", "-File", "build.ps1"],
    "['powershell']",
)
case("cmake", ["cmake.exe", "-P", "probe.cmake"], "['cmake']")
case("ctest", ["ctest.exe", "-V", "-R", "^via_python$"], "['ctest']")
case("ctest-direct", ["ctest.exe", "-V", "-R", "^direct$"], "['direct']")
for code in [0, 1, 1602, 1603, 1618, 1619, 1641, 3010]:
    case(
        f"installer-status-{code}",
        f'call "return status.cmd" {code}',
        f"completed={code}\n",
        code,
    )
case(
    "git-init",
    "git init -q && git add package.json && git -c user.name=Tester -c user.email=test@example.invalid -c commit.gpgsign=false commit -qm first && git log -1 --format=oneline",
    "first",
)
case(
    "git-archive",
    "git archive --format=zip -o sample.zip HEAD && tar -tf sample.zip",
    "package.json",
)
case(
    "git-loop",
    "for /f \"delims=\" %i in ('git rev-parse --short HEAD') do @echo commit-%i",
    "commit-",
)
case("npm-version", "call npm.cmd --version")
case("npx-version", "call npx.cmd --version")
case(
    "npm-install",
    "call npm.cmd install --offline --no-audit --no-fund --no-progress --foreground-scripts",
    "['postinstall']",
)
case("npm-ci", "call npm.cmd ci --offline --foreground-scripts", "['postinstall']")
case("npm-build", "call npm.cmd run build && type artifact.txt", "packaged")
case("npm-args", 'call npm.cmd run args -- "words here"', "['words here']")
for key, argv in [
    ("many", ["first", "two words", "last"]),
    ("operators", ["x&y", "(a)", "a|b"]),
    ("apostrophe", ["O'Brien", "I'm here"]),
    ("empty", [""]),
    ("path", ["C:\\test path\\"]),
    ("quote", ['quote"mark']),
    ("symbols", ["100%", "abc^def"]),
]:
    case(
        "npm-args-" + key,
        [
            "node.exe",
            r"C:\Node\node_modules\npm\bin\npm-cli.js",
            "run",
            "args",
            "--",
            *argv,
        ],
        repr(argv),
    )
case("npm-test", "call npm.cmd test", "['test argument']")
case("npm-fail", "call npm.cmd run fail", "", 23)
case(
    "npm-pack",
    "call npm.cmd pack --offline --dry-run --ignore-scripts",
    "shell-fixture-1.2.3.tgz",
)
case(
    "venv",
    'python -m venv "env dir" && call "env dir\\Scripts\\activate.bat" && python -c "import sys;print(sys.prefix)" && pip --version && call deactivate.bat && python witness.py restored',
    "['restored']",
)
case(
    "pip-install",
    r'"env dir\Scripts\python.exe" -m pip install --no-index --find-links=C:\Py\Lib\ensurepip\_bundled --force-reinstall setuptools',
    "Successfully installed",
)
case(
    "pip-check", r'"env dir\Scripts\python.exe" -m pip check', "No broken requirements"
)
case(
    "pip-uninstall",
    r'"env dir\Scripts\python.exe" -m pip uninstall -y setuptools',
    "Successfully uninstalled",
)


case("npm-default", "call npm.cmd run build", "['hello world']", default_shell=True)
case(
    "npm-local-install",
    "call npm.cmd install --no-save --offline --ignore-scripts --install-links ./localpkg && if exist node_modules\\.bin\\fixture-tool.cmd echo shim-created",
    "shim-created",
)
case(
    "npm-shim",
    r'call node_modules\.bin\fixture-tool.cmd "arg with spaces" "a&b"',
    r'["arg with spaces","a&b"]',
)
case(
    "npm-exec",
    r"call npm.cmd exec --offline -- fixture-tool alpha beta",
    r'["alpha","beta"]',
)
case("npx-local", "call npx.cmd --offline fixture-tool local", '["local"]')
case(
    "npm-shim-exit", r"call node_modules\.bin\fixture-tool.cmd --fail", '["--fail"]', 23
)
case(
    "npm-uninstall",
    "call npm.cmd uninstall --offline --ignore-scripts fixture-tool && if not exist node_modules\\.bin\\fixture-tool.cmd echo removed",
    "removed",
)
case("git-show", "git show HEAD:package.json | findstr shell-fixture", "shell-fixture")
case(
    "git-restore",
    "del package.json && git restore package.json && if exist package.json echo recovered",
    "recovered",
)
case(
    "git-status", "git status --short --untracked-files=no && echo complete", "complete"
)
case(
    "cmake-env",
    'cmake -E env "LAB_VAR=value with spaces" python -c "import os; print(os.environ[\'LAB_VAR\'])"',
    "value with spaces",
)
case(
    "cmake-tar",
    "cmake -E tar cf output.zip --format=zip package.json && cmake -E tar tf output.zip",
    "package.json",
)
case(
    "node-quoted-script",
    'node -e "console.log(process.argv.slice(1).join(\'|\'))" "x&y" "a b"',
    "x&y|a b",
)
case(
    "py-launch",
    'python -c "import sys;print(sys.argv[1:])" "x&y" "a b"',
    r"['x&y', 'a b']",
)
case(
    "py-system",
    [
        "python.exe",
        "-c",
        'import os,sys;sys.exit(os.system("python witness.py system"))',
    ],
    "['system']",
)

for mode, shell in zip(("native", "private", "branded"), shells):
    env = dict(
        os.environ,
        ComSpec=shell,
        LAB_VAR="abc xyz",
        GIT_CONFIG_NOSYSTEM="1",
        GIT_TERMINAL_PROMPT="0",
        npm_config_offline="true",
        npm_config_audit="false",
        npm_config_fund="false",
        npm_config_update_notifier="false",
        npm_config_script_shell=shell,
        PIP_NO_INDEX="1",
        PIP_DISABLE_PIP_VERSION_CHECK="1",
        PYTHONDONTWRITEBYTECODE="1",
    )
    path = work / mode
    path.mkdir()
    (path / "CTestTestfile.cmake").write_text(
        f'add_test(direct "{Path(shell).as_posix()}" /d /c "python witness.py direct")\n'
        'add_test(via_python "C:/Py/python.exe" py-test.py "python witness.py ctest")\n'
    )
    for f in work.iterdir():
        if f.is_file():
            shutil.copy(f, path)
    (path / "localpkg").mkdir()
    (path / "localpkg/package.json").write_text(
        json.dumps(
            dict(name="fixture-tool", version="1.0.0", bin={"fixture-tool": "run.js"})
        )
    )
    (path / "localpkg/run.js").write_text(
        "#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(2)))\n"
        "if(process.argv[2]==='--fail') process.exitCode=23\n"
    )
    for name, command, token, rc, extra in cases:
        settings = env.copy()
        if extra.get("default_shell"):
            settings.pop("npm_config_script_shell")
        if isinstance(command, str):
            command = f'"{shell}" /d /s /c "{command}"'
        try:
            p = sp.run(
                command,
                cwd=path,
                env=settings,
                capture_output=True,
                text=True,
                errors="replace",
                timeout=75,
                input="",
            )
            status, out, err = p.returncode, p.stdout, p.stderr
        except Exception as e:
            status, out, err = -1, "", str(e)
        ok = status == rc and token in out
        if name in ("npm-version", "npx-version"):
            ok = ok and out.strip().split(".")[0].isdigit()
        if name == "venv":
            ok = ok and str(path / "env dir") in out and "pip " in out
        if name in ("npm-install", "npm-ci"):
            ok = ok and all(
                ("PARENT " + shell + " ARGS ['" + hook + "']") in out
                for hook in ("preinstall", "install", "postinstall")
            )
        results[mode + "-" + name] = dict(ok=ok, status=status, out=out, err=err)
        print(
            mode,
            name,
            status,
            "OK" if ok else "FAIL " + repr(out[-180:]) + repr(err[-240:]),
            flush=True,
        )
        Path(sys.argv[1]).write_text(json.dumps(results, indent=2))
print(sum(v["ok"] for v in results.values()), "of", len(results))
sys.exit(int(not all(v["ok"] for v in results.values())))
