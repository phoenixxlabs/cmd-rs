"""Legacy batch regression cases using isolated Windows and candidate runs."""

from functools import partial
from compat_survey import add as register, main

CASES = {}
add = partial(register, cases=CASES)
for jump in [
    "goto absent 2>nul",
    "goto absent & echo continued",
    "goto absent && echo unexpected",
    "goto absent || echo fallback",
    "goto absent 2>nul || echo fallback & echo run",
    "goto absent 2>nul || title test & cmd /d /c exit 9",
    "(goto absent 2>nul & echo inside) & echo after",
    "goto absent 2>err.txt & echo after & type err.txt",
    "goto absent || echo !errorlevel!",
    "goto absent 2>nul && echo yes || echo no & echo last",
    "goto absent & exit /b 17",
    "goto :eof & echo unexpected",
    "goto target & echo unexpected",
    "goto target || echo unexpected",
    "endlocal & goto #_undefined_# 2>nul || title %COMSPEC% & echo launched",
]:
    add("jump", f"setlocal enabledelayedexpansion\ncmd /d /c exit 6\n{jump}\necho unexpected\n:target\necho target")

for tail in [
    "goto absent 2>nul & set jumpvar",
    "goto absent 2>nul & echo %jumpvar% & set jumpvar",
    "setlocal\nset jumpvar=inner\ngoto absent 2>nul & set jumpvar",
    "cd /d C:\\\ngoto absent 2>nul & cd",
    "call :nested\nset jumpvar\nexit /b\n:nested\nsetlocal\nset jumpvar=nest\ngoto absent 2>nul & set jumpvar",
    "goto absent 2>nul || goto target\necho unexpected\n:target\necho target",
    "goto absent 2>nul || call :target\nexit /b\n:target\necho target",
]:
    add("jump", f"set jumpvar=outer\nsetlocal\nset jumpvar=local\n{tail}\necho unexpected")

for ext in ["bat", "cmd"]:
    for arg in [
        "",
        " /0",
        " /1",
        " /2",
        " /8",
        " /9",
        " /10",
        " /01",
        " /02",
        " /-1",
        " /+2",
        " /",
        " /a",
        " /1 extra",
        " /2 /3",
        " abc",
        " /1,",
        " /1;",
        " /1=",
        " /1a",
        " /10x",
        " /00",
        " /08",
        "/2",
        " / 2",
        " /A 2",
    ]:
        for scope in ["", "setlocal disableextensions\n"]:
            add(
                "shift",
                scope + f"cmd /d /c exit 7\nshift{arg}\necho [%0][%1][%2][%3][%7][%8][%9][%*] [%errorlevel%]",
                args='A "B C" D E F G H I J K L',
                ext=ext,
            )
    for opts in [
        "",
        "enableextensions",
        "disableextensions",
        "enabledelayedexpansion",
        "bad",
        "bad enabledelayedexpansion",
        "enabledelayedexpansion bad",
        "enableextensions,enabledelayedexpansion",
        "enableextensions;enabledelayedexpansion",
        "enableextensions=enabledelayedexpansion",
        "enableextensions disableextensions",
        "disableextensions enableextensions",
        "enabledelayedexpansion disabledelayedexpansion",
        "enableextensions /?",
        '"enableextensions"',
    ]:
        add(
            "scope",
            f"set v=old\ncmd /d /c exit 7\nsetlocal {opts}\necho [%errorlevel%] [!v!]\nset v=new\nendlocal\necho [%v%] [%errorlevel%] [!v!]",
            ext=ext,
        )
    for cmd in [
        "echo hello",
        "rem hi",
        "cd .",
        "cd missing",
        "set v=hi",
        "set v=",
        "set nonexisting",
        "set /a x=1",
        "set /a x=1/0",
        "path",
        "path .",
        "verify",
        "verify bad",
        "prompt hello",
        "ver",
        "shift",
        "shift /9",
        "call",
        "call ",
        "call echo hi",
        "call rem",
        "if 1==1 echo 1",
        "if 1==2 echo 2",
        "for %%I in (one two) do echo %%I",
        "exit /b",
        "goto :eof",
        "call child.cmd",
        "call :child",
        "copy one.dat dest.dat",
        "type one.dat",
        "type missing.dat",
        "dir /b *.dat",
        "md box",
        "rd missing",
        "del missing.dat",
        "ren one.dat foo.dat",
        "move /y one.dat foo.dat",
    ]:
        add(
            "status",
            f"cmd /d /c exit 7\n{cmd}\necho result=%errorlevel%\nexit /b\n:child\nexit /b 17",
            ext=ext,
        )
for sep in [
    " ",
    "\t",
    ",",
    ";",
    "=",
    ":",
    "+",
    "-",
    ".",
    "/",
    "@",
    "!",
    "#",
    "$",
    "[",
    "]",
    "(",
    ")",
    "~",
    "?",
    "_",
]:
    for verb in ["goto", "call"]:
        for target, actual in [
            ("abc", "abc" + sep + "def"),
            ("abc" + sep + "def", "abc"),
            ("abc" + sep + "def", "abc" + sep + "def"),
        ]:
            add(
                "label",
                f"{verb} :{target} x y\necho back=%errorlevel%\nexit /b\n:{actual}\necho hit [%0] [%1][%2][%*]\nexit /b 13",
            )
for leader in [
    ":",
    "::",
    ":::",
    " :",
    "  : ",
    ": ",
    ":\t",
    "@:",
    "@ :",
    ";:",
    ",:",
    "=:",
    ":,",
    ":;",
    ":=",
    " : :",
    " :@",
    "( :",
]:
    for verb in ["goto", "call"]:
        add("leader", f"{verb} :lab\necho returned\nexit /b\n{leader}lab\necho found\nexit /b 11")
for args in [
    "a b c",
    "a,b;c=d",
    "a,,b",
    "a;=b",
    "a\tb",
    '"a b" c',
    '"" a',
    'a"b c"d e',
    '"ab""cd" e',
    "==a,b c",
    ";a=b;c",
    " , a b",
    '"a,b;c=d" xyz',
    "a+b c",
    "one/2 three",
    "abc.def",
    "a:b c",
    "a^ b c",
]:
    for invoke in ["call :label ", "call child.cmd ", ""]:
        body = "echo [%0][%1][%2][%3][%4][%*]\nshift /1\necho [%1][%2][%3][%*]"
        add(
            "arg", f"{invoke}{args}\nexit /b\n:label\n{body}" if invoke else body, args="" if invoke else args
        )
for lead in [
    "x",
    "xy",
    "ab ",
    "0",
    "!",
    "#",
    "=",
    "@@",
    "@@ ",
    " @ ",
    "!!",
    "+",
    "-",
    "\t@",
    "(",
    ")",
    "..",
    "rem ",
    "echo ",
    "! ",
    "a ",
    "aa ",
    "  x ",
    " a",
    "  ab",
    "  @@",
    "(( ",
    ": ",
    ":,",
    ":",
    "@:",
    ":@",
    ";;@ ",
]:
    add("prefix", f"goto :done\n{lead}:done\necho found\nexit /b 5")
for ext in ["cmd", "bat"]:
    for form in [
        "set v=",
        'set "v="',
        "set nothing=",
        'set "nothing="',
        "set v=a",
        "set v",
        "set nothing",
        "call set nothing=",
    ]:
        for suffix in ["", " && echo yes || echo no", " || echo no", " && echo yes"]:
            add("unset", f"set v=abc\ncmd /d /c exit 7\n{form}{suffix}\necho [%errorlevel%]", ext=ext)
for opts in [" ,/2", " ;/1", " =/1", " =", " ,", " ;", "  ", " a/2", " 1", " /8a", " /9x", " /0 /9", " / 2"]:
    add("shiftarg", f"shift{opts}\necho [%0][%1][%2][%3]", args="a b c d e f g h i j")
for ext in ["cmd", "bat"]:
    for form in [
        "call :sub",
        "call :sub a b",
        "call :sub,abc",
        "call :sub;abc",
        "call :sub=abc",
        "call :sub(abc",
        "call :sub:abc",
        "call :sub+abc",
        "call :sub.abc",
        "call :sub/abc",
        "call :sub)abc",
        "call :sub (abc)",
        "call :sub,one,two",
        "call :sub,,,",
        "call :sub = hello",
        "call :sub :hello",
    ]:
        add(
            "subargs",
            f"{form}\necho el=%errorlevel%\nexit /b\n:sub\necho [%0][%1][%2][%*]\nexit /b 3",
            ext=ext,
        )
    for local in ["", "setlocal\n", "setlocal enabledelayedexpansion\n"]:
        for action in [
            "exit /b 4",
            "exit /b",
            "goto :eof",
            "goto nowhere",
            "call child.cmd",
            "child.cmd",
            "(child.cmd & echo inside)",
            "call :inner",
            "endlocal",
            'endlocal & set "v=%v%"',
            "setlocal\nset v=nested",
            'cd "sub dir"',
        ]:
            add(
                "nestedlocal",
                f"set v=outer\ncall :test\necho [%v%][%errorlevel%][!v!]\ncd\nexit /b\n:test\n{local}set v=inner\n{action}\nexit /b 12\n:inner\necho [%v%]\nexit /b 15",
                ext=ext,
            )
    for childext in ["cmd", "bat"]:
        for stmt in [
            "set value=child",
            "set value=",
            "shift",
            "shift /1",
            "echo child",
            "verify",
            "call echo hi",
            "setlocal",
            "endlocal",
            "cd .",
            "set /a x=1",
            "set /a x=1/0",
        ]:
            add(
                "mixed",
                f">temp.{childext} echo @echo off\n>>temp.{childext} echo {stmt}\ncmd /d /c exit 7\ncall temp.{childext}\necho [%errorlevel%] [%value%]",
                ext=ext,
            )
    for count in [1, 2, 5, 9, 12]:
        for offset in [0, 1, 2, 5, 8]:
            add(
                "multishift",
                f"for /l %%n in (1,1,{count}) do shift /{offset}\necho [%0][%1][%2][%3][%4][%5][%6][%7][%8][%9][%*]",
                args="one two three four five six seven eight nine ten eleven twelve",
                ext=ext,
            )
for ref in [
    "%0",
    "%~0",
    "%~f0",
    "%~dp0",
    "%~nx0",
    "%~1",
    "%~f1",
    "%~dp1",
    "%~nx1",
    "%~s1",
    "%~a1",
    "%~z1",
    "%~ftza1",
    "%~$PATH:1",
]:
    for stmt in ["", "shift /1\n", "shift /0\n"]:
        add("argmod", f'call :label "one.dat" "sub dir\\tool.cmd"\nexit /b\n:label\n{stmt}echo [{ref}]')
for label in ["", "test", "another"]:
    for form in [
        "other.cmd A B",
        "other.cmd A B & echo after",
        "(other.cmd A B)",
        "(other.cmd A B & echo after)",
        "if 1==1 other.cmd A B",
        "call other.cmd A B",
        "other.cmd A B && echo yes",
        "other.cmd A B || echo no",
        "other.cmd A B >out.txt",
        "other.cmd A B & exit /b 6",
    ]:
        add(
            "chainlabel",
            f"""echo @echo off>other.cmd
echo echo before [%%0][%%1][%%2][%%*]>>other.cmd
echo :{label}>>other.cmd
echo echo inside [%%0][%%1][%%2][%%*]>>other.cmd
>>other.cmd echo exit /b 8
call :test X Y
echo caller [%errorlevel%]
exit /b
:test
echo entered
{form}
echo continued
exit /b 13""",
        )

for suffix in [
    "",
    "   ",
    " & echo ok",
    "   && echo ok",
    " || echo no",
    " >file.txt",
    "  ,",
    " , ;",
    " =",
    "  ;  ",
]:
    for verb in ["call :fn", "call other.cmd", "other.cmd"]:
        add("tail", f">other.cmd echo @echo [%%*]\n{verb}  11 22{suffix}\nexit /b\n:fn\necho [%*]\nexit /b")

for outer in ["", " >outer.txt", " 2>outer.txt"]:
    for run in [
        "other.cmd >inner.txt",
        "call other.cmd >inner.txt",
        "(other.cmd >inner.txt)",
        "other.cmd >inner.txt & echo next",
    ]:
        add(
            "redirchain",
            f""">other.cmd echo @echo before
>>other.cmd echo :go
>>other.cmd echo @echo after
call :go{outer}
echo back
echo finish
exit /b
:go
echo entered
{run}
echo leftover""",
        )
for name in "cd chdir cls copy date del erase dir exit md mkdir path prompt rd rmdir ren rename set time type ver verify vol call rem pause echo goto shift if for start break assoc ftype setlocal endlocal title dpath move pushd popd color mklink".split():
    for flags in ["/e:on", "/e:off", "/u"]:
        add("helptext", f"{flags} /c {name} /?", raw=True)
    add("helpfile", f"{name} /? >usage.txt\necho status=%errorlevel%")
    add("helpbranch", f"cmd /d /c exit 7\n{name} /? >nul && echo yes || echo no\necho [%errorlevel%]")
for outer in [
    "(call :go) >outer.txt",
    "(call :go & echo also) >outer.txt",
    "call :go & echo also",
    "call :go >outer.txt & echo also",
    "call :go >outer.txt 2>&1",
    "call :go >outer.txt",
]:
    for run in ["other.cmd >inner.txt", "other.cmd 2>inner.txt", "other.cmd >inner.txt 2>&1"]:
        add(
            "chainblock",
            f""">other.cmd echo @echo before
>>other.cmd echo :go
>>other.cmd echo @echo after
{outer}
echo back
echo finish 1>&2
exit /b
:go
echo entered
{run}
echo leftover""",
        )
for pipeline in [
    "cmdrs_missing_stage | echo unexpected",
    "echo x | cmdrs_missing_stage",
    "echo x | cmdrs_missing_stage | echo unexpected",
    "cmdrs_missing_stage 2>nul | echo unexpected",
    "cmdrs_missing_stage 2>&1 | more",
    "cmdrs_missing_stage <cmdrs_missing_file | echo unexpected",
    "missing_dir\\absent.exe | echo unexpected",
    "findstr x <cmdrs_missing_file | echo unexpected",
    "echo x | findstr x <cmdrs_missing_file",
    "(cmdrs_missing_stage) | echo continued",
    "call cmdrs_missing_stage | echo continued",
    "echo x | (cmdrs_missing_stage)",
    "echo x | echo y <cmdrs_missing_file",
    "echo x | findstr/i X",
    "echo x | rem ignored",
    "echo x >nul | rem ignored",
    "echo x 2>nul | rem",
    "ver | rem ignored",
    "dir /b | rem",
    "echo x | rem.",
    "rem: | echo unexpected",
    "rem/hi | echo unexpected",
    "echo x | call rem ignored",
]:
    add("pipestart", pipeline + " || echo fallback\necho next=%errorlevel%")

if __name__ == "__main__":
    main(CASES)
