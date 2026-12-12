@echo off
path
path c:\windows\system32;c:\windows
path
path ;
path
path c:\windows\system32;c:\windows
prompt
assoc .txt
assoc .nosuchext
echo [%errorlevel%]
ftype txtfile
ftype nosuchtype
echo [%errorlevel%]
color zz >nul
echo [%errorlevel%]
color 00
echo [%errorlevel%]
start /b /wait cmd /c exit 5
echo [%errorlevel%]
start "" /b /wait cmd /c echo started
"%SUT%" /c "echo quoted command"
"%SUT%" /c echo plain command
"%SUT%" /c "echo a" ^& echo b
"%SUT%" /s /c "echo stripped"
"%SUT%" /c ""cmd.exe" /c echo inner"
"%SUT%" /q /c echo quiet
"%SUT%" /c exit /b 6
echo [%errorlevel%]
"%SUT%" /v:on /c "set Q=1&echo !Q!"
"%SUT%" /e:off /c "echo %cmdextversion%"
echo exit code test
ipconfig/? | find /c "ipconfig"
where/q cmd
echo [%errorlevel%]
exit 12
