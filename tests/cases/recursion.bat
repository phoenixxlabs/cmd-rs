@echo off
setlocal enabledelayedexpansion
if "%1"=="again" goto again
rem deep, but within what cmd.exe manages
set n=0
call :down 300
echo reached %n%
rem without end: everything stops, with 255
"%SUT%" /d /c t.bat again 2>nul
echo [%errorlevel%]
rem brackets and IFs nested too deep
set "p=("
for /l %%i in (1,1,8) do set "p=!p!!p!"
set "q=%p:(=)%"
>deep.bat echo @echo off
>>deep.bat echo !p:~0,255!echo fits!q:~0,255!
>>deep.bat echo !p!echo too many!q!
>>deep.bat echo echo after
"%SUT%" /d /c deep.bat
echo [%errorlevel%]
set "p=if 1==1 "
for /l %%i in (1,1,9) do set "p=!p!!p!"
>deep.bat echo @!p!echo too many
"%SUT%" /d /c deep.bat 2>nul
echo [%errorlevel%]
exit /b
:again
call t.bat again
echo never
exit /b
:down
set /a n+=1
if %n%==%1 exit /b 0
call :down %1
