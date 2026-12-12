@echo off
rem a & echo REM1
rem & echo REM2
rem >remfile.txt
if exist remfile.txt echo remfile-created
rem a ^
echo after-caret-rem
:: a label comment & echo no
echo end
