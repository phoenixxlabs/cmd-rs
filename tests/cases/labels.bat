@echo off
goto start
:start
echo start
goto UPPER
:upper
echo case-insensitive
goto withspace extra words
:withspace trailing text
echo label-with-trailing-text
goto :colon
   :colon
echo indented-label
goto dup
:dup
echo first-dup
goto after
:dup
echo second-dup
:after
goto back
:fwd
echo forward-then-back
goto end
:back
goto fwd
:end
goto
echo [%errorlevel%]
goto :eof extra
echo never
