@echo off
setlocal enabledelayedexpansion
rem A caret at the end of a line followed by an empty line gives a line feed.
set LF=^


echo [one!LF!two]
echo a ^

echo b
echo c^
d
echo e ^
 f
for /f "delims=" %%a in ("x!LF!y") do echo [%%a]
