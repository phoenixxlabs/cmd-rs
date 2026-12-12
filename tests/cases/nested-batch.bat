@echo off
echo(>child.bat @echo off
echo(>>child.bat echo child %%1
echo(>>child.bat set CHILDVAR=set-by-child
echo(>>child.bat exit /b 4
echo(>grand.cmd @echo off
echo(>>grand.cmd echo grand
echo(>>grand.cmd set A=1
call child.bat called
echo after-call [%errorlevel%] [%CHILDVAR%]
call grand.cmd
echo grand-el [%errorlevel%]
cmd /c child.bat sub
echo after-cmd [%errorlevel%]
call child called-again & echo same-line
echo(>noreturn.bat @echo off
echo(>>noreturn.bat echo in-noreturn
(call )
child.bat direct
echo NEVER-REACHED
