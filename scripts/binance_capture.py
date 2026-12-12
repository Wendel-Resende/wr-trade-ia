#!/usr/bin/env python3
"""Grava negócios individuais `@trade` do BTCUSDT Spot da Binance em JSONL.

Somente dados públicos de mercado (data-stream.binance.vision): sem credencial,
sem conta, sem ordem. A gravação preserva o texto EXATO de cada quadro e o
relógio local do computador no instante da recepção (`received_local_ms`),
para que recepção e lacuna possam ser medidos depois.

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_capture.py --seconds 75
    python scripts/binance_capture.py --seconds 120 --outdir D:\\IA\\WRTradeIA\\motor-fluxo\\data\\binance\\minha-sessao

Saída em data/binance/<sessao>/:
    fita-raw.jsonl   um objeto por linha: {"received_local_ms": N, "raw": "<quadro exato>"}
    captura.json     metadados SEMPRE gravados (sucesso, falha ou interrupção):
                     URL, símbolo, início/fim UTC, contagens, quedas com hora,
                     tentativas de conexão, silêncio final e aviso quando o
                     silêncio não tem queda registrada por trás

Garantias desta versão:
- `captura.json` é gravado mesmo quando a conexão falha, quando não há
  tentativas restantes ou quando o processo é interrompido;
- a fita parcial é preservada (nenhuma reescrita da gravação existente);
- sessão existente NÃO é sobrescrita: o script recusa sair em pasta não vazia;
- queda de conexão é distinguível de silêncio: cada queda vai para `quedas`
  com hora e motivo; o silêncio final sem queda registrada recebe aviso.

Limites que este script NÃO esconde:
- O canal ao vivo não oferece histórico: se a conexão cair, os negócios do
  intervalo ficam faltando na gravação (a lacuna de IDs aparece depois na
  normalização; nada é renumerado nem inventado).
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
SILENCIO_AVISO_MS = 5_000  # acima disso, sem queda por trás, vale aviso


def agora_ms() -> int:
    return time.time_ns() // 1_000_000


def utc_iso(ms: int) -> str:
    return datetime.fromtimestamp(ms / 1000, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class Captura:
    """Estado da captura. `meta` é sempre gravado, em qualquer desfecho."""

    def __init__(self, url: str, segundos: float, arquivo, max_reconnects: int,
                 fabrica_conexao=None):
        self.url = url
        self.orcamento_ms = int(segundos * 1000)
        self.arquivo = arquivo
        self.max_reconnects = max_reconnects
        # Fábrica injetável só para testes offline determinísticos; na captura
        # real é sempre websockets.connect.
        self.fabrica_conexao = fabrica_conexao
        self.mensagens = 0
        self.ultima_recepcao_ms: int | None = None
        self.maior_silencio_ms = 0
        self.meta: dict = {
            "simbolo": "BTCUSDT",
            "canal": "trade (negócios individuais)",
            "fonte_dados": "Binance Spot, dados públicos de mercado (data-stream.binance.vision)",
            "autenticacao": "nenhuma",
            "url": url,
            "arquivo": str(getattr(arquivo, "name", "<fluxo>")),
            "conexoes_tentadas": 0,
            "conexoes_bem_sucedidas": 0,
            "mensagens": 0,
            "quedas": [],
            "nota": "quadros ao vivo; quedas de conexão deixam lacuna registrada em `quedas`",
        }

    def registrar_recepcao(self, texto: str, agora: int) -> None:
        if self.ultima_recepcao_ms is not None:
            self.maior_silencio_ms = max(self.maior_silencio_ms, agora - self.ultima_recepcao_ms)
        self.ultima_recepcao_ms = agora
        self.arquivo.write(json.dumps(
            {"received_local_ms": agora, "raw": texto}, ensure_ascii=False) + "\n")
        self.arquivo.flush()
        self.mensagens += 1
        self.meta["mensagens"] = self.mensagens

    def finalizar(self) -> None:
        fim = agora_ms()
        meta = self.meta
        meta["fim_ms"] = fim
        meta["fim_utc"] = utc_iso(fim)
        fim_coleta = meta.get("fim_coleta_ms", fim)
        meta["fechamento_ms"] = fim - fim_coleta
        meta["duracao_ms"] = fim - self.meta.get("inicio_ms", fim)
        meta["mensagens"] = self.mensagens
        meta["maior_silencio_ms"] = self.maior_silencio_ms
        # Silêncio final é medido até o fim da COLETA, não até o fim do
        # fechamento do socket.
        silencio = fim_coleta - (self.ultima_recepcao_ms or fim_coleta)
        meta["silencio_final_ms"] = max(0, silencio)
        # Queda recente (com margem) explica o silêncio; sem queda, é aviso.
        queda_perto = any(
            q["em_ms"] >= fim - silencio - 2_000 for q in meta["quedas"])
        if silencio > SILENCIO_AVISO_MS and not queda_perto and self.mensagens > 0:
            meta["aviso_silencio_final"] = (
                f"{silencio} ms sem negócios antes do fechamento e sem queda "
                "registrada por trás; revisar antes de tratar a sessão como completa")
        elif silencio > SILENCIO_AVISO_MS and queda_perto:
            meta["silencio_final_explicado_por_queda"] = True

    async def executar(self) -> None:
        inicio = agora_ms()
        self.meta["inicio_ms"] = inicio
        self.meta["inicio_utc"] = utc_iso(inicio)
        enquanto = inicio + self.orcamento_ms
        ws = None
        tentativas = 0
        try:
            while True:
                restante_ms = enquanto - agora_ms()
                if restante_ms <= 0:
                    break
                if ws is None:
                    if tentativas > self.max_reconnects:
                        self.meta["falha"] = (
                            f"limite de tentativas atingido ({tentativas} > "
                            f"{self.max_reconnects} + 1 inicial); captura incompleta")
                        break
                    tentativas += 1
                    self.meta["conexoes_tentadas"] = tentativas
                    try:
                        if self.fabrica_conexao is not None:
                            ws = await asyncio.wait_for(
                                self.fabrica_conexao(self.url),
                                timeout=max(5.0, restante_ms / 1000))
                        else:
                            ws = await asyncio.wait_for(
                                websockets.connect(self.url, ping_interval=20,
                                                   ping_timeout=60, close_timeout=5),
                                timeout=max(5.0, restante_ms / 1000))
                        self.meta["conexoes_bem_sucedidas"] += 1
                    except Exception as exc:  # inclui timeout de conexão
                        self.meta.setdefault("erros_de_conexao", []).append(
                            {"em_ms": agora_ms(), "motivo": str(exc)})
                        if agora_ms() >= enquanto:
                            break
                        await asyncio.sleep(min(2.0, max(0.1, (enquanto - agora_ms()) / 1000)))
                        continue
                try:
                    bruto = await asyncio.wait_for(ws.recv(), timeout=restante_ms / 1000)
                except asyncio.TimeoutError:
                    break  # orçamento de tempo cumprido: fechamento normal
                except Exception as exc:
                    agora = agora_ms()
                    self.meta["quedas"].append(
                        {"em_ms": agora, "em_utc": utc_iso(agora), "motivo": str(exc)})
                    try:
                        await ws.close()
                    except Exception:
                        pass
                    ws = None
                    continue  # o laço tenta reconectar dentro do orçamento
                texto = bruto if isinstance(bruto, str) else bruto.decode("utf-8", "replace")
                self.registrar_recepcao(texto, agora_ms())
        finally:
            # Fim da coleta é marcado ANTES de fechar o socket: o silêncio
            # final não pode incluir o tempo de fechamento. O fechamento é
            # medido separadamente em `fechamento_ms`.
            self.meta["fim_coleta_ms"] = agora_ms()
            if ws is not None:
                try:
                    await ws.close()
                except Exception:
                    pass
            self.finalizar()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seconds", type=float, default=75.0,
                        help="duração da captura em segundos (mínimo 5)")
    parser.add_argument("--url", default=URL_PADRAO,
                        help="URL do stream (padrão: data-stream.binance.vision, sem autenticação)")
    parser.add_argument("--outdir", default=None,
                        help="pasta de saída (padrão: data/binance/capture-<data-hora>)")
    parser.add_argument("--max-reconnects", type=int, default=2,
                        help="reconexões adicionais além da primeira (padrão: 2)")
    args = parser.parse_args()

    if args.seconds < 5 or args.max_reconnects < 0:
        print("use --seconds >= 5 e --max-reconnects >= 0", file=sys.stderr)
        return 2

    sessao = datetime.now(timezone.utc).strftime("capture-%Y%m%dT%H%M%SZ")
    outdir = Path(args.outdir) if args.outdir else BASE / "data" / "binance" / sessao
    if outdir.exists() and any(outdir.iterdir()):
        print(f"sessão existente não será sobrescrita: {outdir}", file=sys.stderr)
        return 2
    outdir.mkdir(parents=True, exist_ok=True)
    raw_path = outdir / "fita-raw.jsonl"
    meta_path = outdir / "captura.json"

    print(f"gravando {args.seconds:.0f}s em {raw_path}")
    captura = Captura(args.url, args.seconds, open(raw_path, "w", encoding="utf-8", newline="\n"),
                      args.max_reconnects)
    try:
        asyncio.run(captura.executar())
    except KeyboardInterrupt:
        captura.meta["interrompido_pelo_usuario"] = True
        captura.finalizar()
    except OSError as exc:
        captura.meta["falha_de_escrita"] = str(exc)
    finally:
        captura.arquivo.close()
        with open(meta_path, "w", encoding="utf-8") as f:
            json.dump(captura.meta, f, ensure_ascii=False, indent=2)
        print(json.dumps(captura.meta, ensure_ascii=False, indent=2))

    if captura.meta.get("falha") or captura.meta.get("falha_de_escrita") \
            or captura.meta.get("interrompido_pelo_usuario"):
        return 1
    if captura.mensagens == 0:
        print("nenhum negócio recebido: verifique a conexão", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())