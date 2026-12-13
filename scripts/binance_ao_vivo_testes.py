#!/usr/bin/env python3
"""Testes controlados da leitura pública ao vivo da mesa (WT Trade IA).

O caminho ao vivo da mesa (wt-mesa --ao-vivo) consome a fita gravada pelo
procedimento oficial de captura (scripts/binance_livro_capture.py) com o
MESMO motor do replay. Estes casos verificam, com conexões FALSAS
(determinísticas, sem rede):

  1. queda + lacuna de update IDs + ressincronização com snapshot novo;
  2. silêncio final sinalizado pela captura;
  3. reconciliação vivo × replay nos MESMOS eventos controlados;
  4. (com --publico) captura pública curta real e reconciliação vivo × replay.

Nada aqui usa credencial, ordem, sinal ou conta. Saída: um caso por linha
no formato do demais suites; código 1 se qualquer caso falhar.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import subprocess
import sys
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
TESTDIR = BASE / "data" / "binance" / "mesa-testes"
MESA = BASE / "target" / "debug" / "wt-mesa.exe"


def carregar_mod(nome: str, arq: Path):
    spec = importlib.util.spec_from_file_location(nome, arq)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


BLT = carregar_mod("blt", BASE / "scripts" / "binance_livro_testes.py")


def rodar_mesa(*args: str) -> dict:
    proc = subprocess.run([str(MESA), *args], stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, timeout=120)
    if proc.returncode != 0:
        raise RuntimeError(f"wt-mesa {' '.join(args)} falhou: "
                           f"{proc.stderr.decode('utf-8', 'replace')[:300]}")
    return json.loads(proc.stdout.decode("utf-8", "replace").splitlines()[-1])


def fita(outdir: Path):
    return [json.loads(l) for l in
            (outdir / "fita-raw.jsonl").read_text(encoding="utf-8")
            .splitlines() if l.strip()]


def caso_queda_lacuna_ressincronizacao():
    """Queda no meio, reconexão com lacuna de U, ressinc com snapshot novo."""
    outdir = BLT.pasta_exclusiva("ao-vivo-queda-lacuna")
    # conexão 1: ponte inicial válida, depois queda
    c1 = {"messages": [BLT.msg_depth(500, 501), BLT.msg_depth(502, 503),
                       BLT.msg_trade(1)], "queda_apos": 2}
    # conexão 2: U pula a sequência esperada (lacuna) + negócio
    c2 = {"messages": [BLT.msg_depth(520, 521), BLT.msg_trade(2)]}
    snaps = {"n": 0}

    def fabrica_snapshot():
        snaps["n"] += 1
        # primeiro snapshot uid 500 (ponte inicial); ressinc uid 519
        return {"last_update_id": 500 if snaps["n"] == 1 else 519,
                "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}

    meta = BLT.rodar_captura_livro(outdir, [c1, c2], segundos=6.0,
                                   fabrica_snapshot=fabrica_snapshot)
    f = fita(outdir)
    tipos = [l["tipo"] for l in f]
    if "periodo_invalido" not in tipos:
        return False, f"lacuna não gravada como período inválido: {tipos}"
    decs = [l.get("decisao") for l in f if l["tipo"] == "decisao"]
    if not any("ressinc" in str(d) or "snapshot" in str(d) for d in decs):
        return False, f"decisões de ressinc ausentes: {decs}"
    quadros, rel, _ = BLT.rodar_replay(outdir / "fita-raw.jsonl")
    if (rel or {}).get("resincronizacoes", 0) < 1:
        return False, f"replay sem ressincronização: {rel}"
    return True, (f"queda+lacuna+ressinc na fita; replay com "
                  f"{rel['resincronizacoes']} ressinc, estado final "
                  f"{(rel.get('estado_final') or {}).get('estado')}")


def caso_silencio_sinalizado():
    """Captura termina com silêncio longo: sinaliza em meta."""
    outdir = BLT.pasta_exclusiva("ao-vivo-silencio")
    msgs = [BLT.msg_depth(500, 501), BLT.msg_trade(1)]
    meta = BLT.rodar_captura_livro(outdir, [{"messages": msgs}],
                                   segundos=8.0,
                                   fabrica_snapshot=BLT.SNAP_OK)
    sil = meta.get("silencio_final_ms", 0)
    if sil <= 4000:
        return False, f"silêncio final não sinalizado: {sil} ms"
    return True, f"silêncio final {sil} ms sinalizado em captura.json"


def reconciliar(outdir: Path, pontos: str = "1"):
    """vivo (caminho ao vivo) × verificar (caminho replay) nos mesmos eventos."""
    vivo = rodar_mesa("vivo", "--pasta", str(outdir), "--pontos", pontos)
    ver = rodar_mesa("verificar", "--pasta", str(outdir), "--pontos", pontos)
    return vivo, ver


def comparar_pontos(vivo: dict, ver: dict) -> str | None:
    """Igualdade campo a campo entre os dois caminhos nos mesmos pontos:
    linha, uid, melhores ofertas, negócio, contagens, saldo, VWAP,
    motivos. Distingue idade real (vivo) de relógio da gravação (replay)."""
    a = vivo.get("pontos") or []
    b = ver.get("pontos") or []
    if not a or not b:
        return ("listas de pontos vazias: nada observado/reconciliado "
                f"(vivo {len(a)} vs replay {len(b)})")
    if len(a) != len(b):
        return f"nº de pontos difere: vivo {len(a)} vs replay {len(b)}"
    campos = ["uid", "melhor_compra", "melhor_venda", "spread_micros",
              "ultimo_update_id", "saldo_compra_sats", "saldo_venda_sats",
              "saldo_liquido_sats", "negocios_vistos", "n_contados",
              "vwap_micros", "ultimo_negocio", "instante_ms", "bloqueios"]
    anterior = -1
    for pa, pb in zip(a, b):
        if pa.get("ponto") != pb.get("ponto"):
            return (f"pontos não correspondentes: vivo {pa.get('ponto')} vs "
                    f"replay {pb.get('ponto')}")
        if pa["ponto"] <= anterior:
            return f"pontos fora de ordem: {pa['ponto']}"
        anterior = pa["ponto"]
        for c in campos:
            if pa.get(c) != pb.get(c):
                return (f"ponto {pa.get('ponto')}: campo {c} difere: "
                        f"vivo {pa.get(c)!r} vs replay {pb.get(c)!r}")
        if pa.get("idade_real_ms") is None:
            return "idade real ausente no caminho vivo"
    return None


def _rel_module():
    import importlib.util
    p = Path(__file__).resolve().parent / "binance_ao_vivo_relatorio.py"
    spec = importlib.util.spec_from_file_location("binance_ao_vivo_relatorio", p)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def caso_validar_observacoes_negativos():
    """Negativos do validador de observações (fases, ordem, instantes, fim)."""
    mod = _rel_module()
    base = dict(origem="Binance Spot ao vivo", instante_ms=10, fila=0, uid="5")
    ok = [dict(base, wall_ms=10, linha=1, ciclo="ativo"),
          dict(base, wall_ms=20, linha=1, ciclo="ativo"),
          dict(base, wall_ms=30, linha=1, ciclo="encerrado")]
    if mod.validar_observacoes(ok, 25)[0]:
        return False, "caso válido rejeitado"
    if not mod.validar_observacoes(ok[:2], 25)[0]:
        return False, "falta de terminal não rejeitada"
    meio = [dict(base, wall_ms=10, linha=1, ciclo="ativo"),
            dict(base, wall_ms=15, linha=1, ciclo="encerrado"),
            dict(base, wall_ms=20, linha=1, ciclo="ativo"),
            dict(base, wall_ms=30, linha=1, ciclo="encerrado")]
    if not mod.validar_observacoes(meio, 25)[0]:
        return False, "terminal antes do fim não rejeitado"
    ordem = [dict(base, wall_ms=10, linha=2, ciclo="ativo"),
             dict(base, wall_ms=20, linha=1, ciclo="ativo"),
             dict(base, wall_ms=30, linha=1, ciclo="encerrado")]
    if not mod.validar_observacoes(ordem, 25)[0]:
        return False, "ordem de linha quebrada sem sinal não rejeitada"
    inst = [dict(base, wall_ms=10, linha=1, ciclo="ativo", instante_ms=99),
            dict(base, wall_ms=20, linha=1, ciclo="ativo"),
            dict(base, wall_ms=30, linha=1, ciclo="encerrado")]
    if not mod.validar_observacoes(inst, 25)[0]:
        return False, "instante após wall não rejeitado"
    pos = ok + [dict(base, wall_ms=35, linha=2, ciclo="encerrado")]
    if not mod.validar_observacoes(pos, 25)[0]:
        return False, "linha nova pós-fim sem sinal não rejeitada"
    return True, ("negativos do validador: terminal ausente/antecipado, "
                  "ordem, instante e pós-fim rejeitados")


def caso_comparar_negativos():
    """Negativos da comparação: listas vazias e desalinhadas não passam."""
    if comparar_pontos({"pontos": []}, {"pontos": []}) is None:
        return False, "duas listas vazias passaram na comparação"
    um = {"pontos": [{"ponto": 1, "idade_real_ms": 0}]}
    if comparar_pontos(um, {"pontos": []}) is None:
        return False, "lista vazia do replay passou"
    desalinhado = {"pontos": [{"ponto": 2, "idade_real_ms": 0}]}
    if comparar_pontos(um, desalinhado) is None:
        return False, "pontos desalinhados passaram"
    return True, "negativos: vazio, ausente e desalinhado todos rejeitados"


def caso_vivo_reconcilia_controlado():
    outdir = BLT.pasta_exclusiva("ao-vivo-reconcilia-controlado")
    c1 = {"messages": [BLT.msg_depth(500, 501), BLT.msg_depth(502, 503),
                       BLT.msg_trade(1), BLT.msg_trade(2)]}
    BLT.rodar_captura_livro(outdir, [c1], segundos=6.0,
                            fabrica_snapshot=BLT.SNAP_OK)
    f = fita(outdir)
    n_linhas = len(f)
    vivo, ver = reconciliar(outdir, str(n_linhas))
    trades = [l for l in f if l["tipo"] == "trade"]
    ids = {json.loads(l["raw"])["t"] if isinstance(l["raw"], str) else l["raw"]["t"]
           for l in trades}
    if vivo["negocios_contados"] != len(ids):
        return False, (f"contados {vivo['negocios_contados']} != ids únicos "
                       f"{len(ids)}")
    rel = ver.get("relatorio") or {}
    if vivo["linhas"] != rel.get("linhas"):
        return False, f"linhas vivo {vivo['linhas']} != replay {rel.get('linhas')}"
    if vivo.get("vwap_micros") is None:
        return False, "vwap ausente no resumo vivo"
    pv = (vivo.get("pontos") or [{}])[-1]
    if str(pv.get("vwap_micros")) != str(vivo.get("vwap_micros")):
        return False, "vwap do ponto final != resumo vivo"
    dif = comparar_pontos(vivo, ver)
    if dif:
        return False, dif
    return True, (f"vivo e replay concordam campo a campo: "
                  f"{vivo['negocios_contados']} negócios, {vivo['linhas']} "
                  f"linhas, vwap {vivo['vwap_micros']} micros")


def _linha(tipo: str, **extra) -> str:
    return json.dumps({"tipo": tipo, **extra})


def caso_leitura_incremental_pedacos():
    """Leitura incremental com linha escrita em pedaços, linha inválida e
    truncamento: cursor único sem duplicar nem perder linha silenciosa."""
    outdir = BLT.pasta_exclusiva("ao-vivo-incremental")
    outdir.mkdir(parents=True, exist_ok=True)
    fita_arq = outdir / "fita-raw.jsonl"
    l1 = _linha("snapshot", received_local_ms=1000, last_update_id=10,
                bids=[["90000.00", "1.0"]], asks=[["90001.00", "1.0"]])
    l2 = _linha("depth", received_local_ms=1100, last_update_id=11,
                raw={"U": 11, "u": 11, "E": 1100, "b": [["89999.00", "0.5"]],
                     "a": []})
    l3 = _linha("trade", received_local_ms=1200,
                raw={"t": 1001, "p": "90000.50", "q": "0.10000000",
                     "m": False})
    proc = subprocess.Popen(
        [str(MESA), "vivo", "--pasta", str(outdir), "--pontos", "3",
         "--silencio-saida", "4000"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    # linha 1 escrita em dois pedaços (parcial → completa)
    fita_arq.write_text(l1[: len(l1) // 2], encoding="utf-8")
    time.sleep(0.3)
    with open(fita_arq, "a", encoding="utf-8") as fh:
        fh.write(l1[len(l1) // 2:] + "\n")
    time.sleep(0.3)
    with open(fita_arq, "a", encoding="utf-8") as fh:
        fh.write(l2 + "\n")
        fh.write("linha-lixao-nao-json\n")  # inválida: contada, não silenciosa
    time.sleep(0.3)
    with open(fita_arq, "a", encoding="utf-8") as fh:
        fh.write(l3 + "\n")
    time.sleep(0.3)
    # truncamento sob o cursor: arquivo encolhe (sinalizado, sessão recomeça)
    with open(fita_arq, "w", encoding="utf-8") as fh:
        fh.write(l1[:10])
    time.sleep(0.6)
    # segmento NOVO após o truncamento: não se mistura com o antigo
    with open(fita_arq, "w", encoding="utf-8") as fh:
        pass
    time.sleep(0.4)
    with open(fita_arq, "a", encoding="utf-8") as fh:
        fh.write(l1 + "\n")
    time.sleep(0.6)
    out, err = proc.communicate(timeout=60)
    d = json.loads(out.decode("utf-8", "replace").splitlines()[-1])
    if d.get("invalidas") != 1:
        return False, f"linha inválida não contada: {d.get('invalidas')}"
    if d.get("truncamentos", 0) < 1:
        return False, f"truncamento não sinalizado: {d}"
    if not d.get("bloqueios"):
        return False, f"truncamento/corrompimento sem sinalização: {d}"
    if d["linhas"] != 1:
        return False, (f"segmentos misturados após truncamento: "
                       f"{d['linhas']} linhas (esperado 1 do segmento novo)")
    return True, (f"pedacos+invalida+truncamento: 1 linha do segmento novo, "
                  f"{d['invalidas']} inválida, {d['truncamentos']} truncamento, "
                  f"sinalizado em bloqueios")


def caso_trades_sem_profundidade_defasado():
    """Negócios sem atualização de profundidade: o livro NÃO é renovado;
    após o limiar, o estado sai defasado com a idade real da profundidade."""
    outdir = BLT.pasta_exclusiva("ao-vivo-sem-prof")
    outdir.mkdir(parents=True, exist_ok=True)
    fita_arq = outdir / "fita-raw.jsonl"
    l1 = _linha("snapshot", received_local_ms=1000, last_update_id=10,
                bids=[["90000.00", "1.0"]], asks=[["90001.00", "1.0"]])
    fita_arq.write_text(l1 + "\n", encoding="utf-8")
    for n in range(3):
        with open(fita_arq, "a", encoding="utf-8") as fh:
            fh.write(_linha("trade", received_local_ms=1100 + n * 10,
                            raw={"t": 2000 + n, "p": "90000.50",
                                 "q": "0.10000000", "m": False}) + "\n")
    # silêncio de 6,5 s: acima do limiar de defasagem (5 s)
    proc = subprocess.run(
        [str(MESA), "vivo", "--pasta", str(outdir),
         "--silencio-saida", "6500"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    d = json.loads(proc.stdout.decode("utf-8", "replace").splitlines()[-1])
    est = d["ponto_final"]["estado_exibido"] or ""
    if not est.startswith("defasado"):
        return False, f"estado esperado defasado: {est}"
    if "profundidade sem updates" not in est:
        return False, f"mensagem de defasagem inesperada: {est}"
    if d["negocios_contados"] != 3:
        return False, f"negócios não contados: {d['negocios_contados']}"
    return True, f"sem profundidade: negócio conta, livro não renova; {est[:60]}…"


def caso_conflito_recuperacao():
    """Conflito de integridade após estado válido: sinalizado e nunca
    mostrado como atual; snapshot novo recupera as cotações, mas o
    bloqueio de integridade permanece (nada de 'valido' por cima)."""
    outdir = BLT.pasta_exclusiva("ao-vivo-conflito")
    outdir.mkdir(parents=True, exist_ok=True)
    fita_arq = outdir / "fita-raw.jsonl"
    l1 = _linha("snapshot", received_local_ms=1000, last_update_id=10,
                bids=[["90000.00", "1.0"]], asks=[["90001.00", "1.0"]])
    l2 = _linha("depth", received_local_ms=1100, last_update_id=11,
                raw={"U": 11, "u": 11, "E": 1100, "b": [["90002.00", "0.5"]],
                     "a": [["90003.00", "0.5"]]})
    fita_arq.write_text(l1 + "\n" + l2 + "\n", encoding="utf-8")
    v0 = rodar_mesa("vivo", "--pasta", str(outdir), "--silencio-saida", "300")
    if not (v0["ponto_final"]["estado_exibido"] or "").startswith(("valido", "defasado")):
        return False, f"estado inicial inesperado: {v0['ponto_final']['estado_exibido']}"
    # conflito: negócio com quantidade inválida (erro de integridade)
    with open(fita_arq, "a", encoding="utf-8") as fh:
        fh.write(_linha("trade", received_local_ms=1200,
                        raw={"t": 3001, "p": "90000.50", "q": "abc"})
                + "\n")
    time.sleep(0.4)
    # recuperação: snapshot novo com cotações diferentes
    l3 = _linha("snapshot", received_local_ms=1300, last_update_id=12,
                bids=[["91000.00", "1.0"]], asks=[["91001.00", "1.0"]])
    with open(fita_arq, "a", encoding="utf-8") as fh:
        fh.write(l3 + "\n")
    v1 = rodar_mesa("vivo", "--pasta", str(outdir), "--silencio-saida", "300")
    pf = v1["ponto_final"]
    if not v1["bloqueios"]:
        return False, f"conflito não sinalizado: {v1}"
    if (pf["estado_exibido"] or "").startswith("valido"):
        return False, "estado válido por cima de conflito de integridade"
    mc = pf["melhor_compra"]
    if not (isinstance(mc, list) and mc[0] == 91000000000):
        return False, f"snapshot novo não recuperou cotações: {pf['melhor_compra']}"
    return True, ("conflito sinalizado e estado nunca 'valido'; cotações "
                  "recuperadas pelo snapshot novo")


def caso_publico():
    """Captura pública curta REAL (Binance, dados públicos) e reconciliação."""
    outdir = BASE / "data" / "binance" / \
        f"ao-vivo-evidencia-{time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())}"
    proc = subprocess.run(
        [sys.executable, str(BASE / "scripts" / "binance_livro_capture.py"),
         "--seconds", "65", "--outdir", str(outdir)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=180)
    if proc.returncode != 0:
        return False, f"captura pública falhou: {proc.stderr.decode()[:200]}"
    vivo, ver = reconciliar(outdir)
    rel = ver.get("relatorio") or {}
    if vivo["negocios_contados"] < 1:
        return False, "captura pública sem negócios no caminho vivo"
    if vivo["linhas"] != rel.get("linhas"):
        return False, f"linhas vivo {vivo['linhas']} != replay {rel.get('linhas')}"
    return True, (f"pública: {vivo['linhas']} linhas, "
                  f"{vivo['negocios_contados']} negócios, vwap "
                  f"{vivo['vwap_micros']}; pasta {outdir.name}")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--publico", action="store_true",
                    help="inclui captura pública real (~65 s)")
    args = ap.parse_args()
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    TESTDIR.mkdir(parents=True, exist_ok=True)
    casos = [caso_queda_lacuna_ressincronizacao, caso_silencio_sinalizado,
             caso_vivo_reconcilia_controlado,
             caso_leitura_incremental_pedacos,
             caso_trades_sem_profundidade_defasado,
             caso_conflito_recuperacao, caso_comparar_negativos,
             caso_validar_observacoes_negativos]
    if args.publico:
        casos.append(caso_publico)
    falhas = 0
    for fn in casos:
        inicio = time.time()
        try:
            ok, det = fn()
        except Exception as exc:
            ok, det = False, f"exceção: {exc}"
        marca = "PASSOU" if ok else "FALHOU"
        print(f"[{marca}] {fn.__name__} ({time.time() - inicio:.1f}s): {det}")
        if not ok:
            falhas += 1
    print(f"\n{len(casos) - falhas}/{len(casos)} casos ok")
    return 1 if falhas else 0


if __name__ == "__main__":
    sys.exit(main())