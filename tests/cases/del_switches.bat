@echo off
rem a switch with more after its letter deletes nothing; one "-" after the slash is passed over
for %%s in ("/sq" "/Sq" "/qq" "/P-" "/s-" "/-a:" "/-ah" "/X" "/-X" "/--s" "/-" "/sq /zz" "/zz /sq") do (
  >a.txt echo a
  echo --- %%~s
  del %%~s a.txt
  call echo [%%errorlevel%%]
  if exist a.txt (echo kept) else echo gone
)
>a.txt echo a
del /-s a.txt >nul
if exist a.txt (echo kept) else echo gone
>b.txt echo b
attrib +h b.txt
del /-a b.txt
if exist b.txt (echo kept) else echo gone
del /a /-a b.txt
if exist b.txt (echo kept) else echo gone
del /-a /a b.txt
if exist b.txt (echo kept) else echo gone
>c.txt echo c
attrib +r c.txt
del /-f c.txt
if exist c.txt (echo kept) else echo gone
verify on/x
echo [%errorlevel%]
verify on /x
verify x/y
verify
start /d "" /b cmd /c cd
echo [%errorlevel%]
