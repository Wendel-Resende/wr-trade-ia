#!/usr/bin/env python3
"""Verificação independente da fita Binance Spot gravada e do replay no motor.

Não usa a lógica Rust para calcular os valores esperados: refaz as contas com
`decimal.Decimal` direto sobre a gravação crua e compara com o que o motor
(`wt_binance` + `wt_flow`) devolveu, QUADRO A QUADRO:

1. Integridade da gravação: linhas JSON válidas, esquema `@trade`, IDs sem
   salto (lacunas listadas, nunca renumeradas), duplicatas idênticas.
2. Em cada ponto solicitado: volume acumulado, contagem, preço último, hora do
   último negócio e janelas de 15 s e 60 s conferidos contra a fita BRUTA até
   aquele ponto (mesma fronteira do motor: intervalo aberto à esquerda,
   fechado à direita, sobre a hora de execução T). Esperado e obtido ficam no
   relatório, lado a lado.
3. Atrasos: diferença entre hora do evento e hora da execução na Binance (E-T)
   e recepção local menos E. Nenhum dos dois é apresentado como atraso de rede
   comprovado; relógio local sem verificação NTP.
4. PASS só sai limpo sem erro de esquema, sem quarentena, sem queda de
   conexão registrada, sem aviso de silêncio e sem saída incompleta de
   qualquer processo. Qualquer um desses casos limita o veredito a
   PASS_COM_NOTAS ou FAIL, com o motivo no relatório.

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
    """Parseia a gravação crua. Devolve (negocios, problemas)."""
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
            price = dec_to_int(str(payload["p"]), 8)
            if price is not None and price % 100 != 0:
                price = None  # precisão além de milionésimos
            if price is not None:
                price //= 100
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


def dedup(negocios):
    """Uma ocorrência por ID, na ordem de chegada (como o motor)."""
    vistos = set()
    out = []
    for x in negocios:
        if x["t"] in vistos:
            continue
        vistos.add(x["t"])
        out.append(x)
    return out


def volumes_ate(negocios, id_set, fim_ms=None, duracao_ms=None):
    """Volumes por lado em satoshi sobre negócios cujo ID está no prefixo da
    fita (`id_set`) e, opcionalmente, T no intervalo (fim - duração, fim] —
    mesma fronteira do motor. `negocios` deve ser a lista deduplicada; a
    duplicata conta uma vez."""
    vol = {"buy": 0, "sell": 0, "unknown": 0}
    for x in negocios:
        if x["t"] not in id_set:
            continue
        if fim_ms is not None and not (fim_ms - duracao_ms < x["T"] <= fim_ms):
            continue
        vol[x["side"] or "unknown"] += x["qty"]
    return vol


def continuity(negocios):
    """Sobre a lista BRUTA (com repetições): lacunas de IDs e classificação
    das repetições. Repetição idêntica é reenvio legítimo (o motor conta sem
    somar volume); repetição com conteúdo diferente é conflito (vai para
    quarentena na normalização)."""
    ids = sorted({x["t"] for x in negocios})
    lacunas = []
    for a, b in zip(ids, ids[1:]):
        if b > a + 1:
            lacunas.append({"de": a, "ate": b, "ausentes": b - a - 1})
    primeiro = {}
    identicas = 0
    conflitantes = []
    for x in negocios:
        base = primeiro.get(x["t"])
        if base is None:
            primeiro[x["t"]] = x
            continue
        mesmo = (base["T"] == x["T"] and base["E"] == x["E"]
                 and base["price"] == x["price"] and base["qty"] == x["qty"]
                 and base["side"] == x["side"])
        if mesmo:
            identicas += 1
        else:
            conflitantes.append({"id": x["t"], "linha": x["linha"]})
    return lacunas, identicas, conflitantes, ids


def ultimo_negocio_preservado(ultimo_raw, fita_ids, detalhe_quarentena):
    """O último negócio válido da gravação não pode ser descartado em
    silêncio: precisa estar na fita. A única justificativa aceita é uma
    quarentena ESPECÍFICA da própria linha dele; qualquer outra quarentena
    não justifica a ausência."""
    if not fita_ids:
        return False
    if ultimo_raw["t"] in fita_ids:
        return True
    return any(q.get("line") == ultimo_raw["linha"]
               for q in (detalhe_quarentena or []))


def colocar_quadros(fita, alvos_ms):
    """Posições de quadro seguras para o wt_flow sobre a fita já normalizada
    pelo Rust: um quadro com relógio F após o negócio i exige received_i <= F
    < received_{i+1} e F crescente. Sem posição válida para um alvo, o alvo é
    pulado (registrado; o veredito não pode sair PASS limpo com ponto pulado)."""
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
    # Quadro final após o último negócio da fita. A referência é o MAIOR
    # recebido de toda a fita (não o da última linha): uma duplicata reenviada
    # traz hora de evento antiga e não pode encolher o quadro final.
    fim = max(x["received_ms"] for x in fita) + 1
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


def esperado_para(fita, i, negocios):
    """Esperado independente para o quadro na posição i: tudo que a gravação
    crua tem nos IDs presentes no prefixo fita[0..=i], com Decimal. Uma
    duplicata reenviada traz ID antigo e não pode excluir negócios mais
    novos do prefixo."""
    primeiro = {}
    for j in range(i + 1):
        primeiro.setdefault(fita[j]["seq"], j)
    id_set = set(primeiro)
    vol = volumes_ate(negocios, id_set)
    por_id = {x["t"]: x for x in negocios}
    ultimo = por_id[max(primeiro, key=primeiro.get)] if primeiro else None
    return {
        "id_set": id_set,
        "contagem": len(id_set),
        "volume": vol,
        "preco_ultimo_micros": ultimo["price"] if ultimo else None,
        "hora_ultimo_negocio_ms": ultimo["T"] if ultimo else None,
    }


def conferir_quadro(frame, esperado, negocios, as_of_ms):
    """Compara um quadro do motor com o esperado, incluindo janelas 15/60 s.
    Devolve a lista de divergências (vazia = quadro confere)."""
    div = []

    def cmp(nome, obtido, esper):
        if obtido != esper:
            div.append({"item": nome, "obtido": obtido, "esperado": esper})

    acc = frame.get("accumulated") or {}
    cmp("acumulado.compra_sats", acc.get("buy"), esperado["volume"]["buy"])
    cmp("acumulado.venda_sats", acc.get("sell"), esperado["volume"]["sell"])
    cmp("acumulado.desconhecido_sats", acc.get("unknown"), esperado["volume"]["unknown"])
    cmp("contagem.aceitos", frame.get("accepted"), esperado["contagem"])
    cmp("preco_ultimo_micros", frame.get("last_price_micros"), esperado["preco_ultimo_micros"])
    cmp("hora_ultimo_negocio_ms", frame.get("last_trade_ms"), esperado["hora_ultimo_negocio_ms"])
    for janela in JANELAS_MS:
        w = next((w for w in frame.get("windows", [])
                  if w.get("duration_ms") == janela), None)
        if w is None:
            div.append({"item": f"janela_{janela}.omitida", "obtido": None,
                        "esperado": "quadro deveria conter a janela"})
            continue
        vol = volumes_ate(negocios, esperado["id_set"],
                          fim_ms=as_of_ms, duracao_ms=janela)
        cmp(f"janela_{janela}.compra", (w.get("volume") or {}).get("buy"), vol["buy"])
        cmp(f"janela_{janela}.venda", (w.get("volume") or {}).get("sell"), vol["sell"])
        cmp(f"janela_{janela}.desconhecido", (w.get("volume") or {}).get("unknown"), vol["unknown"])
    return div


def rodar(cmd, entrada: str):
    proc = subprocess.run(cmd, input=entrada.encode("utf-8"),
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    return (proc.returncode, proc.stdout.decode("utf-8", "replace"),
            proc.stderr.decode("utf-8", "replace"))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--raw", required=True, help="fita-raw.jsonl da captura")
    parser.add_argument("--sessao", default=None, help="session da fita (padrão: nome da pasta)")
    parser.add_argument("--frames", default=None,
                        help="arquivo com quadros de motor já gravados (teste "
                             "dirigido com saída possivelmente adulterada); "
                             "não executa o replay")
    args = parser.parse_args()

    raw_path = Path(args.raw)
    if not raw_path.exists():
        print(f"arquivo não encontrado: {raw_path}", file=sys.stderr)
        return 2
    pasta = raw_path.parent
    sessao = args.sessao or pasta.name

    negocios_raw, problemas = ler_raw(raw_path)
    if not negocios_raw:
        print("gravação sem negócios válidos", file=sys.stderr)
        return 1
    negocios = dedup(negocios_raw)  # volumes sem dupla contagem
    lacunas, identicas, conflitantes, ids = continuity(negocios_raw)

    # metadados da captura, quando existirem ao lado da gravação
    captura_meta = {}
    meta_path = pasta / "captura.json"
    if meta_path.exists():
        try:
            captura_meta = json.loads(meta_path.read_text(encoding="utf-8"))
        except Exception:
            captura_meta = {"erro_leitura": "captura.json"}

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
    divergencias = []
    pontos = []
    pulados = []
    frames = []
    replay_travado = None
    if not fita:
        divergencias.append({"item": "fita", "obtido": "vazia",
                             "esperado": "ao menos um negócio normalizado"})
    else:
        alvos = [fita[0]["time_ms"] + j * 15_000 for j in (1, 2, 3, 4)]
        quadros, pulados = colocar_quadros(fita, alvos)
        entrada = "\n".join(montar_entrada(fita, quadros, header)) + "\n"
        if args.frames:
            # teste dirigido: usa quadros já gravados (saída possivelmente
            # adulterada) em vez de executar o replay
            quadros_path = Path(args.frames)
            if not quadros_path.exists():
                print(f"arquivo de quadros não encontrado: {quadros_path}",
                      file=sys.stderr)
                return 2
            frames = [json.loads(l) for l in
                      quadros_path.read_text(encoding="utf-8").splitlines()
                      if l.strip()]
        else:
            rc, out, err = rodar([str(APP_FLOW)], entrada)
            frames = [json.loads(l) for l in out.splitlines() if l.strip()]
            if rc != 0:
                replay_travado = err.strip()
                print(f"wt_flow travou ({rc}): {replay_travado}", file=sys.stderr)
                print("nota: lacuna de IDs trava o replay no ponto exato; nada é renumerado.",
                      file=sys.stderr)
            # evidência: quadros exatamente como o motor devolveu
            if out.strip():
                (pasta / "quadros-motor.jsonl").write_text(
                    "\n".join(out.splitlines()) + "\n", encoding="utf-8")
        if len(frames) != len(quadros):
            divergencias.append({
                "item": "quadros.saida_incompleta",
                "obtido": len(frames), "esperado": len(quadros)})
        for q, frame in zip(quadros, frames):
            esperado = esperado_para(fita, q["pos"], negocios)
            div = conferir_quadro(frame, esperado, negocios, q["as_of_ms"])
            # Três valores de horário são distintos e gravados separados:
            # alvo do ponto, as_of ENVIADO ao motor e as_of RETORNADO. Se o
            # retornado divergir do enviado, é falha — inclusive no quadro
            # final (alvo None).
            if frame.get("as_of_ms") != q["as_of_ms"]:
                div.append({"item": "as_of.retornado_diverge_do_enviado",
                            "obtido": frame.get("as_of_ms"),
                            "esperado": q["as_of_ms"]})
            if div:
                divergencias.extend({**d, "quadro_as_of_ms": q["as_of_ms"]} for d in div)
            esperado_janelas = {}
            for janela in JANELAS_MS:
                esperado_janelas[str(janela)] = volumes_ate(
                    negocios, esperado["id_set"],
                    fim_ms=q["as_of_ms"], duracao_ms=janela)
            obtido_janelas = {}
            for w in frame.get("windows", []):
                obtido_janelas[str(w.get("duration_ms"))] = w.get("volume")
            pontos.append({
                "alvo_ms": q["alvo_ms"],
                "as_of_ms_enviado": q["as_of_ms"],
                "as_of_ms_retornado": frame.get("as_of_ms"),
                "desvio_vs_alvo_ms": (frame.get("as_of_ms") - q["alvo_ms"])
                                     if q["alvo_ms"] is not None else None,
                "esperado": {k: v for k, v in esperado.items() if k != "id_set"},
                "esperado_por_janela": esperado_janelas,
                "obtido": {
                    "accumulated": frame.get("accumulated"),
                    "accepted": frame.get("accepted"),
                    "duplicates": frame.get("duplicates"),
                    "last_price_micros": frame.get("last_price_micros"),
                    "last_trade_ms": frame.get("last_trade_ms"),
                },
                "obtido_por_janela": obtido_janelas,
                "divergencias": div,
            })
        for alvo in pulados:
            divergencias.append({
                "item": "quadro.ponto_nao_verificado", "obtido": None,
                "esperado": f"ponto {alvo} sem posição de quadro válida"})

    # ---- contagens entre gravação crua, normalização e motor
    def conferir(nome, obtido, esper):
        if obtido != esper:
            divergencias.append({"item": nome, "obtido": obtido, "esperado": esper})

    dups_motor = frames[-1].get("duplicates") if frames else None
    conferir("contagem.brutas_validas", len(negocios_raw), len(ids) + identicas)
    conferir("normalizacao.linhas", report["linhas_raw"],
             len(negocios_raw) + len(problemas))
    if fita:
        conferir("fita.linhas", len(fita), report["emitidos"] + report["duplicatas"])
        # Fontes de duplicatas nunca se misturam: repetições idênticas da
        # gravação bruta, contagem do NORMALIZADOR e contagem do MOTOR
        # (quadro final, cumulativo) são comparadas separadamente.
        conferir("normalizador.duplicatas_vs_repeticoes_identicas_brutas",
                 report["duplicatas"], identicas)
        if frames:
            conferir("motor.duplicatas_vs_repeticoes_identicas_brutas",
                     dups_motor, identicas)
            conferir("motor.duplicatas_vs_normalizador",
                     dups_motor, report["duplicatas"])
        fita_ids = {x["seq"] for x in fita}
        if not ultimo_negocio_preservado(negocios_raw[-1], fita_ids,
                                         report.get("detalhe_quarentena")):
            divergencias.append({
                "item": "ultimo_negocio_descartado",
                "obtido": negocios_raw[-1]["t"],
                "esperado": "presente na fita ou quarentena específica da "
                            "própria linha (não qualquer quarentena)"})
        # IDs e totais da fita contra os brutos, com rejeições específicas
        # por linha: nenhum ID que não veio dos brutos na fita; todo ID
        # bruto válido está na fita ou tem quarentena da própria linha.
        quarentena_linhas = {q.get("line")
                             for q in report.get("detalhe_quarentena", [])}
        conferir("fita.ids_fora_dos_brutos",
                 sorted(fita_ids - {x["t"] for x in negocios_raw}), [])
        sem_fita_sem_quarentena = [
            {"id": x["t"], "linha": x["linha"]} for x in negocios_raw
            if x["t"] not in fita_ids and x["linha"] not in quarentena_linhas]
        conferir("brutos_fora_da_fita_sem_quarentena_especifica",
                 sem_fita_sem_quarentena[:10], [])
        vol_fita = 0
        vistos = set()
        for x in fita:
            if x["seq"] not in vistos:
                vistos.add(x["seq"])
                vol_fita += x["quantity"]
        conferir("fita.volume_unico_vs_brutos_dedup", vol_fita,
                 sum(x["qty"] for x in negocios))

    # ---- atrasos e recepção (sem atribuir causa comprovada)
    latencias = [x["E"] - x["T"] for x in negocios]
    lags_locais = [x["lag_local"] for x in negocios if x["lag_local"] is not None]

    def resumo(vals):
        if not vals:
            return None
        return {"min": min(vals), "mediana": int(statistics.median(vals)),
                "p95": pct(vals, 95), "max": max(vals)}

    # ---- veredito sem PASS silencioso
    notas = []
    if problemas:
        notas.append(f"{len(problemas)} linha(s) com erro de esquema na gravação crua")
    if report.get("quarentenados"):
        notas.append(f"{report['quarentenados']} negócio(s) em quarentena na normalização")
    if report.get("lacunas_ids"):
        notas.append("lacuna(s) de IDs na gravação")
    if conflitantes:
        notas.append(f"{len(conflitantes)} repetição(ões) conflituante(s) de ID na "
                     f"gravação crua (devem estar em quarentena)")
    quedas = captura_meta.get("quedas") or []
    if quedas:
        notas.append(f"{len(quedas)} queda(s) de conexão registrada(s) na captura")
    if captura_meta and "erro_leitura" in captura_meta:
        notas.append("captura.json ilegível; metadados da captura não puderam ser conferidos")
    if captura_meta.get("interrompido_pelo_usuario"):
        notas.append("captura interrompida pelo usuário; fita parcial preservada")
    if captura_meta.get("falha_de_escrita"):
        notas.append(f"falha de escrita na captura: {captura_meta['falha_de_escrita']}")
    if captura_meta and "fim_coleta_ms" not in captura_meta \
            and captura_meta.get("silencio_final_ms", 0) > 0:
        notas.append("gravação antiga mediu o silêncio final após o fechamento do "
                     "socket; nesse aspecto a sessão é inconclusiva (metadados "
                     "originais não foram alterados)")
    if captura_meta.get("aviso_silencio_final"):
        notas.append(captura_meta["aviso_silencio_final"])
    if captura_meta.get("falha"):
        notas.append(f"captura incompleta: {captura_meta['falha']}")
    if replay_travado:
        notas.append(f"replay travado: {replay_travado}")
    if pulados:
        notas.append(f"{len(pulados)} ponto(s) solicitado(s) sem quadro")

    if divergencias:
        veredito = "FAIL"
    elif notas:
        veredito = "PASS_COM_NOTAS"
    else:
        veredito = "PASS"

    resultado = {
        "veredito": veredito,
        "notas": notas,
        "divergencias": divergencias,
        "sessao": sessao,
        "arquivo_raw": str(raw_path),
        "fonte": "Binance Spot BTCUSDT, dados públicos (data-stream.binance.vision)",
        "unidades": {"preco": "milionésimos de USDT", "quantidade": "satoshi (1e-8 BTC)"},
        "contagens": {
            "linhas_raw": report["linhas_raw"],
            "linhas_validas_na_gravacao": len(negocios_raw),
            "ids_unicos": len(ids),
            "repeticoes_identicas": identicas,
            "repeticoes_conflitantes": conflitantes,
            "emitidos": report["emitidos"],
            "duplicatas_normalizador": report["duplicatas"],
            "duplicatas_motor": dups_motor,
            "quarentenados": report["quarentenados"],
            "problemas_esquema_python": problemas,
        },
        "ids": {"primeiro": ids[0], "ultimo": ids[-1], "distintos": len(ids),
                "lacunas": lacunas},
        "volume_sats": (lambda v: {
            "compra": v["buy"], "venda": v["sell"],
            "desconhecido": v["unknown"], "total": v["buy"] + v["sell"] + v["unknown"],
        })(volumes_ate(negocios, set(ids))),
        "pontos_verificados": pontos,
        "atraso_evento_menos_execucao_E_menos_T": {
            **resumo(latencias),
            "nota": "diferença entre hora do evento e hora da execução na Binance; "
                    "não é atraso de rede",
        },
        "recepcao_local_menos_E": {
            **(resumo(lags_locais) or {}),
            "nota": "relógio local sem verificação NTP; referência de recepção, "
                    "não causa comprovada de atraso nem de descalibração",
            "normalizacao": report.get("recebimento_local"),
        },
        "captura": {k: captura_meta.get(k)
                    for k in ("inicio_utc", "fim_utc", "duracao_ms", "mensagens",
                              "conexoes_tentadas", "conexoes_estabelecidas",
                              "quedas", "silencio_final_ms", "maior_silencio_ms",
                              "aviso_silencio_final", "falha")
                    if k in captura_meta},
    }
    saida = pasta / "verificacao.json"
    saida.write_text(json.dumps(resultado, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: resultado[k] for k in
                      ("veredito", "notas", "divergencias", "contagens", "ids")},
                     ensure_ascii=False, indent=2))
    print(f"\nverificacao.json gravado em {saida}")
    return 0 if veredito != "FAIL" else 1


if __name__ == "__main__":
    sys.exit(main())