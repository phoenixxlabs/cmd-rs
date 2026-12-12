@echo off
rem A closing bracket on its own, outside any block, ends the line: it and what follows are dropped.
)
) echo x
)echo y
echo a & )
echo b & ) & echo c
echo d & ) echo e
echo ---on
(echo ^)& echo ^) echo x& echo echo end)>on.bat
"%SUT%" /d /c on.bat
echo ---if
(echo @echo off& echo if 1==1 ^) else echo f& echo echo not reached)>bad.bat
"%SUT%" /d /c bad.bat
echo [%errorlevel%]
