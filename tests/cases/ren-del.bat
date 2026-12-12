@echo off
echo 1>one.txt
echo 2>two.txt
echo 3>three.log
ren one.txt uno.txt
ren *.txt *.bak
dir /b
ren uno.bak "with space.bak"
ren "with space.bak" plain.bak
ren three.log four.*
dir /b
ren nosuch.x y.x
echo [%errorlevel%]
ren plain.bak two.bak
echo [%errorlevel%]
ren plain.bak sub\x.bak
echo [%errorlevel%]
rename two.bak deux.bak
dir /b
del deux.bak
del nosuch.file
echo [%errorlevel%]
del *.zzz
echo [%errorlevel%]
echo a>a.tmp
echo b>b.tmp
del *.tmp
dir /b
echo r>ro.txt
attrib +r ro.txt
del ro.txt
echo [%errorlevel%]
del /f ro.txt
echo h>hid.txt
attrib +h hid.txt
del hid.txt
del /ah hid.txt
dir /b /a
md sub
echo s>sub\s1.txt
echo s>sub\s2.txt
echo s>s0.txt
del /s /q s*.txt | sort
md emptydir
echo e>emptydir\e.txt
del /q emptydir
dir /b emptydir
erase plain.bak four.log
dir /b
del /z x
echo [%errorlevel%]
echo q>q1.txt
echo q>q2.txt
del q1.txt q2.txt
del "q1.txt"
dir /b
