@echo off
setlocal enabledelayedexpansion
for %%c in ("echo x" "cd ." "set A=1" "ver" "dir /b t.bat" "type t.bat" "md zz" "rd zz" "copy t.bat c.tmp" "ren c.tmp d.tmp" "del d.tmp" "path" "prompt $p$g" "title x" "pushd ." "popd" "verify" "vol" "color 07" "rem x" "shift" "setlocal" "endlocal" "break" "assoc .txt" "if 1==1 rem" "call :sub" "date /t" "time /t" "cls" "mklink /?" "move t.bat t.bat") do (
  (call)
  %%~c >nul 2>nul
  set r1=!errorlevel!
  (call )
  %%~c >nul 2>nul
  echo %%~c: after-1 =^> !r1!, after-0 =^> !errorlevel!
)
goto :eof
:sub
exit /b
