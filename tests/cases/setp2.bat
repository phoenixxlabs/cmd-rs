@echo off
(echo one
echo two
echo three)>in.txt
(set /p A=&set /p B=&set /p C=)<in.txt
echo [%A%][%B%][%C%]
<in.txt (set /p D= & set /p E=)
echo [%D%][%E%]
>inner.bat (echo @echo off& echo set /p A=first:& echo set /p B=second:& echo echo.& echo echo [%%A%%][%%B%%])
type in.txt | "%SUT%" /d /c inner.bat
<nul set /p =no newline
echo.
set /p =prompt only<in.txt
echo.
echo [%errorlevel%]
set /p "Q=quoted: "<in.txt
echo.
echo [%Q%]
