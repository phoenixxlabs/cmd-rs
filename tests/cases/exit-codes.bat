@echo off
setlocal enabledelayedexpansion
rem `cmd /c script` exits with what the last command returned, which is not always ERRORLEVEL.
rem The scripts are the #n| lines at the end of this file.
for /f "tokens=1* delims=|" %%a in ('findstr /b "#" t.bat') do >>e%%a.bat echo %%b
for %%n in (1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36) do (
  "%SUT%" /d /c e#%%n.bat
  echo %%n: !errorlevel!
)
echo ---
"%SUT%" /d /c "cmd /c exit 3 & exit"
echo [%errorlevel%]
"%SUT%" /d /c "(call) & exit"
echo [%errorlevel%]
"%SUT%" /d /c "cmd /c exit 3 & echo x"
echo [%errorlevel%]
"%SUT%" /d /c "exit /b 9"
echo [%errorlevel%]
"%SUT%" /d /c "cmd /c exit 3 & rem"
echo [%errorlevel%]
"%SUT%" /d /c exit 12
echo [%errorlevel%]
"%SUT%" /d /c "if"
echo [%errorlevel%]
"%SUT%" /d /c "nosuchcommand_zz" 2>nul
echo [%errorlevel%]
"%SUT%" /d /c "echo a| find "b""
echo [%errorlevel%]
"%SUT%" /d /c "cd nosuchdir_zz" 2>nul
echo [%errorlevel%]
echo cmd /c exit 5| "%SUT%" /q /d >nul
echo [%errorlevel%]
(echo cmd /c exit 5& echo echo x)| "%SUT%" /q /d >nul
echo [%errorlevel%]
exit /b
#1|@echo off
#1|cmd /c exit 3
#1|exit /b
#2|@echo off
#2|cmd /c exit 3
#2|echo x
#3|@echo off
#3|cmd /c exit 3
#4|@echo off
#4|nosuchcmd 2>nul
#5|@echo off
#5|cmd /c exit 3
#5|goto :eof
#6|@echo off
#6|cmd /c exit 3
#6|rem x
#7|@echo off
#7|cmd /c exit 3
#7|if 1==2 echo x
#8|@echo off
#8|cmd /c exit 3
#8|set X=1
#9|@echo off
#9|cmd /c exit 3
#9|call :s
#9|goto :eof
#9|:s
#9|exit /b 0
#10|@echo off
#10|cmd /c exit 3
#10|call :s
#10|exit /b
#10|:s
#10|exit /b 5
#11|@echo off
#11|dir nosuch.zzz >nul 2>nul
#12|@echo off
#12|cd nosuchdir 2>nul
#13|@echo off
#13|rd nosuchdir 2>nul
#14|@echo off
#14|(cmd /c exit 3)
#15|@echo off
#15|cmd /c exit 3 & echo x
#16|@echo off
#16|for %%i in (1) do cmd /c exit 3
#17|@echo off
#17|if 1==1 cmd /c exit 3
#18|@echo off
#18|echo x | find "y"
#19|@echo off
#19|cmd /c exit 3
#19|setlocal
#20|@echo off
#20|cmd /c exit 3
#20|:label
#21|@echo off
#21|cmd /c exit 3
#21|exit
#22|@echo off
#22|cmd /c exit 3
#22|echo x
#22|exit
#23|@echo off
#23|(call)
#23|exit
#24|@echo off
#24|exit /b 7
#25|@echo off
#25|call :s
#25|echo [%errorlevel%]
#25|exit /b
#25|:s
#25|cmd /c exit 6
#26|@echo off
#26|call :s
#26|:s
#26|if "%1"=="" call :s x
#26|exit /b 4
#27|@echo off
#27|goto
#27|echo not reached
#28|@echo off
#28|cmd /c exit 3
#28|call e#24.bat
#29|@echo off
#29|cmd /c exit 3
#29|for %%i in () do rem
#30|@echo off
#30|cmd /c exit 3
#30|for %%i in (1 2) do if %%i==1 cmd /c exit 4
#31|@echo off
#31|for /l %%i in (1,1,3) do cmd /c exit %%i
#32|@echo off
#32|for /f %%i in ("a") do cmd /c exit 6
#33|@echo off
#33|cmd /c exit 3
#33|for /f %%i in (nosuchfile_zz) do rem
#34|@echo off
#34|cmd /c exit 3
#34|for /f %%i in ("") do rem
#35|@echo off
#35|(for /f %%i in ('echo.') do echo %%i) || echo nothing came back
#35|(for /f %%i in ('echo word') do echo %%i) || echo not printed
#36|@echo off
#36|for %%i in (1) do for %%j in (1 2) do cmd /c exit %%j
