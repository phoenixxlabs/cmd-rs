@echo off
call :sub one "two words" three
echo back [%errorlevel%]
call :ret 5
echo ret [%errorlevel%]
call :ret 0
echo ret [%errorlevel%]
set N=0
:loop
set /a N+=1
if %N% lss 3 goto loop
echo looped %N%
goto skip
echo never
:skip
echo skipped
goto :withcolon
echo never
:withcolon
echo colon-label
call :nolabel
echo after-nolabel [%errorlevel%]
set VAR=inner
set NAME=VAR
call echo %%%NAME%%%
call set RESULT=%%%NAME%%%
echo %RESULT%
call :shifty a b c d
call :mods "t.bat"
call :deep 3
echo(>other.bat @echo off
echo(>>other.bat echo other got %%1 %%2
echo(>>other.bat exit /b 9
call other.bat x y
echo other-returned [%errorlevel%]
call other x
call :eoftest
echo after-eoftest
call echo called-echo
call cmd /c exit 4
echo [%errorlevel%]
call :ret 2 & echo same-line [%errorlevel%]
call :ret 3 || echo or-branch
call :ret 0 && echo and-branch
goto :eof
:sub
echo sub %1 %2 %3 [%~2] all=%*
exit /b
:ret
exit /b %1
:shifty
echo %1 %2
shift
echo %1 %2
shift /1
echo %0 %1 %2
exit /b
:mods
echo %~1 %~n1 %~x1 %~nx1 %~z1
if "%~dp1"=="%~dp0" echo same-dir
if "%~f1"=="%~dpnx1" echo f-is-dpnx
exit /b
:deep
if %1==0 exit /b 0
set /a NEXT=%1-1
echo depth %1
call :deep %NEXT%
exit /b
:eoftest
echo in-eoftest
goto :eof
