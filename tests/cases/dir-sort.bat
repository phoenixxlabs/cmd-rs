@echo off
rem Sorted listings. cmd's sort is not stable: entries that compare equal come out in the order the
rem C runtime's quicksort leaves them, and that order is part of what scripts see.
md s1
cd s1
echo a>a.txt
echo bb>"b file.txt"
md sub
for %%o in (g s e -n n -g ge gs) do (echo ---o%%o & dir /o%%o)
echo ---wide
dir /o /w
dir /w
dir /d
cd ..
md s2
cd s2
for %%n in (m k z a q c x e s b y d w f u g t h r i p j o l n v) do echo x>%%n.t
echo yy>B.u
echo yy>a.U
echo yyy>_x.t
echo yyy>-x.t
echo yyy>1x.t
echo a much longer file>t.bat
for %%o in (n -s e en -e s g-s g gn -g ge-s -n-e) do (echo ---o%%o & dir /o%%o /b)
echo ---long
dir /os
dir /o-g /w
dir /oe /d
dir /w
dir /d
cd ..
md s3
cd s3
for %%n in (aa bbbb cc dddddd e ff ggg) do echo x>%%n.t
dir /w
dir /d
for %%n in (h i j k l m n o p q r s t u) do echo x>%%n.t
dir /w
dir /d
for %%o in (g e s "" -g) do (echo ---o%%~o & dir /o%%~o /b)
cd ..
md s4
cd s4
for %%n in (1 2 3 4 5 6 7 8 9) do echo x>f%%n.txt
for %%o in (g e s -s) do (echo ---o%%o & dir /o%%o)
for %%n in (a b c d e f g h) do md d%%n
for %%o in (g -g e s ge) do (echo ---o%%o & dir /o%%o)
dir /ad /og
dir /a-d /oe /w
