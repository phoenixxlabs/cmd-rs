@echo off
rem Y/N questions answered from a file or pipe: the answer is shown, only its first character counts,
rem and a leading blank makes it something else.
md d
echo a>a.txt & echo b>b.txt
for %%a in ("y" "Y" "yes" "yx" " y" "n" "no" "x y" "ja" "ye s" "all" "A" " a" "n y") do (
  echo x>d\x.txt
  (echo %%~a)>ans.txt
  del d <ans.txt
  if exist d\x.txt (echo del [%%~a] kept) else echo del [%%~a] deleted
  echo b>b.txt
  copy /-y a.txt b.txt <ans.txt
)
echo --- declined
echo x>d\x.txt
(echo n)>n.txt
(echo y)>y.txt
(echo maybe& echo y)>my.txt
del d <n.txt
echo [%errorlevel%]
del d <my.txt
echo [%errorlevel%]
echo x>d\x.txt
echo y| del d
echo [%errorlevel%]
echo x>d\x.txt
echo --- end of input
del d <nul
echo [%errorlevel%]
copy /-y a.txt b.txt <nul
echo [%errorlevel%]
md g
rd /s g <nul
echo [%errorlevel%]
del /p a.txt <nul
echo [%errorlevel%]
echo --- /q
"%SUT%" /d /q /c "del d" <n.txt
echo [%errorlevel%]
echo --- rd and del /p
md e
(echo q& echo n)>ans.txt
rd /s e <ans.txt
echo [%errorlevel%]
(echo q& echo y)>ans.txt
del /p d\x.txt <ans.txt
echo [%errorlevel%]
echo x>d\x.txt
echo x>d\y.txt
(echo n& echo y)>ans.txt
del /p d\*.txt <ans.txt
echo [%errorlevel%]
dir /b d
echo --- pause
pause <y.txt
pause <nul
