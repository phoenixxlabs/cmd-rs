@echo off
echo first>one.dat
echo second>two.dat
echo keep>existing.txt
move /y *.dat existing.txt
echo status=%errorlevel%
type one.dat
type two.dat
type existing.txt
move /y *.dat new.txt
echo status=%errorlevel%
type one.dat
type two.dat
if exist new.txt type new.txt
