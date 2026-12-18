@echo off
rem a letter that is no attribute must not turn into "everything"
>a.txt echo a
>b.txt echo b
attrib +h b.txt
for %%a in ("/a:z *.txt" "/az *.txt" "/a:hz *.txt" "/a:z- *.txt" "/q /a:d *" "/s /a:q *.txt") do (
  echo --- %%~a
  del %%~a
)
dir /b /a *.txt
del /a:h *.txt
dir /b /a *.txt
