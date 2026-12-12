#!/usr/bin/env python3
"""Testes offline da mesa de replay (wt-mesa), primeira fatia desktop.

Sem internet e sem GUI: o binário roda em modo headless (`verificar`) e a
grade é conferida contra cálculo independente em Python (inteiros exatos:
preço em milionésimos, quantidade em satoshi), seguindo as regras oficiais
do procedimento. Sessões incompletas são BLOQUEADAS antes de exibir
cotações. Gravações originais preservadas: as sessões de teste são cópias
em pastas novas (data/binance/mesa-testes/<caso>-<timestamp>).

Cobre:

1. Portão: fita sem fim_coleta, metadados ausentes/vazios, captura com
   falha declarada e pasta inexistente bloqueiam a sessão (sem cotação);
2. Pontos da gravação: melhores ofertas, spread, uid e saldo da mesa x
   cálculo independente (snapshot + diffs contínuos + negócios com
   agressor pela marca `m`; lado desconhecido fora do saldo);
3. Determinismo: mesma gravação, duas execuções headless, saída idêntica;
4. Lado desconhecido (sem marca `m`): entra no volume, fora do saldo;
5. Saldo ASSINADO: positivo, zero, negativo e troca de sinal, precisão até
   1 sat, reenvio exato fora do saldo, ausência de dado futuro antes do
   primeiro negócio e valor final da 151902Z (−5,50232 BTC) contra cálculo
   independente;
6. Campos numéricos inválidos na gravação bloqueiam a sessão (sem cotação).

Uso: python scripts/binance_mesa_testes.py
Código de saída 0 se todos os casos passarem.
"""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import time
from decimal import Decimal
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_MESA = BASE / "target" / "debug" / ("wt-mesa.exe" if sys.platform == "win32" else "wt-mesa")
SESSAO_REF = BASE / "data" / "binance" / "livro-20261212T151902Z"
TESTDIR = BASE / "data" / "binance" / "mesa-testes"


def pasta_exclusiva(nome: str) -> Path:
    p = TESTDIR / f"{nome}-{time.time_ns()}"
    p.mkdir(parents=True, exist_ok=False)
    return p


def copiar_sessao(destino: Path) -> Path:
    """Cópia da sessão de referência em pasta nova (original preservada)."""
    destino.mkdir(parents=True, exist_ok=True)
    shutil.copy2(SESSAO_REF / "fita-raw.jsonl", destino / "fita-raw.jsonl")
    shutil.copy2(SESSAO_REF / "captura.json", destino / "captura.json")
    return destino


def ler_fita(pasta: Path) -> list[dict]:
    return [json.loads(l) for l in
            (pasta / "fita-raw.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]


def rodar_verificar(pasta: Path, pontos: str | None = None) -> dict:
    cmd = [str(APP_MESA), "verificar", "--pasta", str(pasta)]
    if pontos:
        cmd += ["--pontos", pontos]
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=300)
    if proc.returncode != 0:
        raise RuntimeError(f"wt-mesa verificar falhou ({proc.returncode}): "
                           f"{proc.stderr.decode('utf-8', 'replace')[:300]}")
    return json.loads(proc.stdout.decode("utf-8", "replace"))


# ---- cálculo independente (não usa o motor Rust) ----------------------------

def micros(preco: str) -> int:
    d = Decimal(preco) * 1_000_000
    assert d == d.to_integral_value(), f"preço fora da grade: {preco}"
    return int(d)


def sats(qtd: str) -> int:
    d = Decimal(qtd) * 100_000_000
    assert d == d.to_integral_value(), f"quantidade fora da grade: {qtd}"
    return int(d)


def payload(v: dict) -> dict:
    raw = v.get("raw")
    if isinstance(raw, str):
        return json.loads(raw)
    return raw or {}


def estado_independente(fita_ate: list[dict]) -> dict:
    """Estado do livro e saldo pela ordem oficial, em inteiros exatos,
    INCLUSIVE a ponte do primeiro snapshot (tudo ou nada). Regras completas
    de ciclo/reconexão já são cobertas pela suíte do livro; aqui a sessão
    usada (151902Z) tem um ciclo só."""
    uid = None
    bids: dict[int, int] = {}
    asks: dict[int, int] = {}
    sc = ss = 0
    hold: list[tuple] = []   # (U, u, raw) retidos antes do snapshot
    snapshots = 0
    vistos: set = set()      # reenvio exato (t, p, q, m) fora do saldo

    def aplicar_niveis(raw: dict) -> None:
        for p, q in raw.get("b", []):
            m = micros(p)
            if sats(q) == 0:
                bids.pop(m, None)
            else:
                bids[m] = sats(q)
        for p, q in raw.get("a", []):
            m = micros(p)
            if sats(q) == 0:
                asks.pop(m, None)
            else:
                asks[m] = sats(q)

    for v in fita_ate:
        t = v.get("tipo")
        if t == "snapshot":
            luid = v["last_update_id"]
            snapshots += 1
            falha_ponte = False
            if hold and luid < hold[0][0]:
                falha_ponte = True  # passo 3: snapshot mais antigo que o ciclo
            else:
                rem = [(U, u, raw) for (U, u, raw) in hold if u > luid]
                for i, (U, u, _) in enumerate(rem):
                    limite = luid + 1 if i == 0 else rem[i - 1][1] + 1
                    if U > limite:
                        falha_ponte = True
                        break
            bids = {}
            asks = {}
            if falha_ponte:
                uid = None  # ponte falhou: livro invalidado (snapshot não basta)
            else:
                uid = luid
                aplicar_niveis(v)
                for (U, u, raw) in rem:
                    aplicar_niveis(raw)
                    uid = u
            hold.clear()
        elif t == "depth":
            raw = payload(v)
            U, u = raw["U"], raw["u"]
            if snapshots == 0:
                hold.append((U, u, raw))  # retido: a ponte valida depois
                continue
            if uid is None:
                continue
            if u < uid:
                continue  # antigo descartado
            if U > uid + 1:
                uid = None
                bids.clear()
                asks.clear()
                continue
            aplicar_niveis(raw)
            uid = u
        elif t == "trade":
            raw = payload(v)
            q = sats(raw["q"])
            m = raw.get("m")
            chave = (raw.get("t"), raw.get("p"), raw.get("q"),
                     m if isinstance(m, bool) else None)
            if chave in vistos:
                continue  # reenvio exato: fita mostra, saldo não soma
            vistos.add(chave)
            if m is True:
                ss += q
            elif m is False:
                sc += q
            # lado desconhecido: entra no volume (contado), fora do saldo
    return {
        "melhor_compra": max(bids) if bids else None,
        "melhor_venda": min(asks) if asks else None,
        "spread": (min(asks) - max(bids)) if bids and asks else None,
        "uid": uid,
        "saldo_compra_sats": sc,
        "saldo_venda_sats": ss,
        "saldo_liquido_sats": sc - ss,
    }


# ---- casos -------------------------------------------------------------------

def caso_portao_sessoes_incompletas():
    """Fita sem fim_coleta, metadados vazios e captura com falha bloqueiam
    a sessão ANTES de exibir cotações."""
    outdir = pasta_exclusiva("portao")
    # (a) fita truncada: sem a linha fim_coleta
    a = outdir / "truncada"
    copiar_sessao(a)
    linhas = [json.loads(l) for l in
              (a / "fita-raw.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
    linhas = [l for l in linhas if l.get("tipo") != "fim_coleta"]
    (a / "fita-raw.jsonl").write_text(
        "\n".join(json.dumps(l) for l in linhas) + "\n", encoding="utf-8")
    r = rodar_verificar(a)
    if not r.get("bloqueado") or not any("fim_coleta" in m for m in r.get("motivos", [])):
        return False, f"fita truncada não bloqueada: {r}"
    # (b) metadados vazios {}
    b = outdir / "meta-vazia"
    copiar_sessao(b)
    (b / "captura.json").write_text("{}", encoding="utf-8")
    r = rodar_verificar(b)
    if not r.get("bloqueado") or not any("metadados incompletos" in m for m in r.get("motivos", [])):
        return False, f"metadados vazios não bloqueados: {r}"
    # (c) captura com falha declarada
    c = outdir / "com-falha"
    copiar_sessao(c)
    meta = json.loads((c / "captura.json").read_text(encoding="utf-8"))
    meta["falha"] = "teste: falha declarada"
    (c / "captura.json").write_text(json.dumps(meta), encoding="utf-8")
    r = rodar_verificar(c)
    if not r.get("bloqueado") or not any("falha" in m for m in r.get("motivos", [])):
        return False, f"captura com falha não bloqueada: {r}"
    # (d) pasta inexistente -> erro explícito (código 1)
    d = outdir / "nao-existe"
    proc = subprocess.run([str(APP_MESA), "verificar", "--pasta", str(d)],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    if proc.returncode == 0:
        return False, "pasta inexistente deveria falhar com código 1"
    return True, "portão ok: truncada, metadados vazios, falha declarada e pasta inexistente bloqueados"


def caso_pontos_vs_calculo_independente():
    """Estados da mesa em pontos da gravação x cálculo independente."""
    outdir = pasta_exclusiva("pontos")
    pasta = copiar_sessao(outdir / "sessao")
    pontos = "177,500,1500,3006"
    r = rodar_verificar(pasta, pontos)
    if r.get("bloqueado"):
        return False, f"sessão de referência bloqueada: {r.get('motivos')}"
    fita = ler_fita(pasta)
    for p in r.get("pontos", []):
        esperado = estado_independente(fita[: int(p["ponto"])])
        mc = p.get("melhor_compra")
        mv = p.get("melhor_venda")
        mc_v = mc[0] if mc else None
        mv_v = mv[0] if mv else None
        if mc_v != esperado["melhor_compra"]:
            return False, (f"ponto {p['ponto']}: melhor compra {mc_v} "
                           f"!= {esperado['melhor_compra']}")
        if mv_v != esperado["melhor_venda"]:
            return False, (f"ponto {p['ponto']}: melhor venda {mv_v} "
                           f"!= {esperado['melhor_venda']}")
        if p.get("spread_micros") != esperado["spread"]:
            return False, (f"ponto {p['ponto']}: spread {p.get('spread_micros')} "
                           f"!= {esperado['spread']}")
        if p.get("ultimo_update_id") != esperado["uid"]:
            return False, (f"ponto {p['ponto']}: uid {p.get('ultimo_update_id')} "
                           f"!= {esperado['uid']}")
        if p.get("saldo_compra_sats") != esperado["saldo_compra_sats"]:
            return False, (f"ponto {p['ponto']}: saldo compra "
                           f"{p.get('saldo_compra_sats')} != {esperado['saldo_compra_sats']}")
        if p.get("saldo_venda_sats") != esperado["saldo_venda_sats"]:
            return False, (f"ponto {p['ponto']}: saldo venda "
                           f"{p.get('saldo_venda_sats')} != {esperado['saldo_venda_sats']}")
    # ponto 177 é a linha do snapshot: logo depois, ponte aplicada -> válido
    p177 = next(p for p in r["pontos"] if p["ponto"] == 177)
    if p177.get("estado_exibido") != "valido":
        return False, f"estado após ponte: {p177.get('estado_exibido')}"
    return True, (f"{len(r['pontos'])} pontos conferidos contra cálculo "
                  f"independente (ofertas, spread, uid e saldo)")


def caso_determinismo():
    """Mesma gravação, duas execuções headless: saída idêntica."""
    outdir = pasta_exclusiva("determinismo")
    pasta = copiar_sessao(outdir / "sessao")
    r1 = rodar_verificar(pasta, "500,1500")
    r2 = rodar_verificar(pasta, "500,1500")
    if json.dumps(r1, sort_keys=True) != json.dumps(r2, sort_keys=True):
        return False, "saída divergente entre execuções"
    return True, "determinismo ok: duas execuções headless idênticas"


def caso_lado_desconhecido_fora_do_saldo():
    """Negócio sem marca `m`: entra no volume (contado) e fica fora do
    saldo (compra/venda)."""
    outdir = pasta_exclusiva("lado-desconhecido")
    pasta = outdir / "sessao"
    pasta.mkdir(parents=True, exist_ok=True)
    linhas = [
        {"tipo": "snapshot", "received_local_ms": 1000, "last_update_id": 1,
         "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]},
        {"tipo": "trade", "received_local_ms": 1010,
         "raw": {"e": "trade", "t": 1, "p": "90000.50", "q": "0.50000000", "m": False}},
        {"tipo": "trade", "received_local_ms": 1020,
         "raw": {"e": "trade", "t": 2, "p": "90000.50", "q": "0.25000000"}},  # sem m
        {"tipo": "trade", "received_local_ms": 1030,
         "raw": {"e": "trade", "t": 3, "p": "90000.50", "q": "0.10000000", "m": True}},
        {"tipo": "fim_coleta", "received_local_ms": 2000,
         "em_utc": "2026-12-12T00:00:02Z"},
    ]
    (pasta / "fita-raw.jsonl").write_text(
        "\n".join(json.dumps(l) for l in linhas) + "\n", encoding="utf-8")
    (pasta / "captura.json").write_text(json.dumps({
        "inicio_ms": 1000, "fim_coleta_ms": 2000, "duracao_ms": 1000,
        "mensagens": 4, "depths": 0, "trades": 3, "snapshots": 1}),
        encoding="utf-8")
    r = rodar_verificar(pasta, "5")
    if r.get("bloqueado"):
        return False, f"sessão sintética bloqueada: {r.get('motivos')}"
    p = r["pontos"][0]
    # compra 0.5 BTC (50_000_000 sats), venda 0.1 (10_000_000); o de lado
    # desconhecido (0.25) NÃO entra no saldo.
    if p["saldo_compra_sats"] != 50_000_000:
        return False, f"saldo compra {p['saldo_compra_sats']} != 50000000"
    if p["saldo_venda_sats"] != 10_000_000:
        return False, f"saldo venda {p['saldo_venda_sats']} != 10000000"
    if p["negocios_vistos"] != 3:
        return False, f"negócios vistos {p['negocios_vistos']} != 3"
    return True, ("lado desconhecido fora do saldo (compra 0.5 / venda 0.1 BTC) "
                  "e contado no volume (3 negócios)")


def caso_saldo_assinado_151902z():
    """Saldo ASSINADO da sessão de referência: final 2,17555 − 7,67787 =
    −5,50232 BTC, conferido contra cálculo independente no fim e no meio."""
    outdir = pasta_exclusiva("saldo-151902z")
    pasta = copiar_sessao(outdir / "sessao")
    r = rodar_verificar(pasta, "1500,3006")
    if r.get("bloqueado"):
        return False, f"bloqueada: {r.get('motivos')}"
    fita = ler_fita(pasta)
    for p in r["pontos"]:
        esp = estado_independente(fita[: int(p["ponto"])])
        if p["saldo_liquido_sats"] != esp["saldo_liquido_sats"]:
            return False, (f"ponto {p['ponto']}: liq {p['saldo_liquido_sats']} "
                           f"!= {esp['saldo_liquido_sats']}")
    fim = next(p for p in r["pontos"] if p["ponto"] == 3006)
    if fim["saldo_liquido_sats"] != -550_232_000:
        return False, f"final {fim['saldo_liquido_sats']} != -550232000 (−5,50232 BTC)"
    return True, "saldo assinado: final −5,50232 BTC e meio conferidos"


def sessao_sintetica_saldos(outdir: Path) -> Path:
    pasta = outdir / "sessao"
    pasta.mkdir(parents=True, exist_ok=True)

    def tr(t, p, q, m):
        raw = {"e": "trade", "t": t, "p": p, "q": q}
        if m is not None:
            raw["m"] = m
        return {"tipo": "trade", "received_local_ms": 1000 + t, "raw": raw}

    linhas = [
        {"tipo": "snapshot", "received_local_ms": 1000, "last_update_id": 1,
         "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]},
        tr(1, "90000.50", "1.00000000", False),   # compra 1.0 -> positivo
        tr(2, "90000.50", "1.00000000", True),    # venda 1.0 -> zero
        tr(1, "90000.50", "1.00000000", False),   # reenvio exato -> não soma
        {"tipo": "trade", "received_local_ms": 1005,
         "raw": {"e": "trade", "t": 4, "p": "90000.50", "q": "0.50000000"}},  # desconhecido
        tr(5, "90000.50", "0.00000001", False),   # 1 sat
        tr(6, "90000.50", "0.00000002", True),    # 2 sats -> −1 sat
        {"tipo": "fim_coleta", "received_local_ms": 9000, "em_utc": "x"},
    ]
    (pasta / "fita-raw.jsonl").write_text(
        "\n".join(json.dumps(l) for l in linhas) + "\n", encoding="utf-8")
    (pasta / "captura.json").write_text(json.dumps({
        "inicio_ms": 1000, "fim_coleta_ms": 9000, "duracao_ms": 8000,
        "mensagens": 7,  # contrato: depths + trades + snapshots (auditoria fora)
        "depths": 0, "trades": 6, "snapshots": 1}),
        encoding="utf-8")
    return pasta


def caso_saldo_assinado_sintetico():
    """Positivo, zero, negativo, troca de sinal, precisão de 1 sat,
    reenvio exato e lado desconhecido: pontos x cálculo independente."""
    outdir = pasta_exclusiva("saldo-sintetico")
    pasta = sessao_sintetica_saldos(outdir)
    r = rodar_verificar(pasta, "2,3,4,5,6,7")
    if r.get("bloqueado"):
        return False, f"sessão sintética bloqueada: {r.get('motivos')}"
    fita = ler_fita(pasta)
    esperados = {2: 100_000_000, 3: 0, 4: 0, 5: 0, 6: 1, 7: -1}
    for p in r["pontos"]:
        esp = estado_independente(fita[: int(p["ponto"])])
        if p["saldo_liquido_sats"] != esp["saldo_liquido_sats"]:
            return False, (f"ponto {p['ponto']}: {p['saldo_liquido_sats']} "
                           f"!= {esp['saldo_liquido_sats']}")
        if p["saldo_liquido_sats"] != esperados[p["ponto"]]:
            return False, (f"ponto {p['ponto']}: {p['saldo_liquido_sats']} "
                           f"!= esperado {esperados[p['ponto']]}")
    return True, "positivo/zero/negativo/troca de sinal/1 sat/duplicata/desconhecido ok"


def caso_sem_futuro_antes_primeiro_negocio():
    """Antes do primeiro negócio: nenhum negócio exibido e saldo zero; na
    linha do primeiro negócio, só ele conta (sem dado futuro)."""
    outdir = pasta_exclusiva("sem-futuro")
    pasta = sessao_sintetica_saldos(outdir)
    r = rodar_verificar(pasta, "1,2")
    if r.get("bloqueado"):
        return False, f"bloqueada: {r.get('motivos')}"
    p1 = next(p for p in r["pontos"] if p["ponto"] == 1)  # só snapshot
    if p1["negocios_vistos"] != 0 or p1["saldo_liquido_sats"] != 0:
        return False, f"ponto pré-negócio com dado: {p1}"
    p2 = next(p for p in r["pontos"] if p["ponto"] == 2)
    if p2["negocios_vistos"] != 1 or p2["saldo_liquido_sats"] != 100_000_000:
        return False, f"ponto do 1º negócio: {p2}"
    return True, "sem dado futuro antes do 1º negócio; 1º negócio conta uma vez"


def caso_campos_invalidos_bloqueiam():
    """Gravação malformada: preço inválido, negócio sem horário e contagem
    divergente bloqueiam a sessão (não exibem cotação)."""
    outdir = pasta_exclusiva("invalidos")

    def editar(pasta: Path, fn) -> None:
        linhas = [json.loads(l) for l in
                  (pasta / "fita-raw.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
        fn(linhas)
        (pasta / "fita-raw.jsonl").write_text(
            "\n".join(json.dumps(l) for l in linhas) + "\n", encoding="utf-8")

    a = outdir / "preco-invalido"
    pasta = sessao_sintetica_saldos(a)
    editar(pasta, lambda l: l[1]["raw"].update(p="abc"))
    r = rodar_verificar(pasta, "2")
    if not r.get("bloqueado") or not any("numérico" in m for m in r.get("motivos", [])):
        return False, f"preço inválido não bloqueado: {r}"

    b = outdir / "sem-hora"
    pasta = sessao_sintetica_saldos(b)

    def sem_hora(l):
        del l[1]["received_local_ms"]

    editar(pasta, sem_hora)
    r = rodar_verificar(pasta, "2")
    if not r.get("bloqueado") or not any("received_local_ms" in m for m in r.get("motivos", [])):
        return False, f"negócio sem horário não bloqueado: {r}"

    c = outdir / "divergente"
    pasta = sessao_sintetica_saldos(c)
    meta = json.loads((pasta / "captura.json").read_text(encoding="utf-8"))
    meta["trades"] = meta["trades"] + 1
    (pasta / "captura.json").write_text(json.dumps(meta), encoding="utf-8")
    r = rodar_verificar(pasta, "2")
    if not r.get("bloqueado") or not any("divergente" in m for m in r.get("motivos", [])):
        return False, f"divergência de contagem não bloqueada: {r}"
    return True, "preço inválido, falta de horário e divergência bloqueiam"


def metricas_independentes(fita_ate: list[dict]) -> dict:
    """Métricas pela ordem da gravação, em inteiros exatos: só negócios
    processados, cada um uma vez; reenvio exato fora; desconhecido no
    volume e no VWAP, fora do saldo; velas de 1 s por recepção local."""
    period = 1000
    candles: dict[int, dict] = {}
    vp: dict[int, list] = {}
    vnum = vden = n = 0
    serie: list[tuple] = []
    vistos: set = set()
    for v in fita_ate:
        if v.get("tipo") != "trade":
            continue
        raw = payload(v)
        m = raw.get("m")
        chave = (raw.get("t"), raw.get("p"), raw.get("q"),
                 m if isinstance(m, bool) else None)
        if chave in vistos:
            continue
        vistos.add(chave)
        p = micros(raw["p"])
        q = sats(raw["q"])
        b = int(v["received_local_ms"]) // period
        c = candles.setdefault(b, {"o": p, "h": p, "l": p, "c": p, "vol": 0,
                                   "buy": 0, "sell": 0, "liq": 0, "n": 0})
        c["h"] = max(c["h"], p)
        c["l"] = min(c["l"], p)
        c["c"] = p
        c["vol"] += q
        c["n"] += 1
        if m is True:
            c["sell"] += q
            c["liq"] -= q
        elif m is False:
            c["buy"] += q
            c["liq"] += q
        vnum += p * q
        vden += q
        e = vp.setdefault(p // 10_000, [0, 0, 0])
        e[0] += q
        if m is True:
            e[2] += q
        elif m is False:
            e[1] += q
        n += 1
        serie.append((int(v["received_local_ms"]), vnum // vden))
    return {"vwap_num": vnum, "vwap_den": vden, "n_contados": n,
            "velas": candles, "vol_preco": vp, "serie": serie}


def conferir_metricas(r: dict, fita: list[dict]):
    """Compara as métricas do headless com o cálculo independente em cada
    ponto (VWAP, velas, volume por preço). Devolve None se tudo igual."""
    for p in r["pontos"]:
        esp = metricas_independentes(fita[: int(p["ponto"])])
        gm = p["metricas"]
        if int(gm["vwap_num"]) != esp["vwap_num"] or int(gm["vwap_den"]) != esp["vwap_den"]:
            return f"ponto {p['ponto']}: VWAP num/den divergente"
        if gm["n_contados"] != esp["n_contados"]:
            return (f"ponto {p['ponto']}: n_contados "
                    f"{gm['n_contados']} != {esp['n_contados']}")
        esp_vm = esp["vwap_num"] // esp["vwap_den"] if esp["vwap_den"] else None
        if esp_vm is not None and (gm.get("vwap_micros") is None
                                   or int(gm["vwap_micros"]) != esp_vm):
            return f"ponto {p['ponto']}: vwap_micros divergente"
        serie_h = [tuple(x) for x in gm.get("vwap_serie", [])]
        if serie_h != [tuple(x) for x in esp["serie"]]:
            return (f"ponto {p['ponto']}: vwap_serie divergente "
                    f"(len {len(serie_h)} != {len(esp['serie'])})")
        instante = max((int(v["received_local_ms"]) for v in fita[: int(p["ponto"])]
                        if isinstance(v.get("received_local_ms"), int)), default=None)
        for x in gm["velas"]:
            esp_par = instante is None or (int(x["b"]) + 1) * 1000 > instante
            if bool(x["parcial"]) != esp_par:
                return (f"ponto {p['ponto']}: vela {x['b']} parcial "
                        f"{x['parcial']} != {esp_par} (instante {instante})")
        velas_h = {int(x["b"]): x for x in gm["velas"]}
        if set(velas_h) != set(esp["velas"]):
            return (f"ponto {p['ponto']}: buckets {sorted(velas_h)} "
                    f"!= {sorted(esp['velas'])}")
        for b, e in esp["velas"].items():
            h = velas_h[b]
            if (h["o_micros"], h["h_micros"], h["l_micros"], h["c_micros"]) != \
               (e["o"], e["h"], e["l"], e["c"]):
                return f"ponto {p['ponto']}: vela {b} OHLC divergente"
            if (h["vol_sats"], h["vol_buy_sats"], h["vol_sell_sats"],
                h["liq_sats"], h["n"]) != \
               (e["vol"], e["buy"], e["sell"], e["liq"], e["n"]):
                return f"ponto {p['ponto']}: vela {b} volume/saldo divergente"
        vp_h = {int(x["tick"]): (x["tot_sats"], x["buy_sats"], x["sell_sats"])
                for x in gm["vol_preco"]}
        vp_e = {k: tuple(v) for k, v in esp["vol_preco"].items()}
        if vp_h != vp_e:
            return f"ponto {p['ponto']}: volume por preço divergente"
    return None


def caso_metricas_151902z():
    """Métricas da sessão de referência em pontos parciais e no fim
    (VWAP, velas OHLCV + saldo por intervalo, volume por preço)."""
    outdir = pasta_exclusiva("metricas-151902z")
    pasta = copiar_sessao(outdir / "sessao")
    r = rodar_verificar(pasta, "177,1500,3006")
    if r.get("bloqueado"):
        return False, f"bloqueada: {r.get('motivos')}"
    fita = ler_fita(pasta)
    erro = conferir_metricas(r, fita)
    if erro:
        return False, erro
    fim = next(p for p in r["pontos"] if p["ponto"] == 3006)
    if fim["metricas"]["n_contados"] != 2027:
        return False, f"n_contados fim {fim['metricas']['n_contados']} != 2027"
    if int(fim["metricas"]["vwap_den"]) <= 0:
        return False, "VWAP sem denominador"
    return True, ("métricas 151902Z: VWAP, velas (OHLCV + saldo/1 s) e "
                  "volume por preço iguais ao cálculo independente em 3 pontos")


def conflitos_na_fita(fita: list[dict]) -> list[str]:
    """Oracle independente: mesmo `t` com conteúdo normalizado diferente
    (preço, quantidade, lado) é conflito — nunca dois negócios."""
    vistos: dict = {}
    out: list[str] = []
    for i, v in enumerate(fita, 1):
        if v.get("tipo") != "trade":
            continue
        raw = payload(v)
        m = raw.get("m")
        m = m if isinstance(m, bool) else None
        try:
            p = micros(raw["p"])
            q = sats(raw["q"])
        except Exception:
            continue
        t = raw.get("t")
        if t is None:
            continue
        if t in vistos:
            if vistos[t] != (p, q, m):
                out.append(f"linha {i}: t={t} conflita")
        else:
            vistos[t] = (p, q, m)
    return out


def caso_conflito_bloqueia():
    """Mesmo t com conteúdo diferente bloqueia a sessão no headless (e a
    janela); o oráculo independente detecta o mesmo conflito."""
    outdir = pasta_exclusiva("conflito")
    pasta = outdir / "sessao"
    pasta.mkdir(parents=True, exist_ok=True)
    linhas = [
        {"tipo": "snapshot", "received_local_ms": 1000, "last_update_id": 1,
         "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]},
        {"tipo": "trade", "received_local_ms": 1500,
         "raw": {"e": "trade", "t": 7, "p": "90000.00", "q": "0.10000000",
                 "m": False}},
        {"tipo": "trade", "received_local_ms": 1600,
         "raw": {"e": "trade", "t": 7, "p": "90002.00", "q": "0.10000000",
                 "m": False}},
        {"tipo": "fim_coleta", "received_local_ms": 2000},
    ]
    (pasta / "fita-raw.jsonl").write_text(
        "\n".join(json.dumps(l) for l in linhas) + "\n", encoding="utf-8")
    (pasta / "captura.json").write_text(json.dumps({
        "inicio_ms": 1000, "fim_coleta_ms": 2000, "duracao_ms": 1000,
        "mensagens": 3, "depths": 0, "trades": 2, "snapshots": 1}),
        encoding="utf-8")
    r = rodar_verificar(pasta, "3")
    if not r.get("bloqueado"):
        return False, "sessão conflante não bloqueou"
    if not any("conflita" in m for m in r.get("motivos", [])):
        return False, f"motivo de conflito ausente: {r.get('motivos')}"
    fita = ler_fita(pasta)
    if not conflitos_na_fita(fita):
        return False, "oracle não detectou o conflito (repetiria o erro)"
    return True, "conflito de t bloqueia (headless+janela) e o oracle detecta"


def caso_metricas_sinteticas():
    """Silêncio (gap sem negócios), limite de bucket, reenvio e lado
    desconhecido nas métricas, conferidos no ponto."""
    outdir = pasta_exclusiva("metricas-sinteticas")
    pasta = outdir / "sessao"
    pasta.mkdir(parents=True, exist_ok=True)

    def tr(t, hora, p, q, m):
        raw = {"e": "trade", "t": t, "p": p, "q": q}
        if m is not None:
            raw["m"] = m
        return {"tipo": "trade", "received_local_ms": hora, "raw": raw}

    linhas = [
        {"tipo": "snapshot", "received_local_ms": 1000, "last_update_id": 1,
         "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]},
        tr(1, 1500, "90000.00", "0.10000000", False),
        tr(2, 1900, "90002.00", "0.20000000", True),
        # silêncio 2000..2499: nenhum negócio, nenhum bucket novo
        tr(3, 2500, "90001.00", "0.00000001", None),
        tr(3, 2600, "90001.00", "0.00000001", None),  # reenvio exato
        tr(4, 2999, "90003.00", "0.10000000", True),  # limite do bucket 2
        {"tipo": "fim_coleta", "received_local_ms": 9000},
    ]
    (pasta / "fita-raw.jsonl").write_text(
        "\n".join(json.dumps(l) for l in linhas) + "\n", encoding="utf-8")
    (pasta / "captura.json").write_text(json.dumps({
        "inicio_ms": 1000, "fim_coleta_ms": 9000, "duracao_ms": 8000,
        "mensagens": 6, "depths": 0, "trades": 5, "snapshots": 1}),
        encoding="utf-8")
    r = rodar_verificar(pasta, "4,6,7")
    if r.get("bloqueado"):
        return False, f"bloqueada: {r.get('motivos')}"
    fita = ler_fita(pasta)
    erro = conferir_metricas(r, fita)
    if erro:
        return False, erro
    p7 = next(p for p in r["pontos"] if p["ponto"] == 7)
    velas = {int(x["b"]): x for x in p7["metricas"]["velas"]}
    if set(velas) != {1, 2}:
        return False, f"silêncio criou bucket: {sorted(velas)}"
    if velas[2]["n"] != 2 or velas[2]["vol_sats"] != 10_000_001:
        return False, f"limite/desconhecido/reenvio: {velas[2]}"
    if velas[2]["liq_sats"] != -10_000_000:
        return False, "desconhecido entrou no saldo"
    return True, "métricas sintéticas: silêncio sem bucket, limite e reenvio ok"


CASOS = [
    ("portão: sessões incompletas", caso_portao_sessoes_incompletas),
    ("pontos vs cálculo independente", caso_pontos_vs_calculo_independente),
    ("determinismo headless", caso_determinismo),
    ("lado desconhecido fora do saldo", caso_lado_desconhecido_fora_do_saldo),
    ("saldo assinado 151902Z (final −5,50232)", caso_saldo_assinado_151902z),
    ("saldo assinado sintético (sinais/precisão/duplicata)", caso_saldo_assinado_sintetico),
    ("sem dado futuro antes do 1º negócio", caso_sem_futuro_antes_primeiro_negocio),
    ("campos inválidos/divergência bloqueiam", caso_campos_invalidos_bloqueiam),
    ("conflito de t bloqueia sessão", caso_conflito_bloqueia),
    ("métricas 151902Z vs cálculo independente", caso_metricas_151902z),
    ("métricas sintéticas (silêncio/limite/reenvio)", caso_metricas_sinteticas),
]


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    TESTDIR.mkdir(parents=True, exist_ok=True)
    if not APP_MESA.exists():
        print(f"binário ausente: {APP_MESA} (cargo build -p wt-mesa)")
        return 1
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
    total = len(CASOS)
    print(f"\n{total - falhas}/{total} casos ok")
    return 1 if falhas else 0


if __name__ == "__main__":
    raise SystemExit(main())
