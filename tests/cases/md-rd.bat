@echo off
md one
md two three
md deep\er\est
md "with space"
dir /b /ad
md one
echo [%errorlevel%]
md one four
echo [%errorlevel%]
dir /b /ad
rd one
rd two three
rd deep
echo [%errorlevel%]
rd deep || echo rd-failed [%errorlevel%]
rd /s /q deep
rd "with space"
rd nosuch
rd /q four
dir /b /ad
md x\y
echo f>x\y\file.txt
echo f>x\top.txt
rd /s /q x
if exist x echo still-there
mkdir mk1
rmdir mk1
md a/b
dir /b /ad
rd /s /q a
rd t.bat
echo [%errorlevel%]
md sub
rd /x sub
echo [%errorlevel%]
rd sub
md .\rel\path
rd /s/q rel
dir /b /ad
echo [%errorlevel%]
