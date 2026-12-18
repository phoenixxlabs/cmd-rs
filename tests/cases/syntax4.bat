@echo off
rem each line in a file of its own, as a syntax error ends the file
set n=0
for /f "usebackq eol=# delims=" %%l in ("%~f0") do (
  set "line=%%l"
  setlocal enabledelayedexpansion
  if "!line:~0,2!"=="::" (
    >sub.bat echo @echo off
    >>sub.bat echo !line:~2!
    >>sub.bat echo echo next line
    echo !line:~2!
    "%SUT%" /d /c sub.bat
  )
  endlocal
)
exit /b
::echo a &&
::echo a ||
::echo a |
::(echo a &&
::echo a > > x
::echo a >> > x
::echo a >>> x
::echo a > < x
::echo a> & echo b
::echo a>& echo b
::echo a 2>&x
::echo a >>& x
::echo a <& x
::echo a> | more
::echo a> || echo b
::echo a > && echo b
::(echo a>)
::echo a>
::if not not a==b echo c
::if not==not echo c
::if not exist not echo c
::if 1==2 (echo a) else(echo b)
::if 1==2 (echo a)else echo b
::if 1==1 (echo a) else>x echo b
::for /x %%i in (x) do echo %%i
::for / %%i in (x) do echo %%i
::for /dx %%i in (x) do echo %%i
::for /d/r %%i in (x) do echo %%i
::for /d /l %%i in (1) do echo %%i
::for /l /f %%i in (1) do echo %%i
::for /r /l %%i in (1) do echo %%i
::for /f /d %%i in (1) do echo %%i
::for /l, %%i in (1,1,2) do echo %%i
::for /l /l %%i in (1,1,2) do echo %%i
::for %%ab in (x) do echo %%ab
::for %%i%%j in (x) do echo x
::for %%i in(x) do echo %%i
::for %%i in (x) do(echo %%i)
::for %%i in (x)do echo %%i
