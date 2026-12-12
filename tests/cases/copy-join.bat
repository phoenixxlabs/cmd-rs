@echo off
echo 5a5a1a7461696c0d0a>z.hex
md w
cd w
call :t copy a.txt+b.txt
call :t copy a.txt+b.txt c.out
call :t copy /b a.txt+b.txt c.out
call :t copy a.txt+b.txt /b c.out
call :t copy a.txt /b+b.txt c.out
call :t copy a.txt+b.txt c.out /b
call :t copy /a a.txt+b.txt c.out /b
call :t copy /b a.txt+b.txt c.out /a
call :t copy z.txt+a.txt c.out
call :t copy /b z.txt+a.txt c.out
call :t copy z.txt c.out
call :t copy /a z.txt c.out
call :t copy z.txt /a c.out
call :t copy z.txt c.out /a
call :t copy /b z.txt c.out /a
call :t copy /a a.txt c.out
call :t copy a.txt /a c.out /b
call :t copy a.txt+
call :t copy a.txt+,,
call :t copy /b a.txt+,,
call :t copy a.txt+ c.out
call :t copy a.txt+,, c.out
call :t copy z.txt+ c.out
call :t copy z.txt+,, c.out
call :t copy a.txt+ a.txt
call :t copy a.txt+,, a.txt
call :t copy a.txt+a.txt
call :t copy /b a.txt+a.txt
call :t copy a.txt+a.txt,,
call :t copy a.txt+b.txt a.txt
call :t copy /b a.txt+b.txt a.txt
call :t copy b.txt+a.txt a.txt
call :t copy b.txt+a.txt+z.txt a.txt
call :t copy z.txt+a.txt z.txt
call :t copy z.txt+ z.txt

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
