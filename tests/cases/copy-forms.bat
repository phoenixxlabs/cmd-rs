@echo off
echo 5a5a1a7461696c0d0a>z.hex
md w
cd w
call :t copy a.txt+nosuch.txt c.out
call :t copy nosuch.txt+a.txt c.out
call :t copy nosuch.txt+nosuch2.txt c.out
call :t copy nosuch.txt+
call :t copy nosuch.txt c.out
call :t copy sub\s.txt+
call :t copy sub\s.txt+a.txt
call :t copy sub\s.txt+,,
call :t copy *.txt all.out
call :t copy /b *.txt all.out
call :t copy *.txt+sub\s.txt all.out
call :t copy a.txt+*.txt all.out
call :t copy a.txt+b.txt sub
call :t copy a.txt+b.txt *.out
call :t copy *.txt *.out
call :t copy a.txt+*.zzz c.out
call :t copy *.zzz+a.txt c.out
call :t copy *.zzz c.out
call :t copy a.txt b.txt c.out
call :t copy
call :t copy a.txt+b.txt+z.txt c.out
call :t copy a.txt + b.txt c.out
call :t copy a.txt +b.txt c.out
call :t copy a.txt+ b.txt c.out
call :t copy a.txt+b.txt+ c.out
call :t copy +a.txt c.out
call :t copy a.txt++b.txt c.out
call :t copy a.txt nul
call :t copy nul c.out
call :t copy nul+a.txt c.out
call :t copy a.txt+nul c.out
call :t copy a.txt c.out /v
call :t copy /n /z /d /l a.txt c.out
call :t copy /q a.txt c.out
call :t copy a.txt sub\
call :t copy a.txt nosuchdir\
call :t copy a.txt+b.txt nosuchdir\
call :t copy a.txt nosuchdir\x.out
call :t copy sub
call :t copy sub c.out
call :t copy sub\ c.out
call :t copy a.txt .
call :t copy a.txt a.txt
call :t copy a.txt A.TXT
call :t copy sub\s.txt
call :t copy a.txt+b.txt sub\
call :t copy a.txt,b.txt
call :t copy a.txt;c.out
call :t copy "a.txt"+"b.txt" "c d.out"

goto :eof
:t
call :reset
echo --- %*
%*
echo [%errorlevel%]
for %%f in (a.txt b.txt z.txt s.txt *.out sub\*) do if exist %%f echo   %%f=%%~zf
exit /b
:reset
del /q *.out *.txt 2>nul
rd /s /q sub 2>nul
md sub
>a.txt echo AAA
>b.txt echo BBBB
>sub\s.txt echo SSSSS
certutil -f -decodehex ..\z.hex z.txt >nul
exit /b
