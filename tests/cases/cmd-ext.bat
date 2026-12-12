@echo off
rem In a .cmd script SET, PATH and PROMPT reset ERRORLEVEL on success; in a .bat they leave it alone.
rem Which rule applies is decided by the script that was started first.
(
echo @echo off
echo ^(call^)
echo set A=1
echo echo set:%%errorlevel%%
echo ^(call^)
echo path %%path%%
echo echo path:%%errorlevel%%
echo ^(call^)
echo prompt $p$g
echo echo prompt:%%errorlevel%%
echo ^(call^)
echo call inner.bat
echo echo inner:%%errorlevel%%
)>outer.cmd
(
echo @echo off
echo set B=1
)>inner.bat
"%SUT%" /d /c outer.cmd
echo ---
(call)
call outer.cmd
echo ---
(call)
outer.cmd
