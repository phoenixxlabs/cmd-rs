@echo off
cd /
echo %errorlevel% %cd%
cd /windows
echo %errorlevel% %cd%
cd /d c:/windows/system32
echo %errorlevel% %cd%
cd -
echo %errorlevel% %cd%
cd ~
echo %errorlevel% %cd%
cd c:/users
echo %errorlevel% %cd%
cd nonexistent
echo %errorlevel%
cd
cd ..
cd
cd..
cd
cd\windows
cd
chdir system32
cd
cd "\program files"
cd
cd \program files
cd
cd c:
c:
cd \
cd
