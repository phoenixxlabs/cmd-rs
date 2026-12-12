echo x >nul 2>&1 y
echo x 2>nul >f.txt
echo x >f.txt  2>nul
cd >nul
cd>nul
>nul cd
echo>nul
echo x>f.txt y
for %%i in (a,b;c=d "e f") do rem
for /f "delims=" %%a in ('echo x') do rem
for /f %%a in (f.txt) do rem
for /f "usebackq" %%a in (`echo x`) do rem
if 1==1 @echo x
( @echo x )
(
@echo q
echo r
)
if 1==1 (@echo y) else @echo z
for %%i in (1) do (@echo quiet & echo loud)
IF EXIST t.bat REM
IF NOT ERRORLEVEL 1 REM
If Defined PATH Rem
IF /I a==A REM
FOR %%i IN (1) DO REM
For /L %%i In (1,1,1) Do Rem
FOR /F "tokens=1" %%i IN ("a b") DO REM
if a==b (rem x
) ELSE rem
if a==a (
rem y
) else (
rem z
)
if errorlevel 1 echo x
if not errorlevel 1 rem
if cmdextversion 1 rem
if a equ a rem
if 1 lss 2 rem
if "a b"=="a b" rem
(echo y  1>a6.txt )
echo y   >a8.txt   2>&1
echo y 2>&1 >a9.txt
for %%f in (a6 a8 a9) do type %%f.txt
echo a & @echo b
@echo c & echo d
echo a|find "a"
echo a   |   find "a"
(echo a&echo b)|find "b"
for /d %%d in (*) do echo %%d
for /r %%f in (*.zzz) do echo %%f
for /r . %%f in (*.zzz) do echo %%f
ECHO done
