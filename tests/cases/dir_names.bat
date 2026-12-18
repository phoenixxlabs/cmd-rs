@echo off
rem several names: which headings DIR prints, and what the totals count
md sub\deep
md empty
>a.txt echo a
>b.txt echo bb
>sub\in.txt echo in
>sub\deep\d.log echo d
for %%a in ("b.txt a.txt" "/on b.txt a.txt" "/w b.txt a.txt" "a.txt nosuch b.txt" "nosuch nosuch2" "sub\in.txt a.txt b.txt") do call :show %%a
for %%a in ("/s b.txt a.txt" "/s /on b.txt a.txt" "/s sub empty" "/s empty nosuch" "/s empty nosuch sub" "/b /s b.txt nosuch") do call :show %%a
rem wide columns do not count the brackets
for %%a in ("/w" "/d" "/w empty" "/d empty" "/w /s") do call :show %%a
md empty\abcdefghijklmnopqrstuvwxyzabcdefghijklm empty\b
for %%a in ("/w empty" "/d empty") do call :show %%a
for %%a in ("/a:x" "/a:v a.txt" "/a:q" "/a:hq-" "/a:d-") do call :show "/b" %%a
rem DIRCMD: its names count, and a bad switch ends it
for %%d in ("/b" "/b a.txt" "/zz" "/b /zz /s" "/a:q" "/b /zz") do (
  set DIRCMD=%%~d
  call :show "/o-n *.txt"
)
exit /b
:show
echo --- %~1 %~2
dir %~1 %~2 | findstr /v /c:"bytes free" /c:"Volume"
