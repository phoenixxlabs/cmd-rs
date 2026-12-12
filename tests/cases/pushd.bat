@echo off
md a\b
pushd a
if "%cd:~-2%"=="\a" echo in-a
pushd b
if "%cd:~-4%"=="\a\b" echo in-b
pushd | find /c "\"
popd
if "%cd:~-2%"=="\a" echo back-a
popd
if "%cd:~-3%"=="\sb" echo back-root
popd
echo [%errorlevel%]
pushd nosuchdir
echo [%errorlevel%]
pushd c:\windows
cd
popd
prompt $+$g
echo on
pushd a
echo x
@popd
@prompt $n$g$s$q$$$a$b$c$f$l$_next
echo y
@prompt
@echo off
pushd \
cd
popd
pushd ..
popd
if "%cd:~-3%"=="\sb" echo back-again
