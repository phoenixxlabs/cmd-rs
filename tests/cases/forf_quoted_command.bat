@echo off
rem The command of FOR /F goes through the quote rule of CMD /C
md "my dir"
>"my dir\tool.bat" echo @echo tool [%%~1] [%%~2]
for /f "delims=" %%i in ('""my dir\tool.bat" "an arg" two"') do echo 1 %%i
for /f "delims=" %%i in ('^""my dir\tool.bat" "an arg" "two"^"') do echo 2 %%i
for /f "usebackq delims=" %%i in (`""my dir\tool.bat" "an arg" two"`) do echo 3 %%i
for /f "delims=" %%i in ('"my dir\tool.bat"') do echo 4 %%i
for /f "delims=" %%i in ('"my dir\tool.bat" one') do echo 5 %%i
for /f "delims=" %%i in ('"my dir\tool.bat" "an arg"') do echo 6 %%i
for /f "delims=" %%i in ('"echo a & echo b"') do echo 7 %%i
for /f "delims=" %%i in ('echo "a b"') do echo 8 %%i
for /f "delims=" %%i in (' echo spaced ') do echo 9 [%%i]
