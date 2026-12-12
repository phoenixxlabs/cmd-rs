"""Extra offline comparisons. Run with Python on Windows, using a trusted local build."""

from functools import partial
import random
from compat_survey import add as register, main

CASES = {}
add = partial(register, cases=CASES)
for name in [
    r"missing\tool",
    r"missing\tool.cmd",
    r"missing\tool.exe",
    r".\missing\tool",
    r'"missing space\bad file"',
    r"missing\sub\tool",
    r".\one.dat\tool",
    r'".\sub dir\absent"',
    r".\absent",
    r"nonexistent-tool.exe",
    r"%SystemRoot%/System32/cmd.exe /d /c echo marker",
]:
    for prefix in ["", "call "]:
        add("parent", f"{prefix}{name}\necho status=%errorlevel%")
for switch in ["/e:on", "/e:off"]:
    for cmd in ["cd", "echo [%cd%]", "cmd.exe /d /c cd", "for %f in (.) do @echo [%~ff]"]:
        add("cwd", f"{switch} /c {cmd}", raw=True, mixed_case=True)

# Generate only bounded scripts from fixed operands and local commands.
rng = random.Random(26100)
for i in range(480):
    ext = rng.choice(["cmd", "bat"])
    a, b, c = [rng.randint(1, 127) for _ in range(3)]
    cmp = rng.choice("EQU NEQ LEQ LSS GTR GEQ".split())
    op = rng.choice(["+", "-", "*", "/", "%%", "^", "&", "|"])
    offset = rng.randint(-14, 14)
    length = rng.randint(-6, 12)
    value = "".join(rng.choices("abcdefABCDEF 123", k=20))
    lines = [
        "setlocal enableextensions enabledelayedexpansion",
        f'set "s={value}"',
        f'set /a "v=({a}{op}{b})+{c}"',
        f"if !v! {cmp} {b} (echo left [!v!]) else echo right [!v!]",
        f"echo [!s:~{offset},{length}!][!s:a=Z!]",
        f"for /l %%i in (1,1,{a % 5 + 1}) do call :sum %%i",
        "echo [!v!] & exit /b 0",
        ":sum",
        'set /a "v+=%1"',
        "exit /b 0",
    ]
    add("generated", "\n".join(lines), ext=ext)
if __name__ == "__main__":
    main(CASES)
