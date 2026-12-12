@echo off
setlocal
set "shell=%~dp0target\release\cmd-rs.exe"
if not exist "%shell%" (
    echo Build cmd-rs first with cargo build --release. 1>&2
    exit /b 1
)
"%shell%" /session %*
exit /b %errorlevel%
