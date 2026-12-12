"""Differential Windows compatibility survey. Run from a Windows shell with Python 3.11+.
Only fixed test commands are run. Supply a trusted candidate executable. No installation.
"""

from pathlib import Path
import argparse
import os
import subprocess as sp
import tempfile
import json

ROOT = Path(os.environ["SystemRoot"])
NATIVE = ROOT / "System32/cmd.exe"
CASES = {}

# A broken START parser may treat a post-switch empty title as an
# empty ShellExecute target (Explorer). Use a nonempty title in such
# cases and keep all process launches in the current console.


def add(
    group,
    line,
    *,
    raw=False,
    ext="cmd",
    args="",
    data=b"",
    env=None,
    cases=CASES,
    extended=False,
    mixed_case=False,
):
    if "start /" in line.lower() and ' "" ' in line:
        raise ValueError("Use a nonempty title after START switches")
    name = f"{group}-{sum(n.startswith(group + '-') for n in cases) + 1:03}"
    cases[name] = (line, raw, ext, args, data, env or {}, extended, mixed_case)


def many(group, lines, **opts):
    for s in lines.strip().splitlines():
        add(group, s.replace("~NL~", "\n"), **opts)


many(
    "launch",
    r"""
/s /c ""sub dir\tool.cmd" "a b""
/c "sub dir\tool.cmd" "a b"
/c ""sub dir\tool.cmd" one two"
/c "sub dir\tool.cmd" one
/c ".\sub dir\tool.cmd" one
/c "echo one" "two"
/s/c"echo a & echo b"
/c"echo hello"
/c @echo ok
/c "echo a"^&echo b
/c ""%SystemRoot%\System32\where.exe" /q cmd && echo yes"
/s /c ""%SystemRoot%\System32\where.exe" /q cmd && echo yes"
/c echo "%~dp0"
/c echo %0 %1 %*
/c echo %nonexistent:~1%
/c for %i in (1 2) do @echo %i
/c (echo left) | findstr /i LEFT
/q /c echo hello&exit /b 17
/c echo a&exit /b
/c exit /b -1
/c exit 0x10
/c exit 010
/c exit -1073741510
/c exit 3010
/c exit 9009
/c exit /b 0x80004005
/v:on /c "set a=ok&& echo !a!"
/v:off /c echo !TMP!
/e:off /c echo %CD% %ERRORLEVEL%
/c echo %CMDEXTVERSION%
/u /c echo café 東京
/a /c echo café 東京
/u /c echo café>out.txt
/u /c echo café|findstr .
/u /c type utf16.dat
/c type utf8.dat
/c type utf16.dat
/c echo hi>nul 2>&1
/c echo hi 1>&2
/c echo done 3>out.txt
/c call child.cmd "a&b"
/c echo a^&b
/c echo a^^b
/c echo #!%CD%!
/c echo %CD:~-2%
/c echo %COMSPEC:~-7%
/c echo %__CD__%
/c echo %HIGHESTNUMANODENUMBER%
/c echo %__COMPAT_LAYER%
/c chcp
/c ver
/c cd
/c prompt
/c dir /b "sub dir\*.cmd"
/c start "" /b /wait "%SystemRoot%\System32\cmd.exe" /d /c exit 17
/c start /b /wait "CmdRsSurveyTitle.exe" "%SystemRoot%\System32\cmd.exe" /d /c echo ok
/c start /wait /b "CmdRsSurveyTitle.exe" cmd.exe /d /c echo hello
/c start "" /d "sub dir" /b /wait cmd.exe /d /c cd
/c start "" /b /wait /normal cmd /d /c echo hello
/c start /b "CmdRsSurveyTitle.exe" /wait cmd.exe /d /c exit 17
/c start "" /b /wait /i cmd.exe /d /c echo ok
/c exit /b 42 && echo reached
""",
    raw=True,
)

for flags in ["/q /k echo init", "/q /k", "/k echo here", "/q /k rem", "/v:on /q /k rem"]:
    for payload in [
        b"echo next\r\nexit 7\r\n",
        b"@echo hi\n@exit /b 4\n",
        b"set x=one\r\necho !x!\r\nexit\r\n",
    ]:
        add("stdin", flags, raw=True, data=payload)
for var in [
    "tokens=2,1",
    "tokens=3,1,*",
    "tokens=1,1,2",
    "tokens=1,1,*",
    "tokens=2-3,1",
    "tokens=2,4,*",
    "tokens=1,3*",
    "tokens=3-4*",
    "tokens=1-3,2-4",
    "tokens=2,*",
    "tokens=1,*",
    "tokens=2,1,3,*",
    "tokens=*",
    "tokens=1-2,4*",
    "delims=",
    "delims=,",
    "eol=; tokens=*",
    "eol= delims=",
    "delims=, tokens=1,2",
    "usebackq tokens=2,1",
    "skip=1",
    "skip=2",
    "skip=1 tokens=*",
    "skip=1 usebackq delims=",
]:
    add("tokens", f'for /f "{var}" %%a in (one.dat two.dat) do echo [%%a][%%b][%%c][%%d]')
many(
    "loops",
    r"""
for /f "skip=1" %%i in (one.dat two.dat) do echo %%i
for /f %%i in (one.dat missing.dat) do echo %%i
for /f %%i in (one.dat two.dat) do echo %%i
for /f "usebackq delims=" %%i in ("one.dat" "two.dat") do echo %%i
for /f "delims=" %%i in (utf16.dat) do echo %%i
for /f "delims=" %%i in (utf8.dat) do echo %%i
for /f "delims=" %%i in ('echo hi ^& echo bye') do echo %%i
for /f "tokens=1,* delims==" %%a in ('set AUDIT') do echo %%a:%%b
for /f "tokens=2 delims=:" %%a in ('findstr /n . one.dat') do echo %%a
for /f "delims=" %%a in ('echo A ^| findstr A') do echo [%%a]
for /f "delims=" %%a in ('echo first^&echo second') do echo [%%a]
for /f "usebackq delims=" %%a in (@BT@echo abc@BT@) do echo [%%a]
for /l %%x in (0x1,1,3) do echo %%x
for /l %%x in (01,1,03) do echo %%x
for /l %%x in (1,1,3) do (echo %%x & if %%x==2 goto done)~NL~:done~NL~echo done
for /l %%x in (1,1,3) do (echo %%x & exit /b 3)
for %%a in (one two) do (for %%a in (x y) do echo %%a) & echo after %%a
for %%a in (one two) do (echo %%a & call echo %%%%a)
for %%a in (hello) do call :test %%a~NL~exit /b~NL~:test~NL~echo in=[%%a] [%1]
for %%a in ("sub dir\tool.cmd") do echo %%~fa %%~dpa %%~nxa %%~za %%~aa
for %%a in (missing.cmd) do echo [%%~fa][%%~sa][%%~za][%%~aa]
for %%a in (one.dat) do echo [%%~ftzaa]
for %%a in ("*.dat") do echo %%a
for %%a in (sub*) do echo %%a
for /d %%x in ("sub*") do echo [%%x]
for /r "sub dir" %%a in (.) do echo [%%a]
for /r "sub dir" %%a in (*.cmd *.dat) do echo [%%a]
for /r "sub dir" %%a in (literal) do echo [%%a]
for /d /r %%a in (*) do echo [%%a]
for %%a in (1 2) do (if %%a==1 (echo one) else (echo two))
for %%a in (1 2) do echo %%a|findstr 1
(for %%a in (1 2) do @echo %%a) | findstr 1
for /f %%a in ('echo one') do (echo %%a | findstr one)
for /f "tokens=1,2" %%Z in ("abc def") do echo [%%Z][%%[]
""".replace("@BT@", chr(96)),
)

many(
    "flow",
    r"""
echo start~NL~call :sub arg~NL~echo ret=%errorlevel%~NL~exit /b 0~NL~:sub~NL~exit /b 11
call :sub "a b" "" c~NL~exit /b~NL~:sub~NL~echo %0 [%1] [%2] [%3] [%*]~NL~echo %~0 %~f0 %~dp0 %~nx0
call :sub~NL~echo last [%errorlevel%]~NL~exit /b~NL~:sub~NL~cmd /d /c exit 17~NL~goto :eof
call :sub~NL~echo last [%errorlevel%]~NL~exit /b~NL~:sub~NL~cmd /d /c exit 17~NL~exit /b
call :sub || echo failed~NL~exit /b~NL~:sub~NL~exit /b 9
call :sub && echo yes || echo no~NL~exit /b~NL~:sub~NL~exit /b 0
call :sub 1~NL~exit /b~NL~:sub~NL~if %1==1 call :sub 2~NL~echo [%1]
call :sub~NL~exit /b~NL~:sub~NL~echo %~dp0
call :sub >out.txt~NL~type out.txt~NL~exit /b~NL~:sub~NL~echo ok
call :sub foo^&bar~NL~exit /b~NL~:sub~NL~echo "%~1"
call :sub "x & y"~NL~exit /b~NL~:sub~NL~echo "%~1"
goto:next~NL~echo BAD~NL~:next~NL~echo OK
goto next~NL~echo BAD~NL~  :next~NL~echo OK
goto next~NL~echo BAD~NL~:next:~NL~echo OK
goto next~NL~echo BAD~NL~:next;comment~NL~echo OK
goto next~NL~echo BAD~NL~:next=comment~NL~echo OK
goto :next~NL~echo BAD~NL~:next extra~NL~echo OK
goto next~NL~echo BAD~NL~:next~NL~echo A~NL~goto :eof~NL~:next~NL~echo B
if 1==1 goto :done & echo bad~NL~:done~NL~echo done
(echo before & goto :done & echo bad)~NL~:done~NL~echo good
echo pre & child.cmd a & echo after
call child.cmd a & echo after
call "sub dir\tool.cmd" "x y" && echo good
"sub dir\tool.cmd" "x y" && echo good
call .\child.cmd a || echo bad
cmd /d /c exit 12~NL~call echo hi~NL~echo %errorlevel%
call~NL~echo %errorlevel%
(call )~NL~echo %errorlevel%
(call)~NL~echo %errorlevel%
cmd /d /c exit 12~NL~setlocal~NL~echo %errorlevel%~NL~endlocal~NL~echo %errorlevel%
setlocal enabledelayedexpansion~NL~set "v=done"~NL~endlocal & set "v=%v%"~NL~echo %v%
setlocal~NL~pushd "sub dir"~NL~endlocal~NL~cd~NL~popd~NL~cd
setlocal~NL~cd "sub dir"~NL~endlocal~NL~cd
setlocal~NL~set "v=value"~NL~call :sub~NL~echo [%v%]~NL~exit /b~NL~:sub~NL~endlocal~NL~echo [%v%]
""",
)

for op in ["EQU", "GTR", "LSS"]:
    for x, y in [
        ("01", "1"),
        ("08", "8"),
        ("010", "8"),
        ("0x10", "16"),
        ("-1", "0"),
        ("2147483648", "2147483647"),
        ("4294967295", "2147483647"),
        ("0xFFFFFFFF", "-1"),
        ("0000000009", "10"),
        ("1.2", "1.11"),
        ("+5", "5"),
        ("10a", "2b"),
        ("0x80", "127"),
    ]:
        add("number", f"if {x} {op} {y} (echo yes) else echo no")
for expr in [
    "a=1,b=a+1",
    "a=b=42",
    "a=2147483647+1",
    "a=0xffffffff",
    "a=-2147483648",
    "a=0x80000000",
    "a=010",
    "a=08",
    "a=1<<32",
    "a=2<<-1",
    "a=1<<31",
    "a=-2>>1",
    "a=~0",
    "a=!0",
    "a=1^3",
    "a=1|2&4",
    "a=8%%3",
    "a=1+2*3",
    "a=(1+2)*3",
    "a=20/3/2",
    "a=5,b=2,a*=b+3",
    "a=1,a+=1,a+=a",
    "a=2,b=3,a^=b",
    "a=zero+3",
    "a=a+1",
    "a=0x0A+010",
    "a=1,b=0,a/b",
    "a=2, a>>=1",
    "a=(1,2)",
    "a=2*(3+1),b=a/2",
]:
    add("arith", f'set /a "{expr}"\necho [%errorlevel%] [%a%] [%b%]')
for ext in ["cmd", "bat"]:
    for verb in [
        "echo ok",
        'set "value=ok"',
        "set /a a=2",
        "setlocal",
        "setlocal enableextensions",
        "endlocal",
        "ver >nul",
        "cd .",
        "dir /b one.dat",
        "type one.dat",
        "copy /y one.dat out.txt",
        "md made",
        "ren one.dat changed.dat",
        "del one.dat",
        "path %path%",
        "prompt $P$G",
        "if exist one.dat echo yes",
        "for %%i in (1) do echo %%i",
        "call echo ok",
        "call child.cmd",
        'start "" /b /wait cmd.exe /d /c exit 6',
        "exit /b",
        "exit /b 010",
        "exit /b 3010",
        "exit /b 0x10",
        "exit /b +5",
        "exit /b 7text",
        "exit /b 2147483648",
        "exit /b 4294967295",
    ]:
        add("status" + ext, f"cmd /d /c exit 9\n{verb}\necho status=%errorlevel%", ext=ext)
for op in [
    "~0",
    "~-2",
    "~1,3",
    "~0,-2",
    "~-5,-1",
    "~0x2,2",
    "~02,03",
    "~+2,2",
    "~ 2,2",
    "~a,2",
    "x=X",
    "*B=prefix",
    "aa=xx",
    "a=",
    "*a=",
    "*x=",
    " =_",
    "a==b",
    "x=%AUDIT%",
]:
    add("expand", f'set "v=aabbAAX y"\necho [%v:{op}%]\nsetlocal enabledelayedexpansion\necho [!v:{op}!]')

many(
    "delay",
    r"""
set "v=hello"~NL~setlocal enabledelayedexpansion~NL~echo !v! ^^!v^^! ^!v^!
setlocal enabledelayedexpansion~NL~set "x=hello"~NL~(set x=changed&echo %x% !x!)
setlocal enabledelayedexpansion~NL~set "x=hello"~NL~for %%i in (1 2) do (set x=%%i& echo !x!)
setlocal enabledelayedexpansion~NL~set "v=a&b"~NL~echo !v!
set "v=a!b!"~NL~setlocal enabledelayedexpansion~NL~echo %v% !v!
setlocal enabledelayedexpansion~NL~set "var=one"~NL~echo !var!|findstr one
setlocal enabledelayedexpansion~NL~set "var=one"~NL~(echo !var!)|findstr one
setlocal enabledelayedexpansion~NL~set "f=result.txt"~NL~echo hi>!f!
setlocal enabledelayedexpansion~NL~set "f=sub dir\out.txt"~NL~echo OK >"!f!"
set "v=xyz"~NL~call echo %%v%%
set "x=a"~NL~set "a=b"~NL~call echo %%%x%%%
setlocal enabledelayedexpansion~NL~set "arr[1]=hello"~NL~for %%i in (1) do echo !arr[%%i]!
setlocal enabledelayedexpansion~NL~set "var=hello"~NL~for /l %%i in (0,1,3) do echo !var:~%%i,1!
setlocal enabledelayedexpansion~NL~set "v=abc"~NL~(endlocal & set "x=%v%")~NL~echo [%x%]
setlocal enabledelayedexpansion~NL~set "var=abc"~NL~call :f !var!~NL~exit /b~NL~:f~NL~echo %1
set "test=one"~NL~set "test=two" & call echo %%test%%
set "v=abc"~NL~setlocal disabledelayedexpansion~NL~for %%A in ("a!b") do (set "v=%%~A" & setlocal enabledelayedexpansion & echo !v! & endlocal)
""",
)
many(
    "args",
    r"""
echo [%1][%2][%3][%4][%5][%6][%7][%8][%9]
echo [%~1][%~2][%~3][%~4]
echo [%*]
echo [%~f1][%~dp1][%~nx1][%~s1]
echo [%~a1][%~z1][%~t1]
shift /2~NL~echo [%0][%1][%2][%3][%9][%*]
shift~NL~echo [%0][%1][%2][%3][%9][%*]
shift~NL~echo [%~f0] [%~dp0] [%~nx0]
call :foo "one two" three~NL~exit /b~NL~:foo~NL~echo [%~f0][%~dp0][%~nx0][%~d0][%~p0][%~x0][%~z0][%~a0]
call :foo one.dat~NL~exit /b~NL~:foo~NL~shift~NL~echo [%0][%~f0][%~dp0][%~nx0]
""",
    args='"sub dir\\tool.cmd" "" a=b;c,d e f g h i j k',
)
many(
    "redir",
    r"""
echo alpha>one.out & echo beta>>one.out
echo foo>one.out >two.out
echo foo 2>err.out 1>&2
echo foo 3>one.out 1>&3
(echo one & echo two >&3) 3>three.out >one.out
(echo hi 1>&3) 3>one.out
(echo hi 1>&4) 4>one.out
(echo x 1>&9) 9>one.out
(echo first & echo second 1>&2) >one.out 2>&1
(echo first & echo second 1>&2) 2>&1 >one.out
echo hello 2>&1 | findstr hello
echo hello>out.txt | findstr hello
echo hello|findstr hello>out.txt
echo hello|findstr hello|findstr hello
echo hi | cmd /d /q /c "set /p A= & call echo got %%A%%"
(echo hi & echo bye) | findstr hi
(echo hi & echo bye) | (findstr bye)
(echo hi & echo bye) | more
(echo one & echo two) | (set /p a= & call echo %%a%%)
echo hi | set /p X=~NL~echo [%X%]
echo a | (echo b & exit /b 3)~NL~echo [%errorlevel%]
echo first>out.txt~NL~echo second>>out.txt~NL~type out.txt
echo first >"sub dir\space name.txt"
>out.txt (echo one~NL~echo two)
if exist one.dat (echo hi)>out.txt
(for %%A in (one two) do echo %%A)>out.txt
call :print >out.txt~NL~exit /b~NL~:print~NL~echo OK~NL~exit /b 7
<nul set /p "=No newline">out.txt
set /p a=<one.dat~NL~echo [%a%]
<one.dat (set /p a= & set /p b=)~NL~echo [%a%][%b%]
<one.dat (set /p a=~NL~set /p b=)~NL~echo [%a%][%b%]
echo hi>one.out 2>two.out & type one.out
echo hello 1>one.out 2>&1 3>&1
echo(hi>out.txt
echo.>out.txt
echo foo^>bar>out.txt
echo a^&b|findstr b
(echo a^&b) | findstr b
""",
)
many(
    "files",
    r"""
copy /b one.dat+two.dat out.txt
copy /b one.dat + two.dat out.txt
copy /b one.dat+,, 
copy /y one.dat "sub dir\"
copy /y one.dat "sub dir"
copy /y *.dat "sub dir\"
copy /y *.dat merged.txt
copy /a one.dat /b out.txt
copy /y /v one.dat out.txt
copy /y /n one.dat "sub dir"
copy /y nul empty.txt
copy /y nul "sub dir\empty.txt"
copy /y "sub dir\tool.cmd" "sub dir\two.cmd"
copy one.dat out.bak && echo ok
copy one.dat one.bak /y
copy /y one.dat .\two.dat
copy one.dat /b + two.dat /b out.txt /a
move /y one.dat out.dat
move /y *.dat "sub dir"
move /y "sub dir" renamed
ren *.dat *.bak
ren *.dat x*.bak
ren *.dat ??.bak
ren *.dat *.?
ren *.dat *.old.dat
ren one.dat ONE.DAT
ren "sub dir" new
md a\b\c
md "a b" c
md a\b\c & rd /s /q a
md a\b & pushd a\b & cd & popd & cd
md a & cd a & cd .. & cd
del /q *.dat
del /q "sub dir\*.cmd"
del /q one.dat two.dat
del /q /s *.dat
type one.dat two.dat
type *.dat
type nul>empty
if exist "sub dir\" echo yes
if exist "sub dir\nul" echo yes
if exist nul echo yes
if exist one.dat\ echo yes
if exist one.* echo yes
if exist "sub dir\*" echo yes
if exist missing\.. echo yes
if exist one.dat\. echo yes
if exist "one.dat" (echo found) else (echo none)
if exist one.dat echo found & echo done
if exist one.dat (echo found)else echo missing
""",
)
for sw in [
    "/b",
    "/b /a",
    "/b /a-d",
    "/b /ad",
    "/b /o:n",
    "/b /o:-n",
    "/b /o:g-n",
    "/b /o:e",
    "/b /o:s",
    "/b /s",
    "/b /s /ad",
    "/b /s /a-d",
    "/b /l",
    "/b /s /l",
    "/b /x",
    "/b /on *.dat",
    "/b /a:-d *.dat",
    "/b /s *.cmd",
    '/b "sub dir\\"',
    "/b *.dat *.cmd",
    "/b /a-d missing.*",
    '/b /s /a:-d "sub dir"',
    "/b /ad /s .",
    "/b /s /a .\\*.*",
]:
    add("dir", "dir " + sw)

for c in ["child.cmd", '"sub dir\\tool.cmd"', "call child.cmd", 'call "sub dir\\tool.cmd"']:
    for op in [" & echo after", " && echo success", " || echo failed", " & echo after & echo more", ""]:
        add("chain", c + op + "\necho next-line")
for c in [
    "exit /b 0",
    "exit /b 7",
    "exit /b 7text",
    "exit /b bad",
    "exit /b -1",
    "exit /b 0x10",
    "exit /b 010",
    "exit /b 09",
    "exit /b 4294967296",
    "exit /b -2147483649",
    "exit /b +6",
    "exit /b 1234567890123456789",
]:
    add("exit", "cmd /d /c exit 4\n" + c)
for c in [
    'start "" /b /wait cmd.exe /d /c exit 17',
    'start /b /wait "CmdRsSurveyTitle.exe" cmd.exe /d /c exit 17',
    'start /b "CmdRsSurveyTitle.exe" /wait cmd.exe /d /c exit 17',
    'start "title" /b /wait cmd.exe /d /c exit 17',
    "start /b /wait cmd.exe /d /c exit 17",
]:
    for tail in ["", " && echo success || echo failed", "\necho status=%errorlevel%"]:
        add("start", c + tail)
    add("directstart", "/c " + c, raw=True)
for k in ["1,1", "1,2,1", "2,1", "3,1-3", "3,2,1*", "4,1-2,*", "1,2,3*", "32", "31", "1,32", "1,30,*"]:
    add("tokmore", f'for /f "tokens={k}" %%a in ("aa bb cc dd ee") do echo %%a+%%b+%%c+%%d')
many(
    "scope",
    r"""
for %%i in (a b) do call :test %%i~NL~exit /b~NL~:test~NL~echo %%i:%1
for %%i in (a b) do (call :test %%i & echo outer %%i)~NL~exit /b~NL~:test~NL~echo %%i:%1
for %%i in (a b) do (echo %%i & exit /b 4)
for /f %%i in ("a b") do (echo %%i & exit /b 4)
for /l %%i in (1,1,2) do exit /b 4
for /l %%i in (1,1,2) do (exit /b 4)
for /l %%i in (1,1,1) do (exit /b 4)
for /l %%i in (1,1,2) do (if %%i==2 exit /b 4)
for /l %%i in (1,1,2) do (if %%i==1 exit /b 4)
for /l %%i in (1,1,2) do (cmd /d /c exit 6)
for /l %%i in (1,1,2) do (echo %%i & exit /b 4)~NL~echo continued
call :x~NL~echo status=%errorlevel%~NL~exit /b~NL~:x~NL~for /l %%i in (1,1,2) do exit /b 4
call :x~NL~exit /b~NL~:x~NL~echo %0 %~0 %~f0 %~nx0 %~dp0
cd "sub dir"~NL~echo %~dp0 %~nx0 %~f0
call :x~NL~exit /b~NL~:x~NL~cd "sub dir"~NL~echo %~dp0 %~nx0 %~f0
""",
)
many(
    "duplicate",
    r"""
echo new>one.dat >out.txt
echo new>one.dat >>out.txt
echo new>>one.dat >out.txt
echo new 1>one.dat 1>out.txt
echo new >one.dat 2>&1 >out.txt
echo new >one.dat 2>out.txt >out2.txt
(echo new)>one.dat >out.txt
echo new>one.dat 1>&2
echo new 2>one.dat 2>out.txt
echo new >missing\first >out.txt
echo new>one.dat >missing\last
""",
)
many(
    "branch",
    r"""
if exist nul echo yes
if exist .\nul echo yes
if exist nul.txt echo yes
if exist "sub dir\nul" echo yes
if exist "sub dir\." echo yes
if exist "sub dir\*" echo yes
if exist "sub dir\.." echo yes
if exist one.dat\nul echo yes
if exist con echo yes
if exist prn echo yes
if exist aux echo yes
if exist NUL: echo yes
if exist .\CON echo yes
if exist "sub dir\con" echo yes
""",
)
for spec in [
    "0x1",
    "010",
    "08",
    "1a",
    "a",
    "a,2",
    ",2",
    "1,",
    "-0x3",
    "0x2,0x4",
    "0,0xf",
    "2,2a",
    "1,a",
    "+2,3",
    "2, 3",
    "1,2,3",
    "0,-0x2",
]:
    add("substring", f'set "v=0123456789abcdef"\necho [%v:~{spec}%]')

for path in [
    "nul",
    "./nul",
    ".\\nul",
    "..\\nul",
    "sub dir\\nul",
    "missing\\nul",
    "%CD%\\nul",
    "C:\\nul",
    "C:\\Windows\\nul",
    "\\nul",
    "missing/nul",
    "one.dat\\nul",
    "prn",
    "aux",
    "con",
    "nul.txt",
    "nul:",
    "one.dat",
    "sub dir",
    ".",
    "..",
    "one.dat\\",
    "sub dir\\",
    "sub dir\\.",
]:
    for token in [path, '"' + path + '"']:
        if " " in path and token == path:
            continue
        add("device", "if exist " + token + " (echo yes) else echo no")
for a, b in [
    ("2147483647", "-1"),
    ("-2147483648", "1"),
    ("2147483647", "-2147483648"),
    ("0x80000000", "1"),
    ("0x7FFFFFFF", "0xFFFFFFFF"),
    ("-2147483650", "-2147483648"),
]:
    for op in ["EQU", "LSS", "GTR"]:
        add("cmp", f"if {a} {op} {b} (echo yes) else echo no")
for mode in ["/k", "/k rem", "/q /k", "/k echo hi"]:
    for data in [b"echo here\nexit 4\n", b"echo hi\r\necho ok\nexit\r\n", b"(echo one\necho two)\nexit\n"]:
        add("lineend", mode, raw=True, data=data)
for data in [
    "echo hi\x1aecho tail\necho next",
    "echo hi\n\x1aecho tail\necho next",
    "echo hi\x00def\necho next",
    "echo a\x00b\n\necho tail",
    "echo alpha\x1a\necho end",
]:
    add("bytes", data)
for spec in ["-n", "-n /l", "-n /x", "-n /q", "-n /-c", "-n /b", "-n /n"]:
    add("legacy", f'dir /{spec} | findstr /i /c:"one" /c:"sub"')
for verb in [
    'set "AUDIT=changed"\nstart "" /b /wait /i cmd /d /c set AUDIT',
    'set "AUDIT=changed"\nstart /b /i /wait "CmdRsSurveyTitle.exe" cmd /d /c set AUDIT',
    'set "AUDIT=changed"\nstart "" /b /wait cmd /d /c set AUDIT',
]:
    add("initial", verb)
many(
    "multi",
    r"""
for /f %%a in (one.dat made.dat) do (echo %%a & echo third >made.dat)
for /f "usebackq skip=1" %%a in ("one.dat" "two.dat") do echo %%a
for /f "tokens=1,2,3,*" %%a in (one.dat) do (echo %%a %%b %%c %%d)
for /f "usebackq tokens=1,*" %%i in ("one.dat") do (echo %%i %%j)
for /f "tokens=1,2" %%a in ("one two") do call :foo %%a %%b~NL~exit /b~NL~:foo~NL~echo [%%a] [%%b] [%1] [%2]
for %%i in (one two) do (call child.cmd %%i & echo still=%%i)
call :helper~NL~exit /b~NL~:helper~NL~echo %~z0 %~a0 %~n0 %~x0
setlocal enabledelayedexpansion~NL~set "v=left"~NL~(echo !v!) | findstr /l "!v!"
setlocal enabledelayedexpansion~NL~set "v=left"~NL~(echo !v!) | findstr /l left
echo hi>one.dat 2>&1 1>two.dat
(echo ok>one.dat & echo done)>two.dat
echo data 2>one.dat >two.dat 2>&1
echo hi 1>one.dat 2>&1 1>&2
echo hi 1>one.dat 2>&1 1>two.dat 2>&1
""",
)

for opt in [
    "tokens=1",
    "tokens=2",
    "tokens=1,2",
    "tokens=1,2,*",
    "tokens=1,*",
    "tokens=*",
    "tokens=2,*",
    "tokens=1-3",
    "tokens=2-4",
    "tokens=1,3",
    "tokens=1,2,3,4,*",
    "tokens=1,2,2,*",
]:
    for data in ["one", "one two", " a  b   c ", " ;txt", "one two three four five"]:
        add("fields", f'for /f "{opt}" %%a in ("{data}") do echo [%%a][%%b][%%c][%%d][%%e]')
for body in [
    "echo value",
    'set "x=inside"',
    "exit /b 7",
    "echo 1^&2",
    "echo !x!",
    "echo %x%",
    "call echo %%x%%",
]:
    for cmd in ["({}) | findstr .", "{} | findstr .", "echo a | ({})"]:
        add(
            "stages",
            'setlocal enabledelayedexpansion\nset "x=one"\n' + cmd.format(body) + "\necho last=%errorlevel%",
        )
for name in [
    "child",
    "child.cmd",
    "CHILD",
    "child.",
    "child.CMD",
    ".\\child",
    ".\\child.cmd",
    '".\\child.cmd"',
    '"sub dir\\tool"',
    '"sub dir\\tool.cmd"',
    "subdir~1\\tool",
    '"sub dir/tool.cmd"',
]:
    for pre in ["", "call "]:
        add("lookup", pre + name + ' "one two" three\necho after')
for setting in [
    'set "PATHEXT=.EXE"',
    'set "PATHEXT=.CMD;.EXE"',
    'set "PATHEXT=.BAT"',
    'set "PATHEXT="',
    'set "NoDefaultCurrentDirectoryInExePath=1"',
    'set "PATH=%CD%;%PATH%"',
    'set "PATH=%CD%\\sub dir;%PATH%"',
    'set "PATH="%CD%\\sub dir";%PATH%"',
]:
    for name in ["child", "child.cmd", "tool"]:
        add("paths", setting + "\ncall " + name + " test\necho status=%errorlevel%")
for obj in ["one.dat", "missing.dat", '"sub dir\\tool.cmd"', "..", ".\\", '"sub dir"']:
    add("mods", f"for %%F in ({obj}) do echo [%%~fF][%%~dpF][%%~nxF][%%~sF][%%~aF][%%~zF]")
for op in ["cmd /d /c exit 9", "cmd /d /c exit -1", "cmd /d /c exit 0"]:
    for cmp in ["0", "1", "-1", "010", "09", "0x09", "0xFFFFFFFF", "+1", "2147483648"]:
        add("threshold", op + "\nif errorlevel " + cmp + " (echo yes) else echo no")
for script in [
    "echo true",
    "echo %0",
    "echo %~f0",
    "echo %~dp0",
    "echo [%*]",
    "echo [%1][%2][%3]",
    "echo [%~1][%~2][%~3]",
]:
    for arg in ['"one" "two three"', 'a="b c" /x:foo', '"" "" tail', '"a&b" b "d(e)"']:
        if "~1" in script and "&" in arg:
            continue
        add("params", script, args=arg)
for code in ["", "0", "1", "7", "-1", "030", "0x10", "bad", "7abc", "1234567890123456789"]:
    for form in ["exit /b", "exit"]:
        add("codes", f"/c cmd /d /c exit 4 & {form} {code}", raw=True)
many(
    "shellforms",
    r"""
set "v=first"~NL~set "v=second" & echo %v% & call echo %%v%%
setlocal enabledelayedexpansion~NL~for %%a in ("one" "two") do @(set "x=%%~a" & echo !x!)
for /f %%a in ('type one.dat ^| findstr first') do @echo %%a
for /f "tokens=1,* delims=:" %%a in ('findstr /n "^" one.dat') do echo [%%a] [%%b]
for /f "tokens=1,2" %%a in ("x y") do (call echo %%a %%b)
for %%a in (one two) do (echo %%a | findstr %%a)
for %%a in (one two) do (echo %%a) | findstr one
for %%a in (one two) do @(if "%%a"=="two" echo %%a)
if defined AUDIT (echo yes) else (echo no)
if /i "%AUDIT%"=="X Y" echo yes
if not defined missing echo yes
if exist one.dat if exist two.dat (echo both) else echo no
if exist one.dat (if exist two.dat (echo both) else echo no) else echo no
if 1==2 (echo A) else if 1==1 (echo B) else echo C
if 1==1 (echo yes) else (echo no) & echo end
set "v="~NL~if "%v%"=="" echo empty
echo A^~NL~B
echo one^^~NL~echo two
echo 1 ^& echo 2
echo a ^| echo b
echo %%PATH%%
echo ^(A^) ^& ^(B^)
echo foo ^~NL~ && echo bar
call :x one.dat~NL~echo %errorlevel%~NL~exit /b~NL~:x~NL~setlocal~NL~endlocal & exit /b 7
set "var=hello world"~NL~call :helper "%%var%%"~NL~exit /b~NL~:helper~NL~echo [%~1]
call :fn one two~NL~exit /b~NL~:fn~NL~shift /1~NL~echo [%0][%1][%2][%~nx0]
echo x | findstr x && echo yes || echo no
echo x | findstr y && echo yes || echo no
echo x | findstr y || echo expected
type missing.txt 2>nul || echo missing
type missing.txt 2>&1 | findstr /i cannot
echo OK | cmd /d /q /c "set /p a= & call echo %%a%%"
cmd /d /c exit 7 | cmd /d /c exit 9~NL~echo [%errorlevel%]
cmd /d /c exit 7 && echo no || echo yes
cmd /d /c exit 7 || echo yes && echo after
cmd /d /c exit 7 || (echo yes & exit /b 9)
""",
)

for n in [8188, 8189, 8190, 8191, 8200]:
    add("longline", "echo " + "x" * n + "\necho next")
add("longcall", "/c echo " + "x" * 8200, raw=True)
for check in ["cmdextversion", "errorlevel"]:
    for arg in ["2", "02", "0x10", "+1", "-1", "7abc", "bad", '"1"']:
        add("cond", f"cmd /d /c exit 9\nif {check} {arg} (echo yes) else echo no\necho next=%errorlevel%")
for path in [".\\", "..\\", '"sub dir\\"', '"sub dir/ "', ".\\missing\\", '"sub dir/."', '"sub dir\\.."']:
    add("pathend", f"for %%F in ({path}) do echo [%%~dpF][%%~fF][%%~nxF][%%~sF]")
for ret in ["exit /b 6", "goto :eof", "echo ok", "cmd /d /c exit 9"]:
    for body in [
        "call :sub 1 & echo tail",
        "call :sub 1 && echo good || echo bad",
        "(call :sub 1 & echo next)",
    ]:
        add("label", body + "\necho continued\nexit /b\n:sub\n" + ret)
for arg in ["1", "2", "3", "5", "6", "7", "0", "-1"]:
    add(
        "startreturn",
        'start /b /wait "CmdRsSurveyTitle.exe" cmd.exe /d /c exit ' + arg + "\necho status=%errorlevel%",
    )

for val in [
    '"sub dir\\missing.txt"',
    '"sub dir\\missing dir\\missing.txt"',
    '"sub dir\\missing dir\\"',
    '"sub dir\\missing dir\\foo\\"',
    '"sub dir\\tool.cmd"',
    '"sub dir\\"',
    '".\\missing\\not there.txt"',
]:
    add("shortpath", f"for %%F in ({val}) do echo [%%~sF][%%~dpsF][%%~snxF]")


def fixture(p):
    (p / "sub dir").mkdir()
    for name, body in {
        "one.dat": b"head one two three four\r\nfirst one two three four\r\n",
        "two.dat": b"title two three four five\r\nsecond one two three four\r\n",
        "utf16.dat": b"\xff\xfe" + "first\r\nsecond\r\n".encode("utf-16le"),
        "utf8.dat": b"\xef\xbb\xbffirst\r\nsecond\r\n",
        "sub dir/tool.cmd": b"@echo off\r\necho tool [%1] [%2]\r\nexit /b 0\r\n",
        "child.cmd": b"@echo off\r\necho child [%1] [%2]\r\nexit /b 7\r\n",
    }.items():
        (p / name).write_bytes(body)
        os.utime(p / name, (1700000000, 1700000000))
    os.utime(p / "sub dir", (1700000000, 1700000000))


def snapshot(p):
    return {str(f.relative_to(p)): (None if f.is_dir() else f.read_bytes().hex()) for f in p.rglob("*")}


def run(exe, case, p):
    line, raw, ext, args, data, extra, extended, mixed_case = case
    p.mkdir()
    fixture(p)
    env = dict(
        SystemRoot=str(ROOT),
        windir=str(ROOT),
        SystemDrive=ROOT.drive,
        ComSpec=str(NATIVE),
        PATH=f"{ROOT}\\System32;{ROOT}",
        PATHEXT=".COM;.EXE;.BAT;.CMD",
        USERPROFILE=str(p),
        TEMP=str(p),
        TMP=str(p),
        CMDRS_BRIDGE="0",
        AUDIT="x y",
        OS="Windows_NT",
        USERNAME="tester",
        PROMPT="$P$G",
        **extra,
    )
    if raw:
        tail = line
    else:
        script = p / ("probe." + ext)
        script.write_bytes(b"@echo off\r\n" + line.replace("\n", "\r\n").encode("ascii") + b"\r\n")
        tail = "/c " + script.name + " " + args
    before = snapshot(p)
    try:
        directory = "\\\\?\\" + str(p) if extended else p
        if mixed_case:
            directory = p / "SUB DiR"
        proc = sp.run(
            f'"{exe}" /d {tail}', cwd=directory, env=env, capture_output=True, input=data, timeout=6
        )
        after = snapshot(p)
        delta = {
            name: after.get(name, "removed")
            for name in sorted(before.keys() | after.keys())
            if before.get(name, "absent") != after.get(name, "absent")
        }
        return [proc.returncode, ascii(proc.stdout), ascii(proc.stderr), delta]
    except sp.TimeoutExpired:
        return ["timeout"]
    finally:
        import shutil

        shutil.rmtree(p)


def main(cases=CASES):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--exe", type=Path, default=Path(__file__).resolve().parents[1] / "target/release/cmd-rs.exe"
    )
    ap.add_argument("--only", default="")
    ap.add_argument("--json", type=Path)
    opts = ap.parse_args()
    exe = opts.exe.resolve(strict=True)
    results = {}
    with tempfile.TemporaryDirectory(prefix="cmd syntax ") as tmp:
        import concurrent.futures

        # Stable short directory names prevent concurrent 8.3 alias allocation
        # from changing the shell-visible path between paired runs.
        dirs = {name: Path(tmp) / f"c{i:06}" for i, name in enumerate(cases)}

        def compare(name):
            p = dirs[name]
            return [run(shell, cases[name], p) for shell in [NATIVE, exe]]

        names = [n for n in cases if n.startswith(opts.only)]
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            outcomes = list(pool.map(compare, names))
        for name, (a, b) in zip(names, outcomes):
            case = cases[name]
            if a == b and a != ["timeout"]:
                results[name] = None
                continue
            results[name] = dict(command=case[0], reference=a, candidate=b)
            print(name, ascii(case[0])[:112], flush=True)
            for key, x, y in zip(["exit", "stdout", "stderr", "files"], a, b):
                if x != y:
                    print(" ", key, ascii(x)[:150], "=>", ascii(y)[:150], flush=True)
    if not results:
        ap.error("No matching probes")
    if opts.json:
        opts.json.write_text(json.dumps(results, indent=2), encoding="utf8")
    print(f"{len(results)} probes, {sum(x is not None for x in results.values())} differences or timeouts")
    if any(results.values()):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
