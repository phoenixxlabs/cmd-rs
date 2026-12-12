@echo off
echo --- keys bad
keys bad 2>&1
echo --- keys on extra
keys on extra 2>&1
echo --- keys onn
keys onn 2>&1
echo --- keys of
keys of 2>&1
echo --- keys /x
keys /x 2>&1
echo --- break bad
break bad 2>&1
echo --- break on extra
break on extra 2>&1
echo --- break /x
break /x 2>&1
echo --- call @echo
cmd /c exit 4
call @echo at 2>&1
echo [%errorlevel%]
echo --- call amp
cmd /c exit 4
call echo a ^& echo b
echo [%errorlevel%]
echo --- call paren
cmd /c exit 4
call (echo a)
echo [%errorlevel%]
echo --- call pipe
cmd /c exit 4
call echo a ^| find "a"
echo [%errorlevel%]
echo --- call redirect
cmd /c exit 4
call echo a ^>out.txt b
echo [%errorlevel%]
call echo a 2^>^&1 b
call echo a ^>^> out.txt
call echo ^>out.txt
call echo a^>out.txt
if exist out.txt echo out made
echo --- call rem
cmd /c exit 4
call rem x
echo [%errorlevel%]
echo --- call nothing-ish
cmd /c exit 4
call nosuchprog_zz 2>&1
echo [%errorlevel%]
cmd /c exit 4
call ver >nul
echo [%errorlevel%]
cmd /c exit 4
call :nosuchlabel 2>&1
echo [%errorlevel%]
cmd /c exit 4
call "" 2>&1
echo [%errorlevel%]
cmd /c exit 4
call ^^ 2>&1
echo [%errorlevel%]
echo --- call label carets
call :show ^^^^ "^^" a^^^^b
call :show "a b"^^c d
call :show a,b;c=d
call :show %%~nx0 %%%%
echo --- call set
call set "T=a^b" "c"
set T
call set T=1^^^^2
set T
goto :eof
:show
echo [%1] [%2] [%3] [%*]
exit /b 0
