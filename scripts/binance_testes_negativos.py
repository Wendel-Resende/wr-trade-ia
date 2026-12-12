#!/usr/bin/env python3
"""Testes negativos offline do conector Binance Spot da WR Trade IA.

Roda tudo em localhost com um servidor WebSocket falso (biblioteca websockets,
nenhum acesso à internet) e com arquivos sintéticos. Cobre as falhas que a
rodada corretiva do PIT pediu demonstrar:

1. Falha ao reconectar: servidor que fecha a conexão a cada tentativa ->
   captura sai com código de erro, `captura.json` existe com o motivo e a
   fita parcial é preservada (não some).
2. Queda com retomada e IDs descontínuos: primeira conexão envia 5 negócios e
   cai; a retomada envia mais 4 com IDs saltados (a lacuna da queda é real) ->
   captura registra a queda, e a verificação NÃO sai PASS: lacuna listada e
   replay travado no ponto exato.
3. IDs descontínuos direto na gravação -> verificação lista a lacuna, sem PASS.
4. Janela omitida no quadro do motor -> `conferir_quadro` detecta e reporta
   (nunca ignora em silêncio).
5. Linha inválida na gravação -> quarentena contada com motivo e veredito sem
   PASS limpo.
6. Sessão existente não é sobrescrita: captura recusa pasta não vazia.

Uso: python scripts/binance_testes_negativos.py
Código de saída 0 se todos os casos passarem.
"""
from __future__ import annotations

import asyncio
import importlib.util
import json
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

import websockets

BASE = Path(__file__).resolve().parents[1]
CAPTURE = BASE / "scripts" / "binance_capture.py"
CHECK = BASE / "scripts" / "binance_flow_check.py"
TESTDIR = BASE / "data" / "binance" / "testes-negativos"
T0 = 1797000000000


def trade(t: int, i: int, m: bool = True) -> dict:
    T = T0 + i * 1000
    return {"e": "trade", "E": T + 1, "s": "BTCUSDT", "t": t,
            "p": "90000.00", "q": "0.00100000", "T": T, "m": m, "M": True}


def linha(received_local_ms: int, payload) -> str:
    return json.dumps({"received_local_ms": received_local_ms,
                       "raw": json.dumps(payload) if not isinstance(payload, str) else payload})


def servidor(handler):
    """Sobe o servidor falso numa thread própria; devolve (porta, parar)."""
    pronto = threading.Event()
    holder = {}

    async def amain():
        async def roteador(ws, *_args):
            await handler(ws)
        server = await websockets.serve(roteador, "127.0.0.1", 0)
        holder["server"] = server
        holder["porta"] = server.sockets[0].getsockname()[1]
        pronto.set()
        await asyncio.Future()  # roda para sempre

    def run():
        loop = asyncio.new_event_loop()
        asyncio.set_event_loop(loop)
        loop.run_until_complete(amain())

    thread = threading.Thread(target=run, daemon=True)
    thread.start()
    pronto.wait(timeout=10)

    def parar():
        server = holder.get("server")
        if server is not None:
            server.close()

    return holder["porta"], parar


def rodar_captura(url: str, outdir: Path, segundos: float = 4.0,
                  max_reconnects: int = 2) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(CAPTURE), "--url", url, "--seconds", str(segundos),
         "--outdir", str(outdir), "--max-reconnects", str(max_reconnects)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)


def rodar_check(raw: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(CHECK), "--raw", str(raw)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)


# ---------------------------------------------------------------------------
# Casos

def caso_falha_reconectar() -> tuple[bool, str]:
    async def handler(ws):
        await ws.close()  # aceita e fecha imediatamente, sempre

    porta, parar = servidor(handler)
    outdir = TESTDIR / "falha-reconectar"
    shutil.rmtree(outdir, ignore_errors=True)
    try:
        proc = rodar_captura(f"ws://127.0.0.1:{porta}/x", outdir, segundos=5.0,
                             max_reconnects=1)
        if proc.returncode == 0:
            return False, "captura deveria falhar com erro"
        meta_path = outdir / "captura.json"
        if not meta_path.exists():
            return False, "captura.json não foi gravado na falha"
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        if not (meta.get("falha") or meta.get("erros_de_conexao")):
            return False, f"metadados sem motivo de falha: {meta}"
        if not (outdir / "fita-raw.jsonl").exists():
            return False, "fita parcial não foi preservada"
        return True, f"exit={proc.returncode}, falha registrada em captura.json"
    finally:
        parar()


def caso_queda_com_retomada() -> tuple[bool, str]:
    estado = {"conexoes": 0}

    async def handler(ws):
        estado["conexoes"] += 1
        if estado["conexoes"] == 1:
            for i in range(5):
                await ws.send(json.dumps(trade(100 + i, i)))
                await asyncio.sleep(0.05)
            await ws.close()  # queda com 2 IDs que nunca chegaram
        else:
            for i in range(4):
                await ws.send(json.dumps(trade(107 + i, 5 + i)))
                await asyncio.sleep(0.05)
            await asyncio.sleep(60)  # segura até o orçamento da captura

    porta, parar = servidor(handler)
    outdir = TESTDIR / "queda-retomada"
    shutil.rmtree(outdir, ignore_errors=True)
    try:
        proc = rodar_captura(f"ws://127.0.0.1:{porta}/x", outdir, segundos=5.0,
                             max_reconnects=2)
        if proc.returncode != 0:
            return False, f"captura com retomada deveria terminar bem: {proc.returncode}"
        meta = json.loads((outdir / "captura.json").read_text(encoding="utf-8"))
        if len(meta.get("quedas", [])) != 1:
            return False, f"queda não registrada: {meta.get('quedas')}"
        if meta.get("mensagens") != 9:
            return False, f"mensagens inesperadas: {meta.get('mensagens')}"
        # Verificação: lacuna real -> sem PASS.
        chk = rodar_check(outdir / "fita-raw.jsonl")
        verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
        if verif["veredito"] == "PASS":
            return False, "veredito PASS com queda e IDs descontínuos"
        lacunas = verif["ids"]["lacunas"]
        if not any(l["de"] == 104 and l["ate"] == 107 and l["ausentes"] == 2
                   for l in lacunas):
            return False, f"lacuna não listada corretamente: {lacunas}"
        return True, (f"queda registrada, veredito={verif['veredito']}, "
                      f"lacuna 104->107 detectada")
    finally:
        parar()


def caso_ids_descontinuos_direto() -> tuple[bool, str]:
    outdir = TESTDIR / "ids-descontinuos"
    shutil.rmtree(outdir, ignore_errors=True)
    outdir.mkdir(parents=True)
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        # 100,101,102, 105,106,107 (saltou 103,104)
        for idx, t in enumerate([100, 101, 102, 105, 106, 107]):
            f.write(linha(T0 + idx * 1000 + 50, trade(t, idx)) + "\n")
    proc = rodar_check(raw)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] == "PASS":
        return False, "PASS com IDs descontínuos"
    if not verif["ids"]["lacunas"]:
        return False, "lacuna não listada"
    return True, f"veredito={verif['veredito']}, lacuna {verif['ids']['lacunas']}"


def caso_janela_omitida() -> tuple[bool, str]:
    spec = importlib.util.spec_from_file_location("chk", CHECK)
    chk = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(chk)
    frame = {
        "accumulated": {"buy": 0, "sell": 0, "unknown": 0},
        "accepted": 0, "last_price_micros": 0, "last_trade_ms": 0,
        "windows": [],  # janelas omitidas de propósito
    }
    esperado = {"seq_limite": 0, "contagem": 0,
                "volume": {"buy": 0, "sell": 0, "unknown": 0},
                "preco_ultimo_micros": None, "hora_ultimo_negocio_ms": None}
    div = chk.conferir_quadro(frame, esperado, [], 1000)
    omitidas = [d for d in div if "omitida" in d["item"]]
    if len(omitidas) != 2:
        return False, f"esperava 2 divergências de janela omitida, veio {len(omitidas)}"
    return True, "janela 15 s e 60 s omitidas detectadas"


def caso_linha_invalida() -> tuple[bool, str]:
    outdir = TESTDIR / "linha-invalida"
    shutil.rmtree(outdir, ignore_errors=True)
    outdir.mkdir(parents=True)
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        for i in range(5):
            f.write(linha(T0 + i * 1000 + 50, trade(200 + i, i)) + "\n")
        f.write("{isso não é json\n")
        payload = trade(205, 5)
        payload["e"] = "depthUpdate"
        f.write(linha(T0 + 6 * 1000 + 50, payload) + "\n")
    proc = rodar_check(raw)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] == "PASS":
        return False, "PASS com linha inválida na gravação"
    if len(verif["contagens"]["problemas_esquema_python"]) != 2:
        return False, f"problemas de esquema inesperados: {verif['contagens']['problemas_esquema_python']}"
    if verif["contagens"]["quarentenados"] != 2:
        return False, f"quarentenas inesperadas: {verif['contagens']['quarentenados']}"
    return True, (f"veredito={verif['veredito']}, 2 problemas de esquema, "
                  f"2 quarentenas com motivo")


def caso_nao_sobrescrever() -> tuple[bool, str]:
    outdir = TESTDIR / "nao-sobrescrever"
    shutil.rmtree(outdir, ignore_errors=True)
    outdir.mkdir(parents=True)
    (outdir / "captura.json").write_text("{}", encoding="utf-8")
    proc = rodar_captura("ws://127.0.0.1:1/x", outdir, segundos=1.0)
    if proc.returncode != 2:
        return False, f"esperava recusa (exit 2), veio {proc.returncode}"
    if (outdir / "captura.json").read_text(encoding="utf-8") != "{}":
        return False, "sessão existente foi alterada"
    return True, "pasta não vazia recusada com exit 2"


CASOS = [
    ("falha ao reconectar", caso_falha_reconectar),
    ("queda com retomada e IDs descontínuos", caso_queda_com_retomada),
    ("IDs descontínuos direto na gravação", caso_ids_descontinuos_direto),
    ("janela omitida no quadro", caso_janela_omitida),
    ("linha inválida na gravação", caso_linha_invalida),
    ("sessão existente não sobrescrita", caso_nao_sobrescrever),
]


def main() -> int:
    TESTDIR.mkdir(parents=True, exist_ok=True)
    falhas = 0
    for nome, fn in CASOS:
        inicio = time.time()
        try:
            ok, detalhe = fn()
        except Exception as exc:
            ok, detalhe = False, f"exceção: {exc}"
        marca = "PASSOU" if ok else "FALHOU"
        print(f"[{marca}] {nome} ({time.time() - inicio:.1f}s): {detalhe}")
        if not ok:
            falhas += 1
    print(f"\n{len(CASOS) - falhas}/{len(CASOS)} casos ok")
    return 1 if falhas else 0


if __name__ == "__main__":
    sys.exit(main())