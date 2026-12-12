@echo off
rem /Q stops commands being shown; ECHO itself still reports on, and still decides whether the prompt shows.
(echo echo in batch& echo echo)>loud.bat
(echo echo on& echo echo)>on.bat
(echo echo typed& echo echo)>in.txt
echo --- /q /c echo
"%SUT%" /d /q /c echo
echo --- /q /c loud.bat
"%SUT%" /d /q /c loud.bat
echo --- /q /k echo
"%SUT%" /d /q /k echo <nul
echo.
echo --- /q /k loud.bat
"%SUT%" /d /q /k loud.bat <in.txt
echo.
echo --- /q /k on.bat
"%SUT%" /d /q /k on.bat <in.txt
echo.
echo --- /q /k "echo off"
"%SUT%" /d /q /k "echo off" <in.txt
echo.
echo --- /q /k "echo on"
"%SUT%" /d /q /k "echo on" <in.txt
echo.
echo --- /k loud.bat
"%SUT%" /d /k loud.bat <in.txt
echo.
echo --- /q /c "echo & echo on & echo"
"%SUT%" /d /q /c "echo & echo on & echo"
echo --- /q /c "call loud.bat"
"%SUT%" /d /q /c "call loud.bat & echo"
echo --- /k "echo off & loud.bat"
"%SUT%" /d /k "echo off & loud.bat" <in.txt
echo.
echo --- end
