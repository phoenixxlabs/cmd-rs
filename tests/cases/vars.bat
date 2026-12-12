@echo off
set S=Hello World
echo %S:~0,5%
echo %S:~6%
echo %S:~-5%
echo %S:~0,-6%
echo %S:~-5,3%
echo %S:~3,100%
echo %S:~20%
echo %S:o=0%
echo %S:O=0%
echo %S:l=%
echo %S:*o=X%
echo %S:World=There%
echo %S: =_%
echo [%S:~0,0%]
set E=
echo [%E%] [%E:~0,1%] [%E:a=b%]
echo 100%% sure
echo %%S%% stays
echo %S%%S%
echo %NOSUCH%text
echo a%
echo %a
setlocal enabledelayedexpansion
set D=delayed
echo !D! !D:~0,3! !D:e=E!
set D=first
set D=second& echo %D% !D!
echo bang^^!
echo "quoted ! bang"
set X=A&set Y=B
echo !X!!Y! !NOSUCH! [!!]
if !X!==A echo delayed-if
for %%v in (X Y) do echo !%%v!
set IDX=1
set ARR1=one
echo !ARR%IDX%!
endlocal
echo !D!
echo %~nx0 %~n0 %~x0
echo %0
if "%~dp0"=="%cd%\" echo dp0-is-cd
if "%~f0"=="%cd%\t.bat" echo f0
if "%~d0"=="%cd:~0,2%" echo d0
echo [%1] [%*]
echo %~a0
if %~z0 gtr 100 echo size-ok
for %%f in (t.bat) do if "%%~tf" neq "" echo has-time
for %%f in (t.bat) do echo %%~nxf %%~xf %%~nf %%~af
for %%f in (cmd.exe) do if /i "%%~$PATH:f"=="%SystemRoot%\system32\cmd.exe" echo path-search
for %%f in (nosuch.zzz) do echo [%%~$PATH:f]
for %%f in ("quoted name.txt") do echo %%f %%~f %%~nf
echo %CD:~0,2%
if defined ERRORLEVEL (echo el-defined) else echo el-not-defined
echo %ERRORLEVEL% %errorlevel%
set ERRORLEVEL=77
echo %errorlevel%
set ERRORLEVEL=
echo %errorlevel%
echo %PATHEXT%
echo %comspec:~-7%
