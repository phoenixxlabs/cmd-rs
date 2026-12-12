@echo off
echo a | find "a"
echo abc | find "x"
echo [%errorlevel%]
(echo zeta & echo alpha & echo mid) | sort
echo one>f.txt
echo two>>f.txt
echo three>>f.txt
type f.txt | find /c /v ""
type f.txt | find "t" | sort /r
dir /b f.txt | find "f"
echo piped | cmd /c "set /p V= & call echo got %%V%%"
echo x | (find "x")
echo y | (find "y" & echo after-find)
type f.txt | findstr /n "^"
sort < f.txt | find "o"
echo left | echo right
echo a | find "a" >out.txt
type out.txt
echo b 2>&1 | find "b"
type nosuch.txt 2>&1 | find /c "cannot"
for %%i in (1 2) do echo line%%i | find "line"
if 1==1 echo in-if | find "in"
echo done | find "done" && echo and-after-pipe
echo fail | find "zzz" || echo or-after-pipe
echo quoted "a | b" | find "|"
set PV=pipevar
echo %PV% | find "pipe"
echo caret ^| not a pipe
echo trailing space | findstr /r "space $"
(echo block1) | (findstr "^")
