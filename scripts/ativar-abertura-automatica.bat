@echo off
rem WR Trade IA - abre a plataforma automaticamente quando o usuario faz login no Windows
reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v "WRTradeIA" /t REG_SZ /d "\"C:\WR\wr-trade-ia\scripts\WR Trade IA.bat\"" /f
echo Abertura automatica ATIVADA. A WR Trade IA abrira junto com o Windows.
pause