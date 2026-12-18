@echo off
rem A caret ending the first word of a remark, or any label line, joins the next line.
rem ^
echo not shown 1
rem word^
echo not shown 2
rem two words ^
echo shown 1
rem doubled^^
echo shown 2
rem "quoted^
echo shown 3
:: comment ^
echo not shown 3
:: -----^
echo not shown 4
:: doubled ^^
echo shown 4
:label^
echo not shown 5
echo a& rem ^
echo not shown 6
if 1==1 rem ^
echo not shown 7
for %%i in (1) do rem x^
echo not shown 8
) stray ^
echo not shown 9
(
  rem ^
  echo not shown 10
  echo shown 5
  rem two words ^
  echo shown 6
  :: comment ^
  echo not shown 11
  echo shown 7
)
echo on
rem ^
echo joined
rem plain ^
@echo off
echo end
