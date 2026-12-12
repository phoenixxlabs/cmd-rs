@echo off
goto start
:find_dp0
set "dp0=%~dp0"
exit /b
:start
setlocal
call :find_dp0
if exist "%dp0%local-runtime.exe" (
  set "_prog=%dp0%local-runtime.exe"
) else (
  set "_prog=%ComSpec%"
  set PATHEXT=%PATHEXT:;.JS;=;%
)
rem npm shims use a failed jump to leave the batch before starting the child.
endlocal & goto #_undefined_# 2>NUL || title %ComSpec% & "%_prog%" /d /c echo "%dp0%module path\entry.js" %*
echo unexpected fallthrough
