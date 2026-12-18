@echo off
call :show
call :show ""
for %%i in ("") do echo for [%%~fi][%%~nxi][%%~dpi][%%~zi]
if "%~f1"=="" echo usage: t FILE
rem a %%~ that names no argument ends the batch file, even in a remark
for %%b in ("echo 100%%%%~ done" "echo %%%%~f" "rem %%%%~q1" "echo %%%%~1 fine") do call :bad %%b
call echo %%~ x
echo [%errorlevel%]
exit /b
:bad
>sub.bat echo @%~1
>>sub.bat echo @echo after
"%SUT%" /d /c sub.bat
echo {%errorlevel%}
exit /b
:show
echo [%~1][%~f1][%~d1][%~p1][%~n1][%~x1][%~dp1][%~nx1][%~s1][%~a1][%~t1][%~z1][%~$PATH:1]
