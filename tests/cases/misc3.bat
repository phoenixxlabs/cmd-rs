@echo off
>a.txt echo a
rem TYPE and MD
type ""
type a.txt "" a.txt
type /b a.txt
type a.txt /b
md ""
md con
md nul
echo [%errorlevel%]
rem SET
set /a
set /a "1<2"
set /a "1>2"
set /a "1)"
set /a "(1"
set /nosuch=1
set /nosuch
rem words after ON do nothing
verify on x
verify
verify on
verify
verify off
rem a date that is none is refused before the clock is touched
date 99/99/99 <nul
date 0/0/0 <nul
date /t x >nul && echo fine
time /t x >nul && echo fine
rem GOTO outside a batch file
cmd /c "goto x || echo failed"
echo a| goto x
echo [%errorlevel%]
:x
a.txt\
nosuch/x
.\nosuch/x
start /d nosuch /b /wait cmd /c cd
echo [%errorlevel%]
md target
mklink /h /j link target
set PATHEXT=.BAT
cmd /c echo still found
set PATH=
cmd /c echo still found
