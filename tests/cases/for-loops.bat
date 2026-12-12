@echo off
setlocal enabledelayedexpansion
for %%i in (a b c) do echo [%%i]
for %%i in (a,b;c=d "e f") do echo [%%i] [%%~i]
for /l %%n in (1,2,7) do echo n=%%n
for /l %%n in (3,-1,1) do echo d=%%n
for /l %%n in (5 1 4) do echo never
echo one>f1.txt
echo two>f2.txt
md d1
md d2
for %%f in (*.txt) do echo file %%f
for %%f in (f?.txt nosuch*.x literal) do echo item %%f
for /d %%d in (*) do echo dir %%d
for /d %%d in (d*) do echo dird %%d
echo x>d1\deep.txt
for /r %%f in (*.txt) do echo rec %%~nxf
for /r d1 %%f in (*.txt) do echo rec1 %%~nxf
for /r %%f in (.) do echo recdot %%~nxf
for /d /r %%d in (d*) do echo recdir %%~nxd
(
echo alpha beta gamma delta
echo ;comment line
echo.
echo one,two,three
echo   leading spaces here
)>data.txt
for /f %%a in (data.txt) do echo t1=%%a
for /f "tokens=2" %%a in (data.txt) do echo t2=%%a
for /f "tokens=1,3" %%a in (data.txt) do echo t13=%%a/%%b
for /f "tokens=1-3" %%a in (data.txt) do echo t123=%%a/%%b/%%c
for /f "tokens=2*" %%a in (data.txt) do echo t2s=%%a/%%b
for /f "tokens=*" %%a in (data.txt) do echo all=[%%a]
for /f "delims=" %%a in (data.txt) do echo raw=[%%a]
for /f "delims=," %%a in (data.txt) do echo comma=[%%a]
for /f "tokens=1,2 delims=, " %%a in (data.txt) do echo cs=[%%a][%%b]
for /f "skip=3" %%a in (data.txt) do echo skip=%%a
for /f "eol=o tokens=1" %%a in (data.txt) do echo eol=%%a
for /f "eol= delims=" %%a in (data.txt) do echo noeol=[%%a]
for /f "tokens=1,2" %%a in ("lit eral string") do echo str=%%a+%%b
for /f "usebackq tokens=1,2" %%a in ('lit eral') do echo bq=%%a+%%b
for /f "usebackq" %%a in ("data.txt") do echo bqfile=%%a
for /f %%a in ('echo from command') do echo cmd=%%a
for /f "tokens=1,2" %%a in ('echo from command') do echo cmd2=%%a %%b
for /f "usebackq delims=" %%a in (`echo back ticks`) do echo bt=%%a
for /f "delims=" %%a in ('dir /b f*.txt') do echo listed %%a
for /f %%a in (nosuchfile.txt) do echo never
echo [%errorlevel%]
for /f "tokens=3 delims=." %%a in ("a.b.c.d") do echo third=%%a
for /f "tokens=1,2 delims==" %%a in ("key=value=more") do echo kv=%%a:%%b
set COUNT=0
for %%i in (1 2 3) do set /a COUNT+=%%i
echo count=%COUNT%
for %%i in (1 2) do for %%j in (x y) do echo %%i%%j
for %%i in (1 2) do (
  set V=%%i
  echo delayed !V! immediate %V%
)
for %%I in (a) do for %%i in (b) do echo case %%I %%i
for %%i in (one) do echo %%~i%%i%%~nxi "%%i"
for %%i in (x) do (if %%i==x (echo block-if) else echo no)
for /f "tokens=1* delims=:" %%a in ('findstr /n "^" data.txt') do echo %%a=[%%b]
