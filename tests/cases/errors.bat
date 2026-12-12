@echo off
nosuchcmd
echo %errorlevel%
type nofile.txt
echo %errorlevel%
del nofile.txt
echo %errorlevel%
copy nofile.txt x
echo %errorlevel%
ren nofile.txt x
echo %errorlevel%
md a\b\c
md a
echo %errorlevel%
rd nodir
echo %errorlevel%
rd a
echo %errorlevel%
move nofile x
echo %errorlevel%
set nosuchvar
echo %errorlevel%
"quoted nosuch" arg
echo %errorlevel%
nosuch.exe
echo %errorlevel%
.\nosuch
echo %errorlevel%
pushd nodir
echo %errorlevel%
type
echo %errorlevel%
md
echo %errorlevel%
rd
echo %errorlevel%
del
echo %errorlevel%
ren onlyone
echo %errorlevel%
copy
echo %errorlevel%
goto nolabel
echo unreachable
