@echo off
echo after an operator& ::comment & echo not shown
echo second & :label & echo not shown
echo quiet & @:: comment
(echo in a block & :: the rest of the line )
echo still in it)
(
  echo one
  :a
  :b
  echo two
  :: first
  :: second is run as a command
  echo three
)
(
  :a
  @echo not a command
  :a
  (echo nor this)
)
echo a && :x
echo b && ::
echo [%errorlevel%]
1:
echo [%errorlevel%]
if 1==1 @:quiet
for %%b in ("(:x" "(echo x~:x" "if 1==1 :x" "for %%%%i in (1) do ::" "(:x~~echo y" "(" "(echo a") do call :run %%b
exit /b
:run
setlocal enabledelayedexpansion
set "text=%~1"
set lf=^


>sub.bat echo @echo off
for /f "delims=" %%n in ("!lf!") do rem
>>sub.bat (for /f "tokens=1,2,3 delims=~" %%p in ("!text!") do (echo %%p
if not "%%q"=="" echo %%q
if not "%%r"=="" echo %%r))
if "!text:~0,1!"=="(" >>sub.bat echo )
>>sub.bat echo echo after
"%SUT%" /d /c sub.bat
echo {!errorlevel!}
