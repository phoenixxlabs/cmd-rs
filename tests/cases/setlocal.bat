@echo off
setlocal
cd \
set FOO=1
endlocal
cd
echo [%FOO%]
set OUTER=a
setlocal enabledelayedexpansion
set OUTER=b
set INNER=c
echo !OUTER! !INNER!
setlocal disabledelayedexpansion
echo !OUTER!
endlocal
echo !OUTER!
endlocal
echo %OUTER% [%INNER%] !OUTER!
endlocal
echo still-fine
setlocal badword
echo [%errorlevel%]
call :sub
echo after-sub [%SUBVAR%]
goto :eof
:sub
setlocal
set SUBVAR=x
exit /b
