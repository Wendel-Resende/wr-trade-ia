@echo off
rem WR Trade IA - desativa a abertura automatica no login do Windows
reg delete "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v "WRTradeIA" /f
echo Abertura automatica DESATIVADA.
pause