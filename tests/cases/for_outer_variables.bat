@echo off
rem inside a loop of its own a called label sees the variables of the loop that called it
>sub.bat echo @echo file [%%%%b]
>>sub.bat echo @for %%%%. in (.) do @echo file in a loop [%%%%b]
for %%b in (X Y) do (
  call :label
  call sub.bat
  echo back [%%b]
)
for %%b in (X) do for %%c in (Y) do call :two
exit /b
:label
echo [%%b]
if 1==1 echo [%%b]
for %%b in (inner) do echo [%%b]
for %%. in (.) do echo in a loop [%%b]
for /l %%i in (1,1,2) do echo %%b%%i
for %%. in (.) do set "v%%b=1"
set v
echo [%%b]
exit /b
:two
for %%. in (.) do echo %%b%%c
