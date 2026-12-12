@echo off
<nul set /p =  two leading
echo ]
<nul set /p "=  quoted whole"
echo ]
<nul set /p ="  quoted value"
echo ]
<nul set /p X=   "  both"
echo ]
<nul set /p X==eq
echo ] [%errorlevel%]
<nul set /p X="unclosed
echo ]
<nul set /p X="a"b"c
echo ]
<nul set /p "X=trailing in quotes   "
echo ]
<nul set /p X="  "
echo ]
<nul set /p X= "q" tail
echo ]
<nul set /p X=a "q" tail
echo ]
<nul set /p X
echo ] [%errorlevel%]
<nul set /p
echo ] [%errorlevel%]
<nul set /p "X"
echo ] [%errorlevel%]
<nul set /p =
echo ] [%errorlevel%]
(echo.)>one.txt
set /p Y=empty line: <one.txt
echo ] [%errorlevel%] [%Y%]
set Y=old
set /p Y=empty line: <one.txt
echo ] [%errorlevel%] [%Y%]
set /p X=mid   <nul 2>nul
echo ]
(echo   padded answer  )>two.txt
set /p Z=<two.txt
echo [%Z%]
set /p "Z= =x"<two.txt
echo ] [%errorlevel%]
