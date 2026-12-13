#!/usr/bin/env python3
"""Medição de memória, vazão e latência de processamento do replay do livro.

Executa `wt_livro replay` sobre uma gravação do livro amostrando a memória
de trabalho do processo (Windows: GetProcessMemoryInfo) e combina com as
medições que o próprio replay grava no relatório (tempo por evento) e com a
carga descrita pela gravação (negócios, atualizações de profundidade,
duração da sessão).

Limites de fila declarados: o replay processa linha a linha (sem fila além
da linha atual); o livro guarda apenas o estado vivo (níveis por lado) e o
buffer de diffs durante ressincronização é limitado pela própria fita.

Uso:
    python scripts/binance_livro_medicao.py --raw data\\binance\\livro-<sessao>\\fita-raw.jsonl
"""
from __future__ import annotations

import argparse
import ctypes
import ctypes.wintypes as wt
import json
import subprocess
import sys
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_LIVRO = BASE / "target" / "debug" / ("wt_livro.exe" if sys.platform == "win32" else "wt_livro")


class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    # Layout exato do Win64: 2 DWORDs + 8 SIZE_Ts (72 bytes).
    _fields_ = [
        ("cb", wt.DWORD),
        ("PageFaultCount", wt.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


def amostra_memoria(pid: int):
    """(working_set, peak_working_set) em bytes; None fora do Windows."""
    if sys.platform != "win32":
        return None
    PROCESS_QUERY_INFORMATION = 0x0400
    PROCESS_VM_READ = 0x0010
    kernel32 = ctypes.windll.kernel32
    psapi = ctypes.windll.psapi
    kernel32.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
    kernel32.OpenProcess.restype = wt.HANDLE
    psapi.GetProcessMemoryInfo.argtypes = [wt.HANDLE, ctypes.POINTER(PROCESS_MEMORY_COUNTERS), wt.DWORD]
    psapi.GetProcessMemoryInfo.restype = wt.BOOL
    h = kernel32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, pid)
    if not h:
        return None
    try:
        pmc = PROCESS_MEMORY_COUNTERS()
        pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS)
        if psapi.GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb):
            return pmc.WorkingSetSize, pmc.PeakWorkingSetSize
        return None
    finally:
        kernel32.CloseHandle(h)


def contar_linhas(raw: Path):
    tipos = {"snapshot": 0, "depth": 0, "trade": 0, "ignorado": 0}
    total = 0
    with open(raw, encoding="utf-8") as f:
        for line in f:
            if not line.strip():
                continue
            total += 1
            t = json.loads(line).get("tipo", "?")
            tipos[t] = tipos.get(t, 0) + 1
    return total, tipos


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--raw", required=True)
    parser.add_argument("--amostra-ms", type=int, default=5,
                        help="intervalo de amostragem de memória")
    parser.add_argument("--repeticoes", type=int, default=30,
                        help="execuções do replay para amostrar o pico de "
                             "memória (cada execução é determinística)")
    args = parser.parse_args()
    raw = Path(args.raw)
    if not raw.exists():
        print(f"arquivo não encontrado: {raw}", file=sys.stderr)
        return 2
    pasta = raw.parent

    total, tipos = contar_linhas(raw)
    captura = {}
    meta_path = pasta / "captura.json"
    if meta_path.exists():
        try:
            captura = json.loads(meta_path.read_text(encoding="utf-8"))
        except Exception:
            captura = {}

    # Saída do replay em arquivo (não em pipe): a amostragem de memória não
    # pode competir com a leitura do pipe, senão o replay trava escrevendo.
    # O replay é curto (~0,1 s nesta carga), então as execuções se repetem
    # para amostrar o pico de memória com tempo útil.
    saida_tmp = pasta / "medicao-replay-saida.jsonl"
    pico = 0
    amostras = 0
    duracoes_ms = []
    for _ in range(max(1, args.repeticoes)):
        with open(saida_tmp, "w", encoding="utf-8") as arq:
            proc = subprocess.Popen(
                [str(APP_LIVRO), "replay", "--raw", str(raw), "--quadros-every", "50"],
                stdout=arq, stderr=subprocess.PIPE)
            t0 = time.monotonic()
            while proc.poll() is None:
                m = amostra_memoria(proc.pid)
                if m:
                    pico = max(pico, m[0])
                    amostras += 1
                time.sleep(args.amostra_ms / 1000)
            duracoes_ms.append((time.monotonic() - t0) * 1000)
            proc.wait()
    saida = saida_tmp.read_text(encoding="utf-8")
    duracao_replay_s = duracoes_ms[-1] / 1000
    if proc.returncode != 0:
        print(f"replay falhou ({proc.returncode}): {proc.stderr.decode('utf-8', 'replace')[:300]}",
              file=sys.stderr)
        return 1

    relatorio = None
    for line in saida.splitlines():
        if line.strip():
            v = json.loads(line)
            if v.get("tipo") == "relatorio":
                relatorio = v
    if relatorio is None:
        print("replay sem relatório", file=sys.stderr)
        return 1

    # Coleta e fechamento são tempos distintos: duracao_coleta_ms vai do
    # início até o FIM DA COLETA (fim_coleta_ms da fita/metadados, não o
    # fechamento do socket); duracao_fechamento_ms é o encerramento à parte.
    inicio_ms = captura.get("inicio_ms")
    fim_coleta_ms = captura.get("fim_coleta_ms")
    duracao_coleta_ms = None
    if inicio_ms is not None and fim_coleta_ms is not None:
        duracao_coleta_ms = fim_coleta_ms - inicio_ms
    elif captura.get("duracao_ms") is not None:
        # Legado sem fim_coleta: desconta o fechamento medido à parte.
        duracao_coleta_ms = captura["duracao_ms"] - captura.get("fechamento_ms", 0)
    duracao_fechamento_ms = captura.get("fechamento_ms")
    vazao_gravacao = (total * 1000 / duracao_coleta_ms) if duracao_coleta_ms else None
    resultado = {
        "carga_descrita": {
            "sessao": pasta.name,
            "duracao_coleta_ms": duracao_coleta_ms,
            "duracao_fechamento_ms": duracao_fechamento_ms,
            "duracao_total_ms": captura.get("duracao_ms"),
            "linhas": total,
            "negocios": tipos.get("trade", 0),
            "atualizacoes_profundidade": tipos.get("depth", 0),
            "snapshots": tipos.get("snapshot", 0),
            "vazao_gravacao_msg_s": round(vazao_gravacao, 1) if vazao_gravacao else None,
        },
        "memoria": {
            "pico_working_set_mb": round(pico / 1024 / 1024, 1) if pico else None,
            "amostras": amostras,
            "intervalo_amostra_ms": args.amostra_ms,
            "repeticoes": max(1, args.repeticoes),
            "duracao_replay_ms_media": round(sum(duracoes_ms) / len(duracoes_ms)) if duracoes_ms else None,
            "duracao_replay_ms_min": round(min(duracoes_ms)) if duracoes_ms else None,
            "duracao_replay_ms_max": round(max(duracoes_ms)) if duracoes_ms else None,
            "nota": "processo do replay (wt_livro); o livro guarda só o estado "
                    "vivo (níveis por lado); fila limitada à linha atual",
        },
        "vazao_replay": {
            "duracao_replay_ms": round(sum(duracoes_ms) / len(duracoes_ms)) if duracoes_ms else None,
            "linhas_por_segundo": round(total / duracao_replay_s) if duracao_replay_s else None,
        },
        "latencia_processamento": relatorio.get("processamento"),
        "nota_latencia": "tempo de processamento por evento medido dentro do "
                         "replay (não é latência de rede nem de exchange)",
    }
    saida_path = pasta / "medicao-livro.json"
    saida_path.write_text(json.dumps(resultado, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(resultado, ensure_ascii=False, indent=2))
    print(f"\nmedicao-livro.json gravado em {saida_path}")
    return 0


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    sys.exit(main())