@echo off
if 1==1 echo eq
if 1==2 (echo no) else echo else1
if not 1==2 echo not
if "a b"=="a b" echo quoted
if a==A (echo same) else echo case-differs
if /i a==A echo icase
if 5 equ 5 echo equ
if 5 neq 6 echo neq
if 5 lss 10 echo lss-num
if abc lss abd echo lss-str
if 10 gtr 9 echo gtr-num
if "10" gtr "9" (echo gtr-quoted) else echo quoted-compares-as-text
if 5 leq 5 echo leq
if 5 geq 5 echo geq
if 0x10 equ 16 echo hex
if 010 equ 8 echo octal
if -5 lss 3 echo negative
if /i abc equ ABC echo iequ
if abc equ ABC (echo no) else echo equ-case
if exist t.bat echo exists
if exist nosuch.file (echo no) else echo not-exists
if exist *.bat echo wildcard-exists
if not exist nosuch echo not-exist
if exist . echo dot-exists
if defined PATH echo defined
if defined NOSUCHVAR (echo no) else echo undefined
if not defined NOSUCHVAR echo notdef
cmd /c exit 3
if errorlevel 3 echo el3
if errorlevel 4 (echo no) else echo not-el4
if not errorlevel 4 echo not4
if errorlevel 1 if not errorlevel 4 echo between
if %errorlevel%==3 echo el-var
if cmdextversion 2 echo ext2
if cmdextversion 3 (echo no) else echo not-ext3
if 1==1 (
  echo multi
  echo line
) else (
  echo never
)
if 1==2 (
  echo never
) else if 2==2 (
  echo elseif
) else (
  echo never
)
if 1==1 if 2==2 echo both
if 1==1 (if 2==3 (echo no) else echo inner-else)
if 1==1 echo a & echo b
if 1==2 echo a & echo skipped-too
echo after
if "%NOSUCH%"=="" echo empty-var
if [%NOSUCH%]==[] echo brackets
if 1==1 (echo paren) else (echo no)
if 1 == 1 echo spaces
if   1==1   echo more-spaces
if 1==1 @echo at-sign
if not "a"=="b" (echo neg-block)
if exist "t.bat" (echo q-exists)
if 1==1 (echo x) & echo y
