@echo off
rem Install per-user only. Stage and compare before touching the current executable.
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
set "SRC=%~dp0target\release\cmd-rs.exe"
if not defined LOCALAPPDATA exit /b 1
set "DST=%LOCALAPPDATA%\Programs\cmd-rs"
if not exist "%SRC%" exit /b 1
for %%F in ("%SRC%") do if %%~zF EQU 0 exit /b 1
if not exist "%DST%\" md "%DST%"
if not exist "%DST%\" exit /b 1
if exist "%DST%\cmd-rs.exe\" exit /b 1
rem A unique directory reserves the backup name for this install.
rem Two processes started within the same second can get the same random sequence.
set "RANDOM="
set "TRIES=0"
:reserve
set "WORK=%DST%\.upgrade-%RANDOM%-%RANDOM%"
if exist "%WORK%" goto collision
md "%WORK%" 2>nul && goto stagedir
if not exist "%WORK%" exit /b 1
:collision
set /a TRIES+=1 >nul
if %TRIES% LSS 16 goto reserve
echo Could not reserve an upgrade directory. 1>&2
exit /b 1
:stagedir
copy /b /y "%SRC%" "%WORK%\new.exe" >nul || goto failed
"%SystemRoot%\System32\fc.exe" /b "%SRC%" "%WORK%\new.exe" >nul || goto failed
if not exist "%DST%\cmd-rs.exe" goto publish
move /y "%DST%\cmd-rs.exe" "%WORK%\previous.exe" >nul || goto failed
:publish
move /y "%WORK%\new.exe" "%DST%\cmd-rs.exe" >nul || goto rollback
rem Only a published upgrade may retire a backup. A running image may still be locked.
if exist "%WORK%\previous.exe" ren "%WORK%\previous.exe" cmd-rs.retired.exe
rem Skip directory links and never remove a recovery copy named previous.exe.
for /f "delims=" %%D in ('dir /b /a:d-l "%DST%\.upgrade-*-*" 2^>nul') do (
  if exist "%DST%\%%D\cmd-rs.retired.exe" if not exist "%DST%\%%D\cmd-rs.retired.exe\" (
    del /q "%DST%\%%D\cmd-rs.retired.exe" 2>nul
    rd "%DST%\%%D" 2>nul
  )
)
rd "%WORK%" 2>nul
echo Installed "%DST%\cmd-rs.exe"
exit /b 0
:rollback
if not exist "%WORK%\previous.exe" goto failed
move /y "%WORK%\previous.exe" "%DST%\cmd-rs.exe" >nul || goto recovery
:failed
if exist "%WORK%\new.exe" del /q "%WORK%\new.exe" 2>nul
rd "%WORK%" 2>nul
echo Installation failed. 1>&2
exit /b 1
:recovery
echo Restore the previous executable from "%WORK%\previous.exe" 1>&2
exit /b 1
