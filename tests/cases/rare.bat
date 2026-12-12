@echo off
>sub.bat echo @echo [%%1] [%%2] [%%3]
echo --- vol
vol q: 2>nul
echo [%errorlevel%]
vol q: >nul
echo [%errorlevel%]
vol c: d:
vol /x
echo [%errorlevel%]
echo --- dpath
ver >nul
dpath
echo [%errorlevel%]
dpath ;
dpath
dpath a b
dpath
set dpath
dpath=q;r
dpath
dpath ;
set dpath
echo [%errorlevel%]
set dpath=zz
dpath
echo --- keys
keys
keys on
keys
keys off
keys
keys bad
echo [%errorlevel%]
keys on extra
keys
keys ON
keys
keys=off
keys
echo --- break
break
break on
break
break off
break bad
echo [%errorlevel%]
echo --- mklink
echo [%errorlevel%]
echo [%errorlevel%]
echo [%errorlevel%]
mklink /j j2 nosuch
echo [%errorlevel%]
dir /al /b
mklink /h h2 nosuch
echo [%errorlevel%]
mklink /q a b
echo [%errorlevel%]
mklink /j a b c
echo [%errorlevel%]
rd j2
echo --- exitcode
echo [%=exitcode%][%=exitcodeascii%]
call :sub
echo [%=exitcode%]
cd nosuch 2>nul
echo [%=exitcode%]
cmd /c exit 66
echo [%=exitcode%][%=exitcodeascii%]
ver >nul
echo [%=exitcode%]
cmd /c exit 0
echo [%=exitcode%][%=exitcodeascii%]
cmd /c exit 300
echo [%=exitcode%][%=exitcodeascii%]
cmd /c exit 126
echo [%=exitcode%][%=exitcodeascii%]
cmd /c exit 32
echo [%=exitcode%][%=exitcodeascii%]
cmd /c exit 31
echo [%=exitcode%][%=exitcodeascii%]
cmd /c exit 127
echo [%=exitcode%][%=exitcodeascii%]
cmd /c exit -1
echo [%=exitcode%][%=exitcodeascii%]
echo x|find "x" >nul
echo [%=exitcode%]
echo x|find "y" >nul
echo [%=exitcode%]
echo --- call carets
call echo a^^b "c^d"
call echo ^^^^ "^^"
call echo "^" ^^ "^^^"
set V=x^^y
call echo %V% %%V%%
call echo a^^^&b
call :show a^^b "c^d" ^^
call sub.bat a^^b "c^d" ^^
call call echo "^" ^^^^
call set W="^" a^^b
set W
call echo %%W%%
call echo 100%% ^^^^%% "100%%"
set "Q=^"
call echo %Q% "%Q%" %%Q%% "%%Q%%"
call :show %Q% "%Q%"
echo --- copy touch
echo one>p1.txt
copy p1.txt+,,
for %%f in (p1.txt) do echo %%~zf
copy /a p1.txt+,, >nul
for %%f in (p1.txt) do echo %%~zf
copy /b p1.txt+,, >nul
for %%f in (p1.txt) do echo %%~zf
copy p1.txt+ >nul
for %%f in (p1.txt) do echo %%~zf
copy p1.txt+,, q1.txt
for %%f in (q1.txt) do echo %%~zf
copy p1.txt+p1.txt
for %%f in (p1.txt) do echo %%~zf
copy p1.txt+nosuch.txt r1.txt
echo [%errorlevel%]
for %%f in (r1.txt) do echo %%~zf
copy p1.txt+ p1.txt
echo [%errorlevel%]
for %%f in (p1.txt) do echo %%~zf
copy p1.txt p1.txt
echo [%errorlevel%]
copy p1.txt+q1.txt p1.txt
echo [%errorlevel%]
for %%f in (p1.txt) do echo %%~zf
copy q1.txt+p1.txt p1.txt
echo [%errorlevel%]
for %%f in (p1.txt) do echo %%~zf
goto :eof
:sub
exit /b 5
:show
echo [%1] [%2] [%3]
exit /b 0
