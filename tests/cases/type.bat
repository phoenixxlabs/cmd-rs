@echo off
echo first>a.txt
echo second>b.txt
type a.txt
type a.txt b.txt
type *.txt
type nosuch.txt
echo [%errorlevel%]
type a.txt nosuch.txt b.txt
echo [%errorlevel%]
type nosuch*.zzz
echo [%errorlevel%]
type "a.txt"
type a.txt>c.out
type c.out
<nul set /p =no newline>nonl.txt
type nonl.txt
echo.
type nonl.txt a.txt 2>nul
type nul
echo [%errorlevel%]
type .
echo [%errorlevel%]
