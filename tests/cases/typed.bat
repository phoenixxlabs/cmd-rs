@echo off
rem Commands typed into the shell from a file rather than a keyboard. cmd shows every line it reads so
rem that the output looks like a console session, and says nothing about syntax errors.
rem The sessions are the #n| lines at the end of this file.
for /f "tokens=1* delims=|" %%a in ('findstr /b "#" t.bat') do >>in%%a.txt echo(%%b
echo --- 1
"%SUT%" /d /k rem <in#1.txt
echo.
call echo [%%errorlevel%%]
echo --- 2
"%SUT%" /d /k rem <in#2.txt
echo.
call echo [%%errorlevel%%]
echo --- 3
"%SUT%" /d /k rem <in#3.txt
echo.
call echo [%%errorlevel%%]
echo --- 4
"%SUT%" /d /k rem <in#4.txt
echo.
call echo [%%errorlevel%%]
echo --- 5
"%SUT%" /d /k rem <in#5.txt
echo.
call echo [%%errorlevel%%]
echo --- 6
"%SUT%" /d /k rem <in#6.txt
echo.
call echo [%%errorlevel%%]
echo --- 7
"%SUT%" /d /k rem <in#7.txt
echo.
call echo [%%errorlevel%%]
echo --- 8
"%SUT%" /d /k rem <in#8.txt
echo.
call echo [%%errorlevel%%]
echo --- 9
"%SUT%" /d /k rem <in#9.txt
echo.
call echo [%%errorlevel%%]
echo --- 10
"%SUT%" /d /k rem <in#10.txt
echo.
call echo [%%errorlevel%%]
echo --- 11
"%SUT%" /d /k rem <in#11.txt
echo.
call echo [%%errorlevel%%]
echo --- 12
"%SUT%" /d /k rem <in#12.txt
echo.
call echo [%%errorlevel%%]
echo --- 13
"%SUT%" /d /k rem <in#13.txt
echo.
call echo [%%errorlevel%%]
echo --- 14
"%SUT%" /d /k rem <in#14.txt
echo.
call echo [%%errorlevel%%]
echo --- 15
"%SUT%" /d /k rem <in#15.txt
echo.
call echo [%%errorlevel%%]
echo --- 16
"%SUT%" /d /q /k rem <in#16.txt
echo.
call echo [%%errorlevel%%]
echo --- 17
"%SUT%" /d /k rem <in#17.txt
echo.
call echo [%%errorlevel%%]
echo --- 18
"%SUT%" /d /k rem <in#18.txt
echo.
call echo [%%errorlevel%%]
echo --- 19
"%SUT%" /d /k rem <in#19.txt
echo.
call echo [%%errorlevel%%]
echo --- 20
"%SUT%" /d /k rem <in#20.txt
echo.
call echo [%%errorlevel%%]
echo --- 21
"%SUT%" /d /k rem <in#21.txt
echo.
call echo [%%errorlevel%%]
echo --- 22
"%SUT%" /d /k rem <in#22.txt
echo.
call echo [%%errorlevel%%]
echo --- 23
"%SUT%" /d /k rem <in#23.txt
echo.
call echo [%%errorlevel%%]
echo --- 24
"%SUT%" /d /q /k rem <in#24.txt
echo.
call echo [%%errorlevel%%]
echo --- 25
"%SUT%" /d /k rem <in#25.txt
echo.
call echo [%%errorlevel%%]
echo --- 26
"%SUT%" /d /k rem <in#26.txt
echo.
call echo [%%errorlevel%%]
echo --- 27
"%SUT%" /d /k rem <in#27.txt
echo.
call echo [%%errorlevel%%]
echo --- 28
"%SUT%" /d /k rem <in#28.txt
echo.
call echo [%%errorlevel%%]
echo --- 29
"%SUT%" /d /k rem <in#29.txt
echo.
call echo [%%errorlevel%%]
echo --- the last line has no line ending
(echo echo a)>part.txt
<nul set /p "=echo b">>part.txt
"%SUT%" /d /k rem <part.txt
echo.
echo --- nothing at all
"%SUT%" /d /k rem <nul
echo.
goto :eof
#1|echo hello
#1|ver
#1|cd
#2|echo a
#2|
#2|
#2|echo b
#2|   
#2|rem x
#3|if 1==1 (
#3|echo in
#3|echo block
#3|)
#3|echo after
#4|echo one ^
#4|two
#4|echo done
#5|nosuchcmd_zz
#5|if
#5|)
#5|echo %errorlevel%
#5|echo a & & echo b
#5|cd nosuchdir
#5|echo %errorlevel%
#6|echo off
#6|echo a
#6|(
#6|echo b
#6|)
#6|if
#6|echo
#6|echo on
#6|echo c
#7|@echo quiet
#7|@
#7|@rem
#7|:label
#7|) echo x
#7|echo next
#8|cmd /c exit 4
#8|exit
#9|exit /b 6
#9|echo not reached
#10|cmd /c exit 4
#10|exit /b
#10|echo not reached
#11|exit 9
#11|echo not reached
#12|(
#12|exit /b 3
#12|)
#12|echo not reached
#13|for %i in (1 2) do echo %i
#13|for %%i in (1) do echo x
#13|for %i in (1 2) do @echo %i
#14|set X=1
#14|echo %X% %NOSUCH% %
#14|set X=
#14|echo %X%
#15|goto nowhere
#15|:label
#15|call :label
#15|echo %errorlevel%
#16|echo
#16|echo a
#16|echo off
#16|echo
#16|echo x
#16|echo on
#16|echo y
#16|(
#16|echo z
#16|)
#17|prompt $g$g$s
#17|echo a
#17|prompt
#17|echo b
#18|pushd ..
#18|popd
#18|cd
#19|setlocal
#19|set Z=1
#19|endlocal
#19|echo %Z%
#20|echo abc | find "b"
#20|echo abc | find "z"
#20|echo %errorlevel%
#21|(
#21|echo a
#22|echo a>a.txt
#22|echo b>b.txt
#22|copy a.txt b.txt
#22|q
#22|y
#22|type b.txt
#23|md d
#23|echo a>d\a.txt
#23|del d
#23|n
#23|dir /b d
#23|del d
#23|y
#23|dir /b d
#24|md d
#24|echo a>d\a.txt
#24|del d
#24|n
#24|echo next
#25|pause
#25|xecho after
#26|set /p V=Name: 
#26|SampleName
#26|echo [%V%]
#27|echo a ^
#27|
#27|echo b
#28|cmd /c exit 5
#28|if
#28|echo %errorlevel%
#29|echo a & )
#29|echo b & ) & echo c
#29|)echo y
#29|echo end
