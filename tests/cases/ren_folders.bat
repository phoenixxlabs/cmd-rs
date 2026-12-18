@echo off
md sub
md sub\deep
md other
>a.txt echo a
>sub\in.txt echo in
rem a wildcard renames files, never folders
ren s* z*
echo [%errorlevel%]
ren sub\* *.bak
echo [%errorlevel%]
ren a* *.q
echo [%errorlevel%]
ren nosuch* z
dir /b /s /a | find /v "t.bat"
ren sub z
ren other\ more
dir /b /ad
