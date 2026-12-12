@echo off
echo hello>a.txt
echo hello world, this is longer>"b file.txt"
md sub
echo x>sub\inner.txt
dir
dir /b
dir /b /s
dir /w
dir /a:d /b
dir nofile.xyz
echo [%errorlevel%]
dir /o:-s /b
dir /-c a.txt
dir /x
dir /s sub\..\*.txt
dir sub
dir /b sub a.txt
dir *.txt sub
dir /s /b *.txt
dir /l /b
dir /b .txt
dir /a /b
dir /a-d /b
dir /on /b
dir /o-n /b
dir /oe /b
dir /og /b
dir /z
echo [%errorlevel%]
dir /d
dir c:\windows\system32\drivers\etc\hosts
dir /b nosuchdir\
echo [%errorlevel%]
