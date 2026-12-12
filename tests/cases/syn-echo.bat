@echo off
for /f "tokens=1* delims=|" %%a in ('findstr /b "#" t.bat') do >>%%a echo(%%b
md w
cd w
for %%n in (01 02 03 04 05 06 07 08 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30) do if exist ..\#b%%n.bat (
  echo --- b%%n
  type ..\#b%%n.bat
  echo ...
  "%SUT%" /d  /c ..\#b%%n.bat p1 2>&1
  call echo [%%errorlevel%%]
)
goto :eof
#b01.bat|echo before
#b01.bat|if 1==1 )
#b01.bat|echo after
#b02.bat|@if 1==1 )
#b03.bat|@echo off
#b03.bat|if 1==1 )
#b04.bat|if 1==1 (
#b04.bat|  echo a
#b04.bat|  if x == ( echo b
#b04.bat|)
#b04.bat|echo after
#b05.bat|   if %OS%==x  ) trailing
#b06.bat|echo a & & echo b
#b07.bat|for %%i in (1) do
#b08.bat|if
#b09.bat|| echo x
#b10.bat|echo a >
#b11.bat|call :sub
#b11.bat|echo back
#b11.bat|goto :eof
#b11.bat|:sub
#b11.bat|if 1==1 )
#b12.bat|call ..\#b01.bat
#b12.bat|echo back in 12
#b13.bat|@echo off
#b13.bat|echo on
#b13.bat|if 1==1 )
#b14.bat|@prompt $g
#b14.bat|if 1==1 ) & echo more
#b16.bat|@(
#b16.bat|echo a
#b16.bat|if x == ( echo
#b16.bat|)
#b17.bat|@setlocal enabledelayedexpansion
#b17.bat|@set x=5
#b17.bat|@if !x!==5 ) %1 %%z
#b18.bat|echo off
#b18.bat|if 1==1 )
#b19.bat|@echo one & if 1==1 )
#b20.bat|@echo first
#b20.bat|@for %%i in (1 2) do if %%i==1 )
#b21.bat|@"%SUT%" /d /c "if 1==1 )"
#b21.bat|@echo [%errorlevel%]
#b22.bat|@if 1==1 (
#b22.bat|@echo x
#b22.bat|) else )
#b23.bat|@goto nosuch
#b24.bat|@if 1==1 ) >nul
#b25.bat|@echo "unbalanced & ) ( |
#b25.bat|@if "a==a ) echo
#b26.bat|@rem ) fine
#b26.bat|@echo ok ) fine
#b26.bat|@) & if a==a )
#b27.bat|@if 1==1 )	tab	and  spaces
#b28.bat|@if 1==1 ) 12345678901234567890123456789012345678901234567890123456789012345678901234567890 end
#b29.bat|@echo x & (
#b29.bat|@echo y
#b29.bat|@if a==a )
#b29.bat|@)
#b30.bat|@if a==a ) ^& %%%% "q" ^^
