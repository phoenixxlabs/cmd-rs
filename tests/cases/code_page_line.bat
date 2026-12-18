@echo off
rem the code page text is written in is the one in use when its line was read
for /f "tokens=2 delims=:" %%c in ('chcp') do set old=%%c
chcp 437 >nul
>u.txt echo é
set /p x=<u.txt
chcp 65001 >nul& echo %x%
echo %x%
(
  chcp 437 >nul
  echo %x%
)
echo %x%
chcp 65001 >nul& for /f %%a in (u.txt) do echo %%a
for /f %%a in (u.txt) do echo %%a
chcp %old% >nul
