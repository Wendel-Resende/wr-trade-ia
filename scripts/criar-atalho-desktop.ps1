$ws = New-Object -ComObject WScript.Shell
$desk = [Environment]::GetFolderPath('Desktop')
$lnk = $ws.CreateShortcut((Join-Path $desk 'WR Trade IA.lnk'))
$lnk.TargetPath = 'C:\WR\wr-trade-ia\scripts\WR Trade IA.bat'
$lnk.WorkingDirectory = 'C:\WR\wr-trade-ia'
$lnk.IconLocation = 'C:\WR\wr-trade-ia\crates\wt-ui\icons\icon.ico,0'
$lnk.Description = 'Abre o MT5 (se preciso) e o painel WR Trade IA'
$lnk.Save()
Write-Host ('criado: ' + (Join-Path $desk 'WR Trade IA.lnk'))