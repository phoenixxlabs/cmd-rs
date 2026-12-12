"""Additional isolated Windows syntax and file operation probes."""

from functools import partial
from compat_survey import add as register, main

CASES = {}
add = partial(register, cases=CASES)
for pat in [
    "*.bak",
    "*.dat.bak",
    "*.???",
    "*.d??",
    "*.",
    "*",
    "a*",
    "??-*",
    "file-*.*",
    "prefix*.*",
    "*-copy.*",
    "*_old.bak",
    "x*.?",
    "a?c.*",
    "????.tmp",
    "?.*",
    "????.*",
    "???.???",
    "???",
    "*.??",
    "copy.*",
    "x?.???",
    "x*.bak",
    "??x.*",
    "???x.*",
    "a*b.*",
    "*.part.txt",
    "*.new.*",
    "??.bak",
    "new-*.txt",
    "a*.*",
    "x*.*",
    "b*.???",
]:
    for name in ["one.dat", "long.name.dat", "without", "a.b.c.txt"]:
        add("mask", f'echo hello>"{name}"\nren "{name}" "{pat}"\necho code=%errorlevel%')
for cmd in ["copy /y", "copy /b /y", "copy /a /y", "move /y", "ren"]:
    for src, dst in [
        ("one.dat", "out.dat"),
        ("one.dat", '"sub dir"'),
        ("one.dat", '"sub dir\\"'),
        ("one.dat", '"sub dir\\new file.dat"'),
        ("one.dat", "*.bak"),
        ("one.dat", "other.*"),
        ("one.dat", '"sub dir\\*.bak"'),
        ("one.dat", "one.dat"),
        ("one.dat", '".\\one.dat"'),
        ("missing.*", "out.dat"),
        ("*.dat", '"sub dir"'),
        ("*.dat", '"sub dir\\*.bak"'),
        ("o*.dat", "output.txt"),
        ("one.dat", "missing\\out.txt"),
        ('"sub dir\\tool.cmd"', "*.bak"),
    ]:
        add("transfer", f"{cmd} {src} {dst}\necho code=%errorlevel%")
for opts in [
    "/a",
    "/a-d",
    "/a:d",
    "/a:-d",
    "/a:h",
    "/a:-h",
    "/a:r",
    "/o",
    "/o:-s",
    "/o:ge",
    "/o:-g-n",
    "/o:n-e",
    "/o:s-n",
    "/t:w",
    "/w",
    "/d",
    "/l",
    "/x",
    "/q",
    "/-n",
    "/s /ad",
    "/s /a-d",
    "/s /a:-h",
    "/s /l",
    "/s /o:n",
]:
    for spec in ["*.*", "*.dat", '"sub dir"', '"sub dir\\*"', "missing.*"]:
        add("listing", f"dir /b {opts} {spec}\necho level=%errorlevel%")
for name in ["sample", "sample.cmd", "sample.bat", '"sample"', '"sample.cmd"', "sample.exe", "sample.CmD"]:
    for ext in [
        ".CMD;.BAT",
        ".BAT;.CMD",
        ".EXE;.CMD",
        ".EXE;.BAT",
        ".EXE",
        ".cmd;.bat",
        ";.CMD;.BAT",
        ".CMD; .BAT",
    ]:
        add(
            "pathext",
            f'>sample.cmd echo @echo CMD\n>sample.bat echo @echo BAT\nset "PATHEXT={ext}"\ncall {name}\necho status=%errorlevel%',
        )
for token in ["foo", "foo.cmd", '"foo.cmd"', '".\\foo.cmd"', '"sub dir\\foo.cmd"', "foo.bat"]:
    for path in [
        "%CD%\\sub dir;%PATH%",
        '"%CD%\\sub dir";%PATH%',
        ".\\sub dir;%PATH%",
        "sub dir;%PATH%",
        ";sub dir;",
        "%PATH%;sub dir",
    ]:
        add(
            "findcmd",
            f'>"sub dir\\foo.cmd" echo @echo FOUND\nset "PATH={path}"\ncall {token} p\necho status=%errorlevel%',
        )
for early in ["goto :eof", "exit /b 4", "exit /b", "cmd /d /c exit 6", "call :second"]:
    for branch in [
        "call :one",
        "(call :one)",
        "call :one && echo ok || echo bad",
        "if 1==1 call :one",
        "for %%a in (1 2) do call :one %%a",
    ]:
        add(
            "nested",
            f"{branch}\necho back=%errorlevel%\nexit /b\n:one\necho one-%1\n{early}\n:second\necho two\nexit /b 7",
        )
for arg in [
    "a",
    '"a b"',
    '""',
    "a=b,c;d",
    "one^&two",
    '"one&two"',
    '"a!b"',
    '"a^b"',
    "x:y",
    '"a(b)"',
    '"one"two',
    '"abc\\"',
    '"C:\\Program Files\\"',
]:
    for verb in ["call :s", "call child.cmd", 'call "sub dir\\tool.cmd"']:
        add(
            "quoted",
            f'{verb} {arg} tail\necho back\nexit /b\n:s\necho "[%1][%2][%3][%~1]"\necho "%*"\nexit /b',
        )
for value in ["first", '"quoted"', "x y", "a^b", "a!b", "a!b!", "x(y)", "%AUDIT%", "a=b", "1,2;3"]:
    for form in [
        "echo !v!",
        'echo "!v!"',
        "call echo %%v%%",
        "echo [%v%]",
        "(echo !v!)",
        "echo !v! | findstr .",
    ]:
        add("quotes", f'set "v={value}"\nsetlocal enabledelayedexpansion\n{form}')
for cmd in [
    "echo one",
    "echo first ^& echo second",
    "echo hi ^| findstr hi",
    "type one.dat",
    "type missing.dat 2^>nul",
    "echo one ^& exit /b 2",
]:
    for opts in ["delims=", "tokens=1,*", "skip=1 delims=", "tokens=2", "tokens=*"]:
        add("readcmd", f"for /f \"{opts}\" %%i in ('{cmd}') do echo [%%i] [%%j]\necho rc=%errorlevel%")
for name in ["x", "X", "123", "1", "a b", "a=b", "a.b", "a-b", "foo[1]", "var:1", "a!b"]:
    add(
        "assignment", f'set "{name}=hello"\necho [%{name}%]\nsetlocal enabledelayedexpansion\necho [!{name}!]'
    )


for pattern in [
    "*.bak",
    "*.tmp.*",
    "*_old.*",
    "*b.*",
    "*b*.txt",
    "*B*.txt",
    "*x?",
    "*.??x",
    "*?.txt",
    "*??.*",
    "*.*.old",
    "*.*.*",
    "???.old",
    "old.*",
    "???_*.*",
    "ab*.txt",
    "x.*.*",
    "*1*.txt",
    "file*.??",
    "x*1*",
    "*a*",
    "*ab*",
    "*.*x",
    "*??.dat",
    "a*b.*",
    "??.??.???",
]:
    for filename in ["aa.b.c.txt", "ab1b2.dat", "abc.txt", "ababa.txt", "plain"]:
        add("repeat", f'echo marker>"{filename}"\nren "{filename}" "{pattern}"')
for pattern in ["*.bak", "new.*", "*_old.*", "???.???", "?.*", "*.new.*", "a*b.*"]:
    for filename in ["long.name.dat", "abc.txt", "plain"]:
        add("copymask", f'echo marker>"{filename}"\ncopy /y "{filename}" "sub dir\\{pattern}"')
for suffixes in [
    ".EXE;;.CMD",
    ";;.CMD",
    ".EXE;.CMD;",
    ".EXE; .CMD",
    ".EXE;CMD",
    ".EXE;.cmd;.bat",
    ".COM;.EXE;;.BAT;.CMD",
    ";.CMD",
    ".EXE;.BAT;;.CMD",
]:
    add("extlist", f'set "PATHEXT={suffixes}"\ncall child one\necho level=%errorlevel%')
for src in ["missing.dat", "missing*.dat", "missing\\*.dat", '"sub dir\\missing.*"', "one.dat", "*.dat"]:
    for dst in ["out.txt", "*.txt", '"sub dir"', "missing\\new.txt"]:
        add("moveto", f"move /y {src} {dst}\necho status=%errorlevel%")
for x in ['"one"two', '"a"b"c"', 'ab"c"', '"a""b"', '""', '""foo""', '"a b"', '"one"="two"']:
    add("strip", f"call :x {x}\nexit /b\n:x\necho [%~1] [%~2]")
for var in [
    "notset:~1",
    "notset:x=y",
    "notset:1",
    "foo:abc",
    "foo:1",
    "foo:~1",
    "foo:~0,2",
    "foo:~1,1",
    "foo:notfound=y",
    "notset:",
    "notset",
]:
    add("undefined", f"set foo=hello\nsetlocal enabledelayedexpansion\necho [{var}] [%{var}%] [!{var}!]")

for prefix in ["move /y", "move /-y", "move", "move /y /-y"]:
    for src in ["*.dat", "o*.dat", "one.dat", "*.notfound"]:
        for target in ["existing.txt", "new.txt", '"sub dir"', "missing\\newfile", "existing.*"]:
            add(
                "preserve",
                f"echo keep>existing.txt\n{prefix} {src} {target}\necho status=%errorlevel%",
                data=b"n\r\n",
            )
for name in ["absent", "foo"]:
    for op in ["~0,2", "~1", "~abc", "a=b", "bad", "0", "1", "~+2", "b=", "*b=x", ""]:
        for sig in ["%", "!"]:
            ref = sig + name + ":" + op + sig
            add(
                "reparse",
                f"set foo=abc\nsetlocal enabledelayedexpansion\necho [{ref}]\necho [{ref}][{sig}foo{sig}]",
            )
for data in [
    "!foo!",
    "!!foo!",
    "!!foo!!",
    "!!!foo!!!",
    "!foo!!foo!",
    "!!",
    "a!b!c",
    "a!!b",
    "a!!!b",
    "a!foo!!",
    "a!!foo!",
    "a!!foo!!foo!",
    "!!notset!!foo!",
]:
    add("bang", f"set foo=123\nsetlocal enabledelayedexpansion\necho [{data}]")
for ext in ["cmd", "bat"]:
    for stmt in [
        "echo %%x%%",
        'echo "%%x%%"',
        "call echo %%x%%",
        'set "v=%%x%%"',
        "echo %%x%% ^>nul",
        "echo %%x%% %%x%%",
    ]:
        add(
            "recall",
            f'set "x=a!foo!b"\nset foo=hi\nsetlocal enabledelayedexpansion\ncall {stmt}\necho [!v!]',
            ext=ext,
        )

for op in ["move", "copy"]:
    for args in [
        "/y /y one.dat existing.txt",
        "/-y /-y one.dat existing.txt",
        "/-y /y one.dat existing.txt",
        "one.dat /y existing.txt",
        "one.dat existing.txt /-y",
        "one.dat existing.txt /y",
        "one.dat /-y existing.txt",
        "/y one.dat existing.txt /y",
        "/y one.dat existing.txt /-y",
        "/y one.dat two.dat extra.txt",
        "/y one.dat",
        "/y *.dat",
        "/y o*.dat existing.txt",
        "/-y o*.dat existing.txt",
        "/-y o*.dat new.txt",
        "/y *.dat out.dat",
        "/y *.dat one.dat",
    ]:
        for answer in [b"y\r\n", b"n\r\n"]:
            add("switches", f"echo keep>existing.txt\n{op} {args}\necho status=%errorlevel%", data=answer)

for flag in ["/yes", "/y-", "/y/y", "/q", "/-", "/-yes", "/Z", "/b", "/y /q", "/y /y", "/y", "/y,"]:
    add("flags", f"move {flag} one.dat out.dat")

# CMD may change to the Windows directory. Only query process state here.
for tail in ["/c cd", "/u /c cd", "/e:off /c cd", "/q /c cd", "/c echo %errorlevel%", "/c echo %cd%"]:
    add("startupdir", tail, raw=True, extended=True)

for name in ["汉字", "aé", "あ", "😀"]:
    for cmd in ["cd {0}", "set {0}=hello&&set {0}", "exit {0}", "md {0}&&cd {0}&&cd"]:
        add("wide", "/u /c " + cmd.format(name), raw=True)

for setup in ["", 'pushd "sub dir"\n', 'pushd "sub dir"\npushd ..\n']:
    for cmd in [
        "pushd",
        "popd",
        "popd extra",
        "popd /x",
        "pushd .",
        "pushd ..",
        "pushd missing",
        'pushd ""',
        'pushd "sub dir"',
        "pushd sub dir",
        "pushd /d .",
        "pushd /x",
        "pushd one.dat",
        "popd extra /x",
        "popd /",
        'popd "/x"',
        'pushd "./sub dir"',
        "pushd ./sub dir",
        "pushd . /x",
        "pushd .\\",
        "pushd .a/b",
        "pushd . extra",
        'pushd "sub dir" extra',
        "cd /d .",
        "cd .",
        "cd missing",
        "cd one.dat",
        "cd sub dir",
        'cd ""',
        'cd "sub dir"',
    ]:
        for ext in ["enableextensions", "disableextensions"]:
            add(
                "stack",
                f"setlocal {ext}\n{setup}cmd /d /c exit 7\n{cmd}\necho level=%errorlevel%\ncd\npushd\npopd\ncd",
            )

for cmd in [
    "copy /-y one.dat two.dat",
    "move /-y one.dat two.dat",
    "del /p one.dat",
    "del /q /p one.dat",
    'rd /s "sub dir"',
    'del "sub dir\\*.*"',
]:
    for reply in [b"y", b"NO", b"All", b" yes", b"?", b"", b"yes please", b"no thanks"]:
        add("confirmation", cmd, data=reply + b"\r\nn\r\n")
    add("confirmation", cmd, data=b"")

for replies in [b"y\r\ny", b"n\r\ny", b"y\r\nn", b"n\r\nn"]:
    for suffix in ["", " && echo success || echo failure", "\necho status=%errorlevel%"]:
        add("confirmation", 'md extra\nrd /s "sub dir" extra' + suffix, data=replies + b"\r\n")

if __name__ == "__main__":
    main(CASES)
