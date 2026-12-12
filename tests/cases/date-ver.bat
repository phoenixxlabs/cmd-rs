@echo off
echo [%date%]
date /t
time /t
ver
echo %cmdextversion%
verify
verify on
verify
verify off
verify maybe
echo [%errorlevel%]
vol
vol c:
break
title a test title
echo [%__CD__%]
if "%time:~2,1%"==":" echo time-has-colon
if %random% geq 0 echo random-ok
