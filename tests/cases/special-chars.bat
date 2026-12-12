@echo off
echo.
echo:
echo;
echo,
echo(
echo/
echo\
echo+
echo[
echo]
echo.text
echo:text
echo(text
echo;text
echo=text
echo "quoted & ampersand"
echo caret ^& ampersand
echo caret ^^ caret
echo less ^< greater ^> pipe ^|
echo percent %% sign
echo paren ( not special ) here
echo a^
b
echo continued ^
 line
echo "caret in ^ quotes"
echo trailing caret^^
echo    leading spaces kept
echo tab	inside
echo on
@echo off
echo off
echo ON
echo.on
echo  off
echo "on"
echo
echo equals=sign
echo comma,semi;colon
echo a&echo b&echo c
echo a&&echo b
echo first & echo second & echo third
   echo indented command
	echo tab-indented
@echo at-prefixed
@@echo double-at
echo unbalanced "quote & still quoted
echo done
;echo semicolon-prefix
,echo comma-prefix
=echo equals-prefix
echo 3>nul digit-three
echo text3 >nul
echo !bang! no delayed
echo a ^
& echo b
