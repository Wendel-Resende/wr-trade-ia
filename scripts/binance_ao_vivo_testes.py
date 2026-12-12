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


def reconciliar(outdir: Path):
    """vivo (caminho ao vivo) × verificar (caminho replay) nos mesmos eventos."""
    vivo = rodar_mesa("vivo", "--pasta", str(outdir))
    ver = rodar_mesa("verificar", "--pasta", str(outdir), "--pontos", "1")
    return vivo, ver


def caso_vivo_reconcilia_controlado():
    outdir = BLT.pasta_exclusiva("ao-vivo-reconcilia-controlado")
    c1 = {"messages": [BLT.msg_depth(500, 501), BLT.msg_depth(502, 503),
                       BLT.msg_trade(1), BLT.msg_trade(2)]}
    BLT.rodar_captura_livro(outdir, [c1], segundos=6.0,
                            fabrica_snapshot=BLT.SNAP_OK)
    vivo, ver = reconciliar(outdir)
    f = fita(outdir)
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
    return True, (f"vivo e replay concordam: {vivo['negocios_contados']} "
                  f"negócios, {vivo['linhas']} linhas, vwap "
                  f"{vivo['vwap_micros']} micros")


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
             caso_vivo_reconcilia_controlado]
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