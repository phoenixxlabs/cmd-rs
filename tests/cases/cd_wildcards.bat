@echo off
setlocal enabledelayedexpansion
md sub\deep other
>file.txt echo x
for %%p in (su* "su*" .\su* su*\ s?b\deep sub\de* sub\* o*er *) do (
  cd %%p
  echo [!errorlevel!] !cd:*t.d=!
  cd /d "%~dp0"
)
for %%p in (nosuch* fi* x*\sub su*\nosuch fi*\x) do cd %%p
pushd su*
cd
popd
pushd nosuch*
cd /d
cd /d ""
for %%d in (Q V) do if not exist %%d:\ (
  cd %%d:
  cd /d %%d:
  cd %%d:\x
  md %%d:\x
)
