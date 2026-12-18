@echo off
>a.txt echo a
>b.txt echo b
for %%c in ("/-y" "/y" "/y /-y" "/-y /y" "/v /-Y" "junk") do call :try %%c
set COPYCMD=/-y
copy /y a.txt b.txt
(echo n)|copy a.txt b.txt
type b.txt
exit /b
:try
set COPYCMD=%~1
echo --- %COPYCMD%
>b.txt echo b
copy a.txt b.txt <nul
type b.txt
>c.txt echo c
move c.txt b.txt <nul
type b.txt
del c.txt 2>nul
exit /b
