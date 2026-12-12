#!/usr/bin/env python3
"""Grava negócios individuais `@trade` do BTCUSDT Spot da Binance em JSONL.

Somente dados públicos de mercado (data-stream.binance.vision): sem credencial,
sem conta, sem ordem. A gravação preserva o texto EXATO de cada quadro e o
relógio local do computador no instante da recepção (`received_local_ms`),
para que atraso e lacuna possam ser medidos depois.

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_capture.py --seconds 75
    python scripts/binance_capture.py --seconds 120 --outdir D:\\IA\\WRTradeIA\\motor-fluxo\\data\\binance\\minha-sessao

Saída em data/binance/<sessao>/:
    fita-raw.jsonl   um objeto por linha: {"received_local_ms": N, "raw": "<quadro exato>"}
    captura.json     metadados: URL, símbolo, início/fim UTC, contagens,
                     quedas de conexão e janelas sem dados

Limites que este script NÃO esconde:
- O canal ao vivo não oferece histórico: se a conexão cair, os negócios do
  intervalo quedan ficam faltando na gravação (a lacuna de IDs aparece depois
  na normalização; nada é renumerado nem inventado).
- O relógio local não é verificado por NTP aqui; `received_local_ms` é usado
  apenas como referência de recepção, nunca como hora do negócio.
"""
from __future__ import annotations

import argparse
import asyncio
import json
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

try:
    import websockets
except ImportError:
    print("instale a dependência: python -m pip install websockets", file=sys.stderr)
    sys.exit(2)

BASE = Path(__file__).resolve().parents[1]
URL_PADRAO = "wss://data-stream.binance.vision/ws/btcusdt@trade"


def agora_ms() -> int:
    return time.time_ns() // 1_000_000


def utc_iso(ms: int) -> str:
    return datetime.fromtimestamp(ms / 1000, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


async def capturar(url: str, segundos: float, arquivo, meta: dict, max_reconexoes: int) -> None:
    inicio = agora_ms()
    meta["inicio_ms"] = inicio
    meta["inicio_utc"] = utc_iso(inicio)
    meta["url"] = url
    quedas: list[dict] = []
    reconexoes = 0
    mensagem = 0
    enquanto = inicio + int(segundos * 1000)
    ultima_recepcao = inicio

    async with websockets.connect(url, ping_interval=20, ping_timeout=60, close_timeout=5) as ws:
        meta["conexoes"] = 1
        while True:
            restante_ms = enquanto - agora_ms()
            if restante_ms <= 0:
                break
            try:
                bruto = await asyncio.wait_for(ws.recv(), timeout=restante_ms / 1000)
            except asyncio.TimeoutError:
                break
            except websockets.exceptions.ConnectionClosed as exc:
                agora = agora_ms()
                quedas.append({"em_ms": agora, "em_utc": utc_iso(agora), "motivo": str(exc)})
                if reconexoes >= max_reconexoes:
                    meta["intencao_parar"] = f"queda de conexão sem reconexão restante: {exc}"
                    break
                reconexoes += 1
                meta["reconexoes"] = reconexoes
                print(f"conexão caiu ({exc}); reconectando ({reconexoes}/{max_reconexoes})...",
                      file=sys.stderr)
                try:
                    await ws.wait_closed()
                except Exception:
                    pass
                ws = await websockets.connect(url, ping_interval=20, ping_timeout=60,
                                              close_timeout=5)
                meta["conexoes"] += 1
                # O canal ao vivo não repassa o histórico: o intervalo da queda
                # fica faltando na gravação. Registrado em `quedas`, nunca tapaado.
                continue
            texto = bruto if isinstance(bruto, str) else bruto.decode("utf-8", "replace")
            agora = agora_ms()
            arquivo.write(json.dumps({"received_local_ms": agora, "raw": texto},
                                     ensure_ascii=False) + "\n")
            arquivo.flush()
            mensagem += 1
            ultima_recepcao = agora
            meta["mensagens"] = mensagem

    fim = agora_ms()
    meta["fim_ms"] = fim
    meta["fim_utc"] = utc_iso(fim)
    meta["duracao_ms"] = fim - inicio
    meta["mensagens"] = mensagem
    meta["quedas"] = quedas
    meta["sem_dados_desde_ms"] = ultima_recepcao
    meta["silencio_final_ms"] = fim - ultima_recepcao


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seconds", type=float, default=75.0,
                        help="duração da captura em segundos (mínimo 65 para a entrega)")
    parser.add_argument("--url", default=URL_PADRAO,
                        help="URL do stream (padrão: data-stream.binance.vision, sem autenticação)")
    parser.add_argument("--outdir", default=None,
                        help="pasta de saída (padrão: data/binance/capture-<data-hora>)")
    parser.add_argument("--max-reconnects", type=int, default=2)
    args = parser.parse_args()

    if args.seconds < 5:
        print("use --seconds >= 5", file=sys.stderr)
        return 2

    sessao = datetime.now(timezone.utc).strftime("capture-%Y%m%dT%H%M%SZ")
    outdir = Path(args.outdir) if args.outdir else BASE / "data" / "binance" / sessao
    outdir.mkdir(parents=True, exist_ok=True)
    raw_path = outdir / "fita-raw.jsonl"
    meta_path = outdir / "captura.json"

    meta = {
        "simbolo": "BTCUSDT",
        "canal": "trade (negócios individuais)",
        "fonte_dados": "Binance Spot, dados públicos de mercado (data-stream.binance.vision)",
        "autenticacao": "nenhuma",
        "sessao": sessao,
        "arquivo": str(raw_path),
        "nota": "quadros ao vivo; quedas de conexão deixam lacuna registrada em `quedas`",
    }
    print(f"gravando {args.seconds:.0f}s em {raw_path}")
    try:
        with open(raw_path, "w", encoding="utf-8", newline="\n") as arquivo:
            asyncio.run(capturar(args.url, args.seconds, arquivo, meta, args.max_reconnects))
    except KeyboardInterrupt:
        print("interrompido pelo usuário", file=sys.stderr)
    except OSError as exc:
        print(f"falha de escrita em {outdir}: {exc}", file=sys.stderr)
        return 2

    with open(meta_path, "w", encoding="utf-8") as f:
        json.dump(meta, f, ensure_ascii=False, indent=2)
    print(json.dumps(meta, ensure_ascii=False, indent=2))
    if meta.get("mensagens", 0) == 0:
        print("nenhum negócio recebido: verifique a conexão", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())