@echo off
rem A batch file stopped by a syntax error takes the rest of its command line with it.
(echo @echo off& echo echo in bad& echo if)>bad.bat
(echo @echo off& echo call bad.bat& echo echo outer goes on)>outer.bat
echo --- 1
"%SUT%" /d /c "bad.bat & echo after"
echo [%errorlevel%]
echo --- 2
"%SUT%" /d /c "call bad.bat & echo after"
echo [%errorlevel%]
echo --- 3
"%SUT%" /d /c "outer.bat & echo after"
echo [%errorlevel%]
echo --- 4
"%SUT%" /d /c "for %%i in (1 2) do bad.bat"
echo [%errorlevel%]
echo --- 5
"%SUT%" /d /c "(bad.bat) & echo after"
echo [%errorlevel%]
echo --- 6
"%SUT%" /d /c "bad.bat && echo yes || echo no"
echo [%errorlevel%]
echo --- 7
"%SUT%" /d /c "bad.bat | more"
echo [%errorlevel%]
echo --- 8
call bad.bat
echo after call [%errorlevel%]
