@echo off
echo a>a.txt
echo b>b.txt
md sub
echo i>sub\inner.txt
md empty
echo ---1
dir sub *.txt
echo [%errorlevel%]
echo ---2
dir *.txt sub
echo ---3
dir nosuchdir\x
echo [%errorlevel%]
echo ---4
dir sub nosuch.zzz
echo [%errorlevel%]
echo ---5
dir nosuch.zzz sub
echo [%errorlevel%]
echo ---6
dir /s nosuch.zzz
echo [%errorlevel%]
echo ---7
dir /b /s nosuch.zzz
echo ---8
dir \nosuchdir_zz
echo ---9
dir /b *.txt sub\*.txt nosuch.q
echo ---10
dir nosuch1\nosuch2\x
echo [%errorlevel%]
dir nosuchdir\
echo [%errorlevel%]
dir /b nosuchdir\x
echo ---11
dir sub\nosuch
dir /b empty
echo [%errorlevel%]
dir empty\
dir /s /b empty
echo [%errorlevel%]
dir /a-d empty
echo [%errorlevel%]
dir /b /ad
echo ---12
dir sub nosuchdir\x
echo [%errorlevel%]
dir /b t.bat nosuchdir\x
dir /b nosuch.zzz t.bat
echo [%errorlevel%]
dir /b /s nosuch.zzz t.bat
dir /b t.bat T.BAT *.bat
dir /b sub\..\t.bat
dir /b /s sub\..\t.bat
echo ---13
dir /-c t.bat
dir /l /b T.BAT A.TXT
dir /x t.bat
dir /a /b
dir /ah /b
echo [%errorlevel%]
dir /zz
echo [%errorlevel%]
dir /o:x
dir /a:q
echo ---14
dir /s t.bat
dir /s /b *.bat sub
dir /s
dir /s /b
dir /s /b /ad
dir /s *.txt
echo ---15
echo main>s.txt
echo alt>s.txt:hidden
dir /r s.txt
dir /q t.bat | find /c "\"
dir .txt
dir /b a.* b.*
dir "a.txt" /b
dir /b sub\
dir /b .\sub\..\*.txt
