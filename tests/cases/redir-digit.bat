@echo off
echo foo2>nul
echo foo 2>nul
echo a >f1.txt b
type f1.txt
echo 1>f2.txt
type f2.txt
echo x 1>f3.txt
type f3.txt
echo [%undefinedvar%] [%undefinedvar:~0,2%] [%undefinedvar:a=b%]
echo a>f4.txt&type f4.txt
>f5.txt echo pre
type f5.txt
echo one>f6.txt
echo two>>f6.txt
type f6.txt
(echo b1 & echo b2) >f7.txt
type f7.txt
type nofile.txt 2>f8.txt
type f8.txt
type nofile.txt >f9.txt 2>&1
type f9.txt
echo to-stderr 1>&2
find "two" <f6.txt
echo x >nul 2>&1
echo y 3>f10.txt
if exist f10.txt echo f10-made
>nul echo hidden
