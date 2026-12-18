@echo off
rem a label is only a label unquoted: quoted, it is asked for as a drive
":x" || echo failed
"::" & echo [after]
":" && echo worked
cmd /c exit 5
":x"
echo [%errorlevel%]
call ":x"
echo [%errorlevel%]
echo a & :x
echo b & ::x
(":x")
echo [end]
