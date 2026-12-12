@echo off
(call )
rd nodir 2>nul || echo failed-branch
echo [%errorlevel%]
(call )
rd nodir 2>nul
echo [%errorlevel%]
(call )
del nofile 2>nul && echo and-branch
echo [%errorlevel%]
cd nodir 2>nul || echo cd-failed [%errorlevel%]
nosuch 2>nul || echo ext-failed [%errorlevel%]
(call) & echo [%errorlevel%]
(call) && echo no || echo or-after-call
dir nofile 2>nul >nul || echo dir-or [%errorlevel%]
cmd /c exit 3 || echo ext3
echo [%errorlevel%]
cmd /c exit 0 && echo ext0
echo a & echo b && echo c || echo d
(cmd /c exit 2) && echo yes || echo no
echo [%errorlevel%]
set nosuchvariable 2>nul || echo set-failed
echo [%errorlevel%]
