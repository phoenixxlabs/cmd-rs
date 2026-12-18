@echo off
>in.txt echo one two b three four
>>in.txt echo a b c d e f
>>in.txt echo ;x y z
>>in.txt echo last
for %%b in ("skip=0" "skip=a" "skip=0x1" "skip=1,tokens=2" "tokens=0" "tokens=" "tokens= 1" "tokens=1, 2" "tokens=1-32" "tokens=1,40" "tokens=5-2*" "tokens=1,,3" "tokens=2-" "tokens=*1" "tokens=0x2" "tokens=1x" "tokens=1,2delims=b" "bogus" "eol=ab" "delims= b" "useback" "usebackqx" "tokens=2 bogus" "tokens =2") do call :run "%%~b"
for /f "tokens=2"x %%i in (in.txt) do echo %%i
for %%i in (2) do for /f "tokens=%%i" %%a in (in.txt) do echo %%a
(for /f "bogus" %%a in (in.txt) do echo no) || echo refused
exit /b
:run
echo --- %1
for /f %1 %%a in (in.txt) do echo [%%a][%%b][%%c]
echo [%errorlevel%]
