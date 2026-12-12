@echo off
set ZZA=1
set ZZB=two words
set "ZZC=quoted"
set ZZ
set ZZD=
set /a 1+2*3
echo.
set /a X=7/2, Y=X%%3, Z="X<<2"
echo.
echo %X% %Y% %Z%
set /a 0x10+010
echo.
set /a 1/0
echo [%errorlevel%]
set /a foo bar
echo [%errorlevel%]
set /a -5 %% 3, ~5, !0, (2+3)*4
echo.
set =x
echo [%errorlevel%]
set ZZE=a=b=c
echo %ZZE%
set ZZF= lead and trail
echo [%ZZF%]
set "ZZG=in quotes" ignored
echo [%ZZG%]
set ZZH="kept quotes"
echo [%ZZH%]
set zz
set ZZA=
set ZZA
echo [%errorlevel%]
set /a N=5
set /a N+=3, N*=2
echo %N%
set /a M=N^>^>1, K=N^&6, J=N^|1, I=N^^3
echo %M% %K% %J% %I%
set /a (1+2
echo [%errorlevel%]
set /a 08
echo [%errorlevel%]
set /a 2147483647+1
echo.
set /a UNDEFINEDVAR+1
echo.
set
