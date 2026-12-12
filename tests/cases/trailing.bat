@echo off
rem Blanks at the end of a line are part of the command. The scripts are written here, at run time, so
rem that no editor can trim them on the way.
(echo echo abc   )>s1.bat
(echo @echo abc   )>s2.bat
(echo echo abc   2^>nul)>s3.bat
(echo echo abc   2^>nul   )>s4.bat
(echo @^<nul echo abc   )>s5.bat
(echo ^<nul echo abc   )>s6.bat
(echo 2^>nul echo abc   )>s7.bat
(echo  2^>nul echo abc   )>s8.bat
(echo ^<nul set /p =trailing   )>s9.bat
(echo echo abc   ^>nul 2^>^&1   x   )>s10.bat
(echo ^>D1.txt echo abc   )>s11.bat
(echo set V=abc   )>s12.bat
(echo echo   )>s13.bat
(echo echo abc   ^& echo def   )>s14.bat
for %%n in (1 2 3 4 5 6 7 8 9 10 13 14) do call s%%n.bat >B%%n.txt
call s11.bat
call s12.bat
echo [%V%]
for %%n in (1 2 3 4 5 6 7 8 9 10 13 14) do for %%g in (B%%n.txt) do echo B%%n %%~zg
for %%g in (D1.txt) do echo D1 %%~zg
type B13.txt
type B10.txt
