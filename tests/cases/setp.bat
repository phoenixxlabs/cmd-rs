@echo off
set /p FIRST=Enter first:
echo.
echo got [%FIRST%]
set /p "SECOND=Quoted prompt: "
echo.
echo got [%SECOND%]
set /p THIRD="Prompt in quotes: "
echo.
echo got [%THIRD%]
set /p EMPTY=
echo [%errorlevel%] [%EMPTY%]
set /p FOURTH=
echo [%FOURTH%]
pause
set /p PAST=at-eof:
echo.
echo [%errorlevel%] [%PAST%]
set /p FROMFILE=<t.bat
echo [%FROMFILE%]
<nul set /p NUL=silent
echo.
echo [%errorlevel%]
