@echo off
rem CALL returns ERRORLEVEL, not what the last command made of itself
call :fails_then_echo && echo ok || echo failed
call :fails_then_eof && echo ok || echo failed
call :fails_then_exit && echo ok || echo failed
call :clears && echo ok || echo failed
call :compound && echo ok || echo failed
cmd /c exit 3
call :eof && echo ok || echo failed
>sub.bat echo @cmd /c exit 4
>>sub.bat echo @echo hi
call sub.bat && echo ok || echo failed [%errorlevel%]
cmd /c sub.bat && echo ok || echo failed
>sub.bat echo @cmd /c exit 4
call sub.bat && echo ok || echo failed
rem what cmd /c returns when EXIT /B leaves commands behind it
for %%b in ("exit /b 1" "exit /b 1 & rem" "(exit /b 1 & echo no)" "if 1==1 exit /b 2" "exit /b 2 || echo no" "exit /b 2 && echo no" "for %%%%i in (1) do (exit /b 3 & echo no)" "call exit /b 4 & echo no") do call :code %%b
exit /b
:code
>sub.bat echo @%~1
"%SUT%" /d /c sub.bat
echo %errorlevel%: %1
exit /b
:fails_then_echo
cmd /c exit 3
echo still here
exit /b
:fails_then_eof
cmd /c exit 3
goto :eof
:fails_then_exit
cmd /c exit 3
exit /b & echo no
:clears
cmd /c exit 3
exit /b 0
:compound
exit /b 4 & echo no
