@echo off
echo one>1.txt
echo two>2.txt
echo ---a
type 1.txt 2.txt
echo [%errorlevel%]
echo ---b
type 1.txt nosuch.txt 2.txt
echo [%errorlevel%]
echo ---c
type *.txt
echo [%errorlevel%]
echo ---d
type *.zzz
echo [%errorlevel%]
echo ---e
type nosuch.txt
echo [%errorlevel%]
echo ---f
type 1.txt 2>nul
echo ---g
type 1.txt 2.txt 2>nul
echo ---h
type
echo [%errorlevel%]
echo ---i
type sub_nosuch\x.txt
echo [%errorlevel%]
echo ---j
md d
type d
echo [%errorlevel%]
type "1.txt"
type 1.txt,2.txt
echo ---k
<nul set /p =abc>z.txt
copy /b z.txt+z.txt zz.txt >nul
copy z.txt+z.txt za.txt >nul
type za.txt
echo.
for %%f in (za.txt zz.txt) do echo %%~zf
copy /b za.txt+z.txt zb.txt >nul
type zb.txt
echo.
type zb.txt | find /c "abc"
type zb.txt >zc.txt
for %%f in (zb.txt zc.txt) do echo %%~zf
