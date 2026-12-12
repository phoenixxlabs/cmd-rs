@echo off
rem What a pipe hands to the child shell on each side, seen through the blanks ECHO prints back.
echo ---1
echo x | (echo y )
echo ---2
echo x | ( echo y)
echo ---3
echo x | (@echo y & echo z)
echo ---4
echo x | (echo y & @echo z)
echo ---5
echo x | if 1==1 @echo y
echo ---6
echo x | @echo y
echo ---7
echo x | for %%i in (1) do @echo y
echo ---8
echo x | (
echo p
echo q
)
echo ---9
echo x | (echo y&echo z)
echo ---10
echo x | (echo y && echo z || echo w)
echo ---11
echo x | (echo y)>f1.txt
type f1.txt
echo ---12
echo x | echo y >f2.txt 2>&1
type f2.txt
echo ---13
echo x | (echo y >f3.txt)
type f3.txt
echo ---14
echo x | (echo y
echo z) >f4.txt
type f4.txt
echo ---15
echo x | if 1==1 (echo y) else echo z
echo ---16
echo x | for %%i in (1) do (echo y)
echo ---17
echo x | (for %%i in (1) do @echo y)
echo ---18
echo x | (@echo y)
echo ---19
echo x | @(echo y)
echo ---20
echo x | (echo y & (echo z))
echo ---21
echo y  1>a1.txt 2>&1
echo y  1>a2.txt
echo y >a3.txt 2>&1
echo y >a4.txt
echo y 1>a5.txt 2>&1
(echo y  1>a6.txt )
(echo y  1>a7.txt 2>&1 )
echo y   >a8.txt   2>&1
echo y 2>&1 >a9.txt
for %%f in (a1 a2 a3 a4 a5 a6 a7 a8 a9) do (<nul set /p =%%f=[& type %%f.txt)
echo ---22
echo x | echo y >c1.txt
echo x | echo y >c2.txt 2>&1
echo x | echo y 2>&1 >c3.txt
echo x | echo y>c4.txt 2>&1
echo x | (echo y >c5.txt 2>&1)
for %%f in (c1 c2 c3 c4 c5) do (<nul set /p =%%f=[& type %%f.txt)
echo ---23
echo x | if exist t.bat echo yes
echo x | if defined PATH echo yes
echo x | if 1 lss 2 echo yes
echo x | if errorlevel 0 echo yes
echo x | if /i not "a"=="b" echo yes
echo x | if 1==2 (echo no) else echo yes
echo ---24
echo x | for /l %%i in (1,1,2) do echo n=%%i
echo x | for /f "tokens=1,2 delims=," %%i in ("a,b") do echo %%i-%%j
echo x | for %%i in (a,b) do echo i=%%i
echo ---25
(echo one& echo two& echo three) | find "t"
(echo one& echo two& echo three) | find "t" | find "w"
echo one two| (set /p V=& call echo got %%V%%)
echo [%errorlevel%]
