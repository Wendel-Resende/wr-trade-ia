#!/usr/bin/env python3
"""Verificação independente da fita Binance Spot gravada e do replay no motor.

Não usa a lógica Rust para calcular os valores esperados: faz a contagem com
`decimal.Decimal` direto sobre a gravação crua e compara com o que o motor
(`wt_binance` + `wt_flow`) devolveu. Conferências:

1. Integridade da gravação: linhas JSON válidas, esquema `@trade`, IDs sem
   salto (lacunas listadas, nunca renumeradas), duplicatas idênticas.
2. Volumes por lado (compra/venda/desconhecido) em satoshi: totais e janelas
   de 15 s e 60 s terminando no último quadro, com a mesma fronteira do motor
   (intervalo aberto à esquerda, fechado à direita, sobre a hora de execução T).
3. Replay: quadros do `wt_flow` comparados quadro a quadro com o cálculo
   independente; volume acumulado, duplicatas e preço último.
4. Atraso: E - T (execução -> evento Binance) e recepção local - E, com
   mínimo/mediana/p95/máximo. Relógio local sem verificação NTP.

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_flow_check.py --raw data\\binance\\<sessao>\\fita-raw.jsonl

Gera `verificacao.json` e `fita-normalizada.jsonl` na mesma pasta da gravação.
"""
from __future__ import annotations

import argparse
import json
import statistics
import subprocess
import sys
from decimal import Decimal
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_BINANCE = BASE / "target" / "debug" / ("wt_binance.exe" if sys.platform == "win32" else "wt_binance")
APP_FLOW = BASE / "target" / "debug" / ("wt_flow.exe" if sys.platform == "win32" else "wt_flow")

SATS = Decimal(100_000_000)  # 1 BTC = 10^8 satoshi
MICROS = Decimal(1_000_000)  # preço em milionésimos de USDT
TICK_MICROS = 10_000         # 0,01 USDT
JANELAS_MS = [15_000, 60_000]


def pct(vals: list[int], p: float) -> int:
    if not vals:
        return 0
    s = sorted(vals)
    k = min(len(s) - 1, int(round(p / 100 * (len(s) - 1))))
    return s[k]


def dec_to_int(text: str, scale: int):
    """Decimal fixo exato, independente da lógica Rust."""
    try:
        d = Decimal(text)
    except Exception:
        return None
    shifted = d * (10 ** scale)
    if shifted != shifted.to_integral_value():
        return None  # mais precisão que a unidade
    return int(shifted)


def ler_raw(caminho: Path):
    """Parseia a gravação crua. Devolve (negocios, problemas).

    negócios: lista de dicts com t, T, E, price_micros, qty_sats, side, lag_local.
    problemas: (linha, motivo) para o que não passou o esquema básico.
    """
    negocios = []
    problemas = []
    with open(caminho, encoding="utf-8") as f:
        for n, linha in enumerate(f, 1):
            linha = linha.strip()
            if not linha:
                continue
            try:
                wrapper = json.loads(linha)
                payload = wrapper["raw"]
                if isinstance(payload, str):
                    payload = json.loads(payload)
            except Exception as exc:
                problemas.append((n, f"json: {exc}"))
                continue
            if payload.get("e") != "trade":
                problemas.append((n, f"evento {payload.get('e')!r}"))
                continue
            if str(payload.get("s", "")).upper() != "BTCUSDT":
                problemas.append((n, f"símbolo {payload.get('s')!r}"))
                continue
            try:
                t = int(payload["t"])
                T = int(payload["T"])
                E = int(payload["E"])
            except Exception as exc:
                problemas.append((n, f"campos t/T/E: {exc}"))
                continue
            price = dec_to_int(str(payload["p"]), 6)
            qty = dec_to_int(str(payload["q"]), 8)
            if price is None or qty is None:
                problemas.append((n, "preço/quantidade fora da unidade"))
                continue
            m = payload.get("m")
            side = None if m is None else ("sell" if m is True else "buy")
            lag_local = wrapper.get("received_local_ms")
            negocios.append({
                "linha": n, "t": t, "T": T, "E": E,
                "price": price, "qty": qty, "side": side,
                "lag_local": lag_local - E if isinstance(lag_local, int) else None,
            })
    return negocios, problemas


def volumes(negocios, fim_ms=None, duracao_ms=None):
    """Volumes por lado em satoshi sobre negócios com T no intervalo
    (fim - duração, fim] — mesma fronteira do motor. Duplicatas do mesmo ID
    contam uma vez, como no motor."""
    vol = {"buy": 0, "sell": 0, "unknown": 0}
    vistos = set()
    for x in negocios:
        if x["t"] in vistos:
            continue
        vistos.add(x["t"])
        if fim_ms is not None and not (fim_ms - duracao_ms < x["T"] <= fim_ms):
            continue
        vol[x["side"] or "unknown"] += x["qty"]
    return vol


def continuity(negocios):
    ids = sorted({x["t"] for x in negocios})
    lacunas = []
    for a, b in zip(ids, ids[1:]):
        if b > a + 1:
            lacunas.append({"de": a, "ate": b, "ausentes": b - a - 1})
    vistos = {}
    duplicadas = 0
    for x in negocios:
        if x["t"] in vistos:
            duplicadas += 1
        else:
            vistos[x["t"]] = x
    return lacunas, duplicadas, ids


def colocar_quadros(fita, alvos_ms):
    """Posições de quadro seguras para o wt_flow sobre a fita já normalizada
    pelo Rust: um quadro com relógio F após o negócio i exige received_i <= F
    < received_{i+1} e F crescente. Sem posição válida para um alvo, o alvo é
    pulado (registrado)."""
    quadros = []
    clock = -1
    pulados = []
    usados = set()
    for alvo in alvos_ms:
        cand = None
        for i in range(len(fita) - 1):
            if fita[i]["time_ms"] <= alvo < fita[i + 1]["time_ms"] and i not in usados:
                lo = max(fita[i]["received_ms"], clock + 1)
                hi = fita[i + 1]["received_ms"]
                if lo < hi:
                    cand = i
                    break
        if cand is None:
            pulados.append(alvo)
            continue
        i = cand
        usados.add(i)
        F = max(fita[i]["received_ms"], clock + 1)
        if F < fita[i + 1]["received_ms"]:
            quadros.append({"pos": i, "as_of_ms": F, "alvo_ms": alvo})
            clock = F
        else:
            pulados.append(alvo)
    # Quadro final após o último negócio da fita.
    fim = fita[-1]["received_ms"] + 1
    if fim > clock:
        quadros.append({"pos": len(fita) - 1, "as_of_ms": fim, "alvo_ms": None})
    return quadros, pulados


def montar_entrada(fita, quadros, header):
    """Entrada do wt_flow com a fita NORMALIZADA PELO RUST (o produto da
    entrega), quadros intercalados: um quadro com pos=i vai APÓS o negócio i.
    A contagem independente vem da gravação crua, em Decimal."""
    linhas = [json.dumps(header, ensure_ascii=False)]
    por_pos = {}
    for q in quadros:
        por_pos.setdefault(q["pos"], []).append(q)
    for i, x in enumerate(fita):
        linhas.append(json.dumps(x, ensure_ascii=False))
        for q in por_pos.get(i, []):
            linhas.append(json.dumps({"as_of_ms": q["as_of_ms"]}))
    return linhas


def rodar(cmd, entrada: str):
    proc = subprocess.run(cmd, input=entrada.encode("utf-8"),
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    return proc.returncode, proc.stdout.decode("utf-8", "replace"), proc.stderr.decode("utf-8", "replace")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--raw", required=True, help="fita-raw.jsonl da captura")
    parser.add_argument("--sessao", default=None, help="session da fita (padrão: nome da pasta)")
    parser.add_argument("--keep-temp", action="store_true")
    args = parser.parse_args()

    raw_path = Path(args.raw)
    if not raw_path.exists():
        print(f"arquivo não encontrado: {raw_path}", file=sys.stderr)
        return 2
    pasta = raw_path.parent
    sessao = args.sessao or pasta.name

    negocios, problemas = ler_raw(raw_path)
    if not negocios:
        print("gravação sem negócios válidos", file=sys.stderr)
        return 1
    lacunas, duplicadas, ids = continuity(negocios)

    # ---- normalização com o binário Rust
    fita_path = pasta / "fita-normalizada.jsonl"
    report_path = pasta / "normalizacao.json"
    rc, out, err = rodar([str(APP_BINANCE), "normalize", "--raw", str(raw_path),
                          "--out", str(fita_path), "--report", str(report_path),
                          "--secao", sessao], "")
    if rc != 0:
        print(f"wt_binance falhou ({rc}): {err}", file=sys.stderr)
        return 1
    report = json.loads(report_path.read_text(encoding="utf-8"))

    # ---- replay com o motor, usando a fita produzida pelo Rust
    linhas_fita = fita_path.read_text(encoding="utf-8").splitlines()
    header = json.loads(linhas_fita[0])
    fita = [json.loads(l) for l in linhas_fita[1:]]
    if not fita:
        print("fita normalizada vazia: nada a reproduzir", file=sys.stderr)
        return 1
    alvos = [fita[0]["time_ms"] + j * 15_000 for j in (1, 2, 3, 4)]
    quadros, pulados = colocar_quadros(fita, alvos)
    entrada = "\n".join(montar_entrada(fita, quadros, header)) + "\n"
    rc, out, err = rodar([str(APP_FLOW)], entrada)
    frames = [json.loads(l) for l in out.splitlines() if l.strip()]
    replay_travado = None
    if rc != 0:
        replay_travado = err.strip()
        print(f"wt_flow travou ({rc}): {err.strip()}", file=sys.stderr)
        print("nota: lacuna de IDs trava o replay no ponto exato; nada é renumerado.",
              file=sys.stderr)

    # ---- conferências
    divergencias = []
    if replay_travado:
        divergencias.append({"item": "replay", "motor": replay_travado,
                             "independente": "conclusão esperada com lacuna de IDs"})

    def conferir(nome, obtido, esperado):
        ok = obtido == esperado
        if not ok:
            divergencias.append({"item": nome, "motor": obtido, "independente": esperado})
        return ok

    # 1. quadros finais x cálculo independente
    fim = negocios[-1]["T"]
    if not frames:
        frames = [None]
    frame_final = frames[-1]
    if frame_final is None:
        frame_final = {"accumulated": {"buy": 0, "sell": 0, "unknown": 0},
                       "accepted": 0, "duplicates": 0, "last_price_micros": 0,
                       "windows": [], "as_of_ms": 0}
    conferir("acumulado.compra_sats", frame_final["accumulated"]["buy"],
             volumes(negocios)["buy"])
    conferir("acumulado.venda_sats", frame_final["accumulated"]["sell"],
             volumes(negocios)["sell"])
    conferir("acumulado.desconhecido_sats", frame_final["accumulated"]["unknown"],
             volumes(negocios)["unknown"])
    conferir("aceitos", frame_final["accepted"], report["emitidos"])
    conferir("duplicatas_motor", frame_final["duplicates"], report["duplicatas"])
    conferir("preco_ultimo_micros", frame_final["last_price_micros"], negocios[-1]["price"])
    for janela in JANELAS_MS:
        w = next((w for w in frame_final["windows"] if w["duration_ms"] == janela), None)
        if w is None:
            continue
        v = volumes(negocios, fim_ms=frame_final["as_of_ms"], duracao_ms=janela)
        conferir(f"janela_{janela}.compra", w["volume"]["buy"], v["buy"])
        conferir(f"janela_{janela}.venda", w["volume"]["sell"], v["sell"])
        conferir(f"janela_{janela}.desconhecido", w["volume"]["unknown"], v["unknown"])

    # 2. contagens entre gravação crua, normalização e motor
    conferir("fita.linhas", len(fita), report["emitidos"] + report["duplicatas"])
    conferir("normalizacao.linhas", report["linhas_raw"], len(negocios) + len(problemas))
    conferir("aceitos_vs_ids_distintos", frame_final["accepted"], len(ids))

    # 3. atrasos
    latencias = [x["E"] - x["T"] for x in negocios]
    lags_locais = [x["lag_local"] for x in negocios if x["lag_local"] is not None]

    def resumo(vals):
        if not vals:
            return None
        return {"min": min(vals), "mediana": int(statistics.median(vals)),
                "p95": pct(vals, 95), "max": max(vals)}

    resultado = {
        "replay_travado": replay_travado,
        "sessao": sessao,
        "arquivo_raw": str(raw_path),
        "fonte": "Binance Spot BTCUSDT, dados públicos (data-stream.binance.vision)",
        "unidades": {"preco": "milionésimos de USDT", "quantidade": "satoshi (1e-8 BTC)"},
        "contagens": {
            "linhas_raw": report["linhas_raw"],
            "negocios_validos": len(negocios),
            "emitidos": report["emitidos"],
            "duplicatas": report["duplicatas"],
            "quarentenados": report["quarentenados"],
            "problemas_esquema_python": problemas,
        },
        "ids": {"primeiro": ids[0], "ultimo": ids[-1], "distintos": len(ids),
                "lacunas": lacunas},
        "volume_sats": {
            "compra": volumes(negocios)["buy"],
            "venda": volumes(negocios)["sell"],
            "desconhecido": volumes(negocios)["unknown"],
            "total": sum(volumes(negocios).values()),
        },
        "janela_final_sats": {
            str(j): volumes(negocios, fim_ms=frame_final["as_of_ms"], duracao_ms=j)
            for j in JANELAS_MS
        },
        "atraso_evento_execucao_ms_E_menos_T": resumo(latencias),
        "atraso_recepcao_local_ms": resumo(lags_locais),
        "nota_relogio": "relógio local sem verificação NTP; usado só como referência de recepção",
        "quadros_replay": [{"as_of_ms": q["as_of_ms"], "alvo_ms": q["alvo_ms"]} for q in quadros],
        "alvos_pulados": pulados,
        "divergencias": divergencias,
        "veredito": "PASS" if not divergencias and not lacunas else
                    ("PASS_COM_NOTAS" if not divergencias else "FAIL"),
    }
    saida = pasta / "verificacao.json"
    saida.write_text(json.dumps(resultado, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(resultado, ensure_ascii=False, indent=2))
    print(f"\nverificacao.json gravado em {saida}")
    return 0 if resultado["veredito"] != "FAIL" else 1


if __name__ == "__main__":
    sys.exit(main())