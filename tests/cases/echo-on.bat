echo hello
echo a & echo b
@echo quiet
if 1==1 echo yes
for %%i in (1 2) do echo %%i
echo x >f.txt
if 1==1 (
echo in
  echo in2
) else (
echo no
)
rem a comment
:label
echo a | find "a"
echo done
for %%i in (1 2) do @echo quiet %%i
if exist f.txt (echo one) else echo two
(echo solo)
echo a && echo b || echo c
echo x 2>nul 1>&2
if not defined NOPE if /i "a"=="A" echo nested
for /l %%n in (1,1,2) do (
  echo n=%%n
  if %%n==2 echo last
)
