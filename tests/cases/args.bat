@echo off
echo 0=[%0] 1=[%1] 2=[%2] 3=[%3] 4=[%4] 5=[%5]
echo all=[%*]
echo tilde=[%~1] [%~2] [%~3]
shift
echo shifted 1=[%1] 2=[%2] all=[%*]
shift /2
echo shifted2 1=[%1] 2=[%2] 3=[%3]
exit /b 7
