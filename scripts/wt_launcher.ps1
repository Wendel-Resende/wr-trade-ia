# WR Trade IA - launcher de 1 clique
# Ordem: verifica MT5 (MCP nativo na porta 22346) -> abre o painel wt-ui.
# Se o MT5 nao estiver de pe, oferece abri-lo e espera o MCP responder.

$ErrorActionPreference = "Stop"
$Root   = "C:\WR\wr-trade-ia"
$Log    = Join-Path $Root "data\wt-launcher.log"
$Mt5Exe = "C:\Program Files\MetaTrader 5 Terminal\terminal64.exe"
$Port   = 22346

function Log([string]$m) {
  try {
    $dir = Split-Path $Log -Parent
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
    "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') $m" | Add-Content -Path $Log -Encoding UTF8
  } catch {}
}

Add-Type -AssemblyName System.Windows.Forms
function Msg([string]$texto, [string]$titulo) {
  [System.Windows.Forms.MessageBox]::Show($texto, $titulo, [System.Windows.Forms.MessageBoxButtons]::OK, [System.Windows.Forms.MessageBoxIcon]::Information) | Out-Null
}

function Test-McpPort {
  try {
    $c = New-Object System.Net.Sockets.TcpClient
    $iar = $c.BeginConnect("127.0.0.1", $Port, $null, $null)
    $ok = $iar.AsyncWaitHandle.WaitOne(1500)
    $c.Close()
    return $ok
  } catch { return $false }
}

Log "launcher iniciado"

# 1) MT5 de pe?
if (-not (Test-McpPort)) {
  $proc = Get-Process terminal64 -ErrorAction SilentlyContinue
  if (-not $proc) {
    Log "MT5 nao esta rodando"
    $r = [System.Windows.Forms.MessageBox]::Show(
      "O MetaTrader 5 nao esta aberto.`n`nEle e a fonte de dados e de execucao da plataforma.`n`nDeseja abri-lo agora?",
      "WR Trade IA",
      [System.Windows.Forms.MessageBoxButtons]::YesNo,
      [System.Windows.Forms.MessageBoxIcon]::Question)
    if ($r -eq [System.Windows.Forms.DialogResult]::Yes -and (Test-Path $Mt5Exe)) {
      Start-Process $Mt5Exe
      Log "MT5 iniciado pelo launcher"
    } else {
      Log "usuario nao abriu o MT5; saindo"
      exit 1
    }
  }
}

# 2) Esperar o MCP responder (MT5 logado + MCP ativo), ate 2 minutos
$espera = 0
while (-not (Test-McpPort) -and $espera -lt 120) {
  Start-Sleep -Seconds 3
  $espera += 3
  Log "aguardando MCP na porta $Port ($espera s)"
}

if (-not (Test-McpPort)) {
  Log "MCP nao respondeu em 120 s"
  Msg "O MetaTrader 5 nao liberou o MCP (porta $Port).`n`nVerifique se ele esta aberto e logado na sua conta, e se o MCP esta ativo nas configuracoes do terminal.`n`nDepois abra a WR Trade IA novamente." "WR Trade IA"
  exit 2
}
Log "MCP respondendo na porta $Port"

# 3) Abrir o painel: prefere o instalado (NSIS), senao o build do repositorio
$instalado = Join-Path $env:LOCALAPPDATA "WR Trade IA\wt-ui.exe"
$instalado2 = Join-Path $env:LOCALAPPDATA "WR Trade IA\WR Trade IA.exe"
$release   = Join-Path $Root "target\release\wt-ui.exe"
$exe = $null
foreach ($cand in @($instalado, $instalado2, $release)) {
  if (Test-Path $cand) { $exe = $cand; break }
}

if (-not $exe) {
  Log "painel nao encontrado (nem instalado nem release)"
  Msg "Nao encontrei o painel WR Trade IA instalado.`n`nExecute o instalador ou avise o agente Local." "WR Trade IA"
  exit 3
}

Log "abrindo painel: $exe"
Start-Process $exe
exit 0