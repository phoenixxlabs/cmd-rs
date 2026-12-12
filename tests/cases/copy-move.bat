@echo off
echo one>a.txt
echo two>b.txt
copy a.txt c.txt
copy a.txt+b.txt d.txt
type d.txt
copy *.txt sub
md out
copy *.txt out
copy a.txt out\
move c.txt out
move b.txt renamed.txt
ren a.txt *.bak
dir /b
del out\*.txt
dir /b out
rd /s /q out
del /q *.*
dir /b
echo x>p.txt
copy p.txt q.txt >nul
copy /y p.txt q.txt
copy /b p.txt+q.txt r.bin
for %%f in (r.bin) do echo %%~zf
copy nul empty.txt
for %%f in (empty.txt) do echo %%~zf
copy p.txt p.txt
echo [%errorlevel%]
copy p.txt nosuchdir\x.txt
echo [%errorlevel%]
md d1
move p.txt d1
move d1 d2
dir /b d2
move q.txt d2\new.txt
move /y r.bin empty.txt
dir /b
copy d2 d3
copy d2\*.txt *.bak
dir /b
