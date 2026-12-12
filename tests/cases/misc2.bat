@echo off
verify maybe
echo [%errorlevel%]
verify maybe 2>nul
echo [%errorlevel%]
(call )
color zz >nul
echo [%errorlevel%]
assoc .nosuchext_zz
echo [%errorlevel%]
(call )
ftype nosuchtype_zz
echo [%errorlevel%]
echo ro>ro.txt
attrib +r ro.txt
del ro.txt
echo [%errorlevel%]
del ro.txt 2>nul
echo ---
del nosuch.zzz
echo [%errorlevel%]
attrib -r ro.txt
copy
echo [%errorlevel%]
copy 2>nul
md a/b
echo [%errorlevel%]
set /a 08
echo [%errorlevel%]
set /a 99999999999
echo [%errorlevel%]
set /a 1/0
echo [%errorlevel%]
set /a 1+
echo [%errorlevel%]
set /a (1
echo [%errorlevel%]
set /a 1 2
echo [%errorlevel%]
echo ---echo
echo;
echo,
echo:
echo.
echo(
echo
echo  off
echo
echo ON
@echo off
echo.on
echo=on
echo ;on
echo ---start
(call)
start "" /b cmd /c rem
echo [%errorlevel%]
start "" /b /wait cmd /c exit 4
echo [%errorlevel%]
echo ---late
set C=echo split works
for %%c in ("%C%") do %%~c
setlocal enabledelayedexpansion
!C! again
endlocal
"quoted nosuch" x
echo [%errorlevel%]
for /f %%a in (nosuchfile.zzz) do echo %%a
echo [%errorlevel%]
echo ---rem
(rem) all of this is a remark
echo still inside the block
)
(
rem& echo not run
echo after
)
rem>remfile.txt
if exist remfile.txt echo rem made a file
