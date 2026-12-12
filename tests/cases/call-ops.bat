@echo off
>sub.bat echo @echo [%%1] [%%2] [%%3]
echo --- vol
vol q: c:
echo [%errorlevel%]
vol c: q: c:
echo [%errorlevel%]
vol q:\
vol c:\windows
vol c
vol "c:"
vol \\localhost
echo [%errorlevel%]
echo --- keys
ver >nul
keys bad
echo [%errorlevel%]
ver >nul
keys on extra
echo [%errorlevel%]
keys
ver >nul
keys on
echo [%errorlevel%]
keys   OFF
keys
echo --- break
ver >nul
break bad
echo [%errorlevel%]
ver >nul
break on extra
echo [%errorlevel%]
cmd /c exit 4
break
echo [%errorlevel%]
break=on
echo --- dpath
cmd /c exit 4
dpath x
echo [%errorlevel%]
path
echo --- call ops
ver >nul
call echo a^^^&b
echo [%errorlevel%]
ver >nul
call echo a ^& echo b
echo [%errorlevel%]
ver >nul
call echo a ^| find "a"
echo [%errorlevel%]
ver >nul
call echo a ^> out.txt
echo [%errorlevel%]
if exist out.txt echo out.txt made
ver >nul
call echo a ^< nul
echo [%errorlevel%]
ver >nul
call (echo a)
echo [%errorlevel%]
ver >nul
call echo ^(a^)
echo [%errorlevel%]
ver >nul
call echo "a&b" "c|d"
echo [%errorlevel%]
ver >nul
call echo a ^&^& echo b
echo [%errorlevel%]
ver >nul
call :show a ^& b
echo [%errorlevel%]
ver >nul
call sub.bat a ^> b
echo [%errorlevel%]
ver >nul
call if 1==1 echo yes
echo [%errorlevel%]
ver >nul
call for %%%%i in (1) do echo %%%%i
echo [%errorlevel%]
ver >nul
call rem a ^& echo after-rem
echo [%errorlevel%]
ver >nul
call @echo at
echo [%errorlevel%]
set AMP=^&
ver >nul
call echo x %%AMP%% y
echo [%errorlevel%]
call echo "x %%AMP%% y"
call set R=a %%AMP%% b
echo [%errorlevel%]
set R
goto :eof
:show
echo [%1] [%2] [%3]
exit /b 0
