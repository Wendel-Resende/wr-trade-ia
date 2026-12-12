#!/usr/bin/env python3
"""Verificação independente do livro de ofertas BTCUSDT Spot.

Reconstrói o livro DO ZERO, em `decimal.Decimal`, a partir da gravação crua
(`fita-raw.jsonl` da captura do livro), seguindo exatamente o procedimento
oficial do provedor (snapshot + diffs com `u < id` ignorado, `U > id + 1`
ressincroniza, quantidade zero remove o nível). Depois roda o replay Rust
(`wt_livro replay`) sobre a MESMA gravação e compara os quadros em vários
pontos: melhores ofertas, spread, níveis exatos (preço em milionésimos e
quantidade em satoshi), totais por lado, estado e id de update.

Sem lógica Rust nas contas esperadas: a verificação é independente por
construção. PASS só sai limpo sem resincronização, sem descarte de eventos
antigos, sem linha inválida e sem silêncio de stream acima do limite;
qualquer um desses casos vira nota (PASS_COM_NOTAS) ou divergência (FAIL).

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_livro_check.py --raw data\\binance\\livro-<sessao>\\fita-raw.jsonl

Gera `verificacao-livro.json` na mesma pasta da gravação.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from decimal import Decimal
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_LIVRO = BASE / "target" / "debug" / ("wt_livro.exe" if sys.platform == "win32" else "wt_livro")
TICK_MICROS = 10_000
SILENCIO_STREAM_MS = 5_000  # acima disso, sem queda, vale nota


def dec_int(texto: str, escala: int):
    """Decimal fixo exato como int em 10^escala; recusa imprecisão extra."""
    try:
        d = Decimal(texto)
    except Exception:
        return None
    if not d.is_finite():
        return None
    shifted = d * (10 ** escala)
    if shifted != shifted.to_integral_value():
        return None
    return int(shifted)


def parse_preco(texto: str):
    v = dec_int(texto, 8)
    if v is None or v % 100 != 0:
        return None
    micros = v // 100
    return micros if micros % TICK_MICROS == 0 else None


def parse_qtd(texto: str):
    v = dec_int(texto, 8)
    if v is None or v < 0 or v > 2**64 - 1:
        return None
    return v


def ler_niveis(pares):
    """[['preço','qtd'],...] -> (níveis, recusados). Preços fora da grade ou
    quantidades imprecisas são recusados, não arredondados."""
    out, recusados = [], 0
    for par in pares or []:
        if not isinstance(par, (list, tuple)) or len(par) != 2:
            recusados += 1
            continue
        p, q = parse_preco(str(par[0])), parse_qtd(str(par[1]))
        if p is None or q is None:
            recusados += 1
            continue
        out.append((p, q))
    return out, recusados


class LivroPy:
    """Reconstrução independente do livro, com as regras oficiais."""

    def __init__(self):
        self.bids: dict[int, int] = {}
        self.asks: dict[int, int] = {}
        self.id_livro = None
        self.estado = "ressincronizando"
        self.aplicados = 0
        self.descartados = 0
        self.resincronizacoes = 0
        self.niveis_recusados = 0

    def snapshot(self, last_update_id, bids, asks):
        self.bids, self.asks = {}, {}
        for d, mapa in ((bids, self.bids), (asks, self.asks)):
            for p, q in d:
                if q == 0:
                    mapa.pop(p, None)
                else:
                    mapa[p] = q
        self.id_livro = last_update_id
        self.estado = "valido"

    def diff(self, U, u, bids, asks):
        if self.id_livro is None:
            return "ressincronizar"
        if u < self.id_livro:
            self.descartados += 1
            self.estado = "defasado"
            return "ignorado"
        if U > self.id_livro + 1:
            self.bids, self.asks = {}, {}
            self.id_livro = None
            self.resincronizacoes += 1
            self.estado = "ressincronizando"
            return "ressincronizar"
        for d, mapa in ((bids, self.bids), (asks, self.asks)):
            for p, q in d:
                if q == 0:
                    mapa.pop(p, None)
                else:
                    mapa[p] = q
        self.id_livro = u
        self.estado = "valido"
        self.aplicados += 1
        return "aplicado"

    def melhor(self, mapa, compra: bool):
        if not mapa:
            return None
        k = max(mapa) if compra else min(mapa)
        return (k, mapa[k])

    def spread(self):
        c, v = self.melhor(self.bids, True), self.melhor(self.asks, False)
        return (v[0] - c[0]) if c and v else None

    def top(self, n):
        bids = sorted(self.bids.items(), key=lambda kv: -kv[0])[:n]
        asks = sorted(self.asks.items(), key=lambda kv: kv[0])[:n]
        return bids, asks


def rodar_replay(raw: Path, profundidade: int = 5, quadros_every: int = 50):
    proc = subprocess.run(
        [str(APP_LIVRO), "replay", "--raw", str(raw),
         "--profundidade", str(profundidade), "--quadros-every", str(quadros_every)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=300)
    if proc.returncode != 0:
        raise RuntimeError(f"wt_livro replay falhou ({proc.returncode}): "
                           f"{proc.stderr.decode('utf-8', 'replace')[:400]}")
    linhas = [json.loads(l) for l in
              proc.stdout.decode("utf-8", "replace").splitlines() if l.strip()]
    quadros = [x for x in linhas if x.get("tipo") == "quadro"]
    relatorio = next((x for x in linhas if x.get("tipo") == "relatorio"), None)
    return quadros, relatorio


def reconstruir_ate(raw_path: Path, livro: LivroPy, ate_linha: int,
                    profundidade: int = 5):
    """Aplica as linhas 1..ate_linha e devolve o estado comparável."""
    with open(raw_path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            if n > ate_linha:
                break
            line = line.strip()
            if not line:
                continue
            v = json.loads(line)
            tipo = v.get("tipo")
            if tipo == "snapshot":
                bids, rb = ler_niveis(v.get("bids"))
                asks, ra = ler_niveis(v.get("asks"))
                livro.niveis_recusados += rb + ra
                livro.snapshot(int(v["last_update_id"]), bids, asks)
            elif tipo == "depth":
                payload = v.get("raw")
                if isinstance(payload, str):
                    payload = json.loads(payload)
                bids, rb = ler_niveis(payload.get("b"))
                asks, ra = ler_niveis(payload.get("a"))
                livro.niveis_recusados += rb + ra
                livro.diff(int(payload["U"]), int(payload["u"]), bids, asks)
            elif tipo == "trade":
                pass  # negócio nunca toca o livro
    bids, asks = livro.top(profundidade)
    return {
        "melhor_compra": livro.melhor(livro.bids, True),
        "melhor_venda": livro.melhor(livro.asks, False),
        "spread_micros": livro.spread(),
        "bids": bids,
        "asks": asks,
        "profundidade": {"compra_niveis": len(livro.bids),
                         "compra_sats": sum(livro.bids.values()),
                         "venda_niveis": len(livro.asks),
                         "venda_sats": sum(livro.asks.values())},
        "estado": livro.estado,
        "ultimo_update_id": livro.id_livro,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--raw", required=True, help="fita-raw.jsonl da captura do livro")
    parser.add_argument("--profundidade", type=int, default=5,
                        help="níveis por lado comparados em cada quadro")
    parser.add_argument("--quadros-every", type=int, default=50,
                        help="quadros a cada N diffs aplicados (deve casar com o replay)")
    args = parser.parse_args()

    raw_path = Path(args.raw)
    if not raw_path.exists():
        print(f"arquivo não encontrado: {raw_path}", file=sys.stderr)
        return 2
    pasta = raw_path.parent

    quadros, relatorio = rodar_replay(raw_path, args.profundidade, args.quadros_every)
    if relatorio is None:
        print("replay sem relatório final", file=sys.stderr)
        return 1

    # Reconstrução independente, quadro a quadro: cada quadro recomeça do
    # zero e aplica até a linha indicada (mesma fita, mesmo procedimento).
    divergencias = []
    pontos = []
    for q in quadros:
        livro = LivroPy()
        esperado = reconstruir_ate(raw_path, livro, q["linha"], args.profundidade)
        obtido = {
            "melhor_compra": tuple(q["melhor_compra"]) if q.get("melhor_compra") else None,
            "melhor_venda": tuple(q["melhor_venda"]) if q.get("melhor_venda") else None,
            "spread_micros": q.get("spread_micros"),
            "bids": [tuple(x) for x in q.get("bids", [])],
            "asks": [tuple(x) for x in q.get("asks", [])],
            "profundidade": q.get("profundidade"),
            "estado": (q.get("estado") or {}).get("estado"),
            "ultimo_update_id": q.get("ultimo_update_id"),
        }
        for chave in esperado:
            if esperado[chave] != obtido.get(chave):
                divergencias.append({
                    "quadro": q.get("quadro"), "linha": q.get("linha"),
                    "item": chave, "esperado": esperado[chave],
                    "obtido": obtido.get(chave)})
        pontos.append({"quadro": q.get("quadro"), "linha": q.get("linha"),
                       "as_of_ms": q.get("as_of_ms"),
                       "esperado": {k: v for k, v in esperado.items()},
                       "divergencias": [d for d in divergencias
                                        if d.get("quadro") == q.get("quadro")]})

    # Totais do relatório Rust contra a reconstrução final independente.
    def conferir(nome, obtido, esper):
        if obtido != esper:
            divergencias.append({"item": nome, "obtido": obtido, "esperado": esper})

    # Reconstrução final independente (até a última linha) para os totais.
    with open(raw_path, encoding="utf-8") as f:
        total_linhas = sum(1 for _ in f)
    livro = LivroPy()
    reconstruir_ate(raw_path, livro, total_linhas, args.profundidade)
    conferir("relatorio.diffs_aplicados", relatorio["diffs_aplicados"], livro.aplicados)
    conferir("relatorio.descartados_antigos", relatorio["descartados_antigos"], livro.descartados)
    conferir("relatorio.resincronizacoes", relatorio["resincronizacoes"], livro.resincronizacoes)
    n_snapshots = 0
    with open(raw_path, encoding="utf-8") as f:
        for line in f:
            if line.strip() and json.loads(line).get("tipo") == "snapshot":
                n_snapshots += 1
    conferir("relatorio.snapshots", relatorio["snapshots"], n_snapshots)
    conferir("relatorio.linhas_invalidas", relatorio["linhas_invalidas"], 0)
    conferir("relatorio.niveis_recusados", relatorio["niveis_recusados"],
             livro.niveis_recusados)

    # Metadados da captura -> notas (sem PASS silencioso).
    notas = []
    meta_path = pasta / "captura.json"
    captura_meta = {}
    if meta_path.exists():
        try:
            captura_meta = json.loads(meta_path.read_text(encoding="utf-8"))
        except Exception:
            captura_meta = {"erro_leitura": "captura.json"}
    if relatorio["resincronizacoes"]:
        notas.append(f"{relatorio['resincronizacoes']} ressincronização(ões): "
                     f"eventos perdidos ou intervalo snapshot->conexão")
    if relatorio["descartados_antigos"]:
        notas.append(f"{relatorio['descartados_antigos']} evento(s) antigo(s) descartado(s)")
    if relatorio["snapshots"] > 1:
        notas.append(f"captura gravou {relatorio['snapshots']} snapshots "
                     f"(ressincronismo/reconexão ao vivo registrados na fita)")
    if captura_meta.get("maior_silencio_ms", 0) > SILENCIO_STREAM_MS:
        notas.append(f"stream parou por {captura_meta['maior_silencio_ms']} ms "
                     f"em sessão (sem queda registrada); retomou sem perda de "
                     f"continuidade de update IDs")
    if captura_meta.get("aviso_silencio_final"):
        notas.append(captura_meta["aviso_silencio_final"])
    if captura_meta.get("quedas"):
        notas.append(f"{len(captura_meta['quedas'])} queda(s) de conexão registrada(s)")
    if captura_meta.get("falha"):
        notas.append(f"captura incompleta: {captura_meta['falha']}")
    if not quadros:
        notas.append("nenhum quadro verificado")

    veredito = "FAIL" if divergencias else ("PASS_COM_NOTAS" if notas else "PASS")
    resultado = {
        "veredito": veredito,
        "notas": notas,
        "divergencias": divergencias,
        "sessao": pasta.name,
        "arquivo_raw": str(raw_path),
        "fonte": "Binance Spot BTCUSDT, dados públicos "
                 "(data-api.binance.vision + data-stream.binance.vision)",
        "unidades": {"preco": "milionésimos de USDT (tick 0,01 = 10.000 micros)",
                     "quantidade": "satoshi (1e-8 BTC), níveis em u64"},
        "quadros_verificados": len(quadros),
        "relatorio_replay": relatorio,
        "pontos_verificados": pontos,
        "captura": {k: captura_meta.get(k) for k in
                    ("inicio_utc", "fim_utc", "duracao_ms", "mensagens", "trades",
                     "depths", "snapshots", "ressincronizacoes_ao_vivo",
                     "conexoes_tentadas", "conexoes_bem_sucedidas", "quedas",
                     "maior_silencio_ms", "silencio_final_ms",
                     "aviso_silencio_final", "falha") if k in captura_meta},
    }
    saida = pasta / "verificacao-livro.json"
    saida.write_text(json.dumps(resultado, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: resultado[k] for k in
                      ("veredito", "notas", "divergencias", "quadros_verificados")},
                     ensure_ascii=False, indent=2))
    print(f"\nverificacao-livro.json gravado em {saida}")
    return 0 if veredito != "FAIL" else 1


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    sys.exit(main())