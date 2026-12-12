@echo off
rem Carriage returns are not part of a batch line, wherever they are: a script saved with CR CR LF line
rem endings runs normally. The scripts are decoded from hex so that the bytes are exactly these.
>h1.txt echo 406563686f206f66660d0d0a6563686f20610d0d0a6563686f20620d630d0a696620313d3d3120280d0d0a6563686f20660d0d0a290d0d0a73657420563d780d790d0a6563686f205b2556255d0d0a676f746f2074686572650d0d0a6563686f20736b69707065640d0d0a3a74686572650d0d0a6563686f206c616e6465640d0d0a0d6563686f206c6561640d0a
>h2.txt echo 6563686f20610d0d0a406563686f20620d630d0a
certutil -f -decodehex h1.txt cr1.bat >nul
certutil -f -decodehex h2.txt cr2.bat >nul
call cr1.bat
echo [%errorlevel%]
"%SUT%" /d /c cr2.bat
