#!/usr/bin/env python3
"""Testes offline do livro de ofertas BTCUSDT Spot da WR Trade IA.

Sem internet e sem Binance: fitas sintéticas gravadas em pastas exclusivas
em D: (data/binance/testes-livro/<caso>-<timestamp>), nada pré-existente é
apagado. O replay Rust (`wt_livro replay`) é executado sobre cada fita e os
quadros/relatório conferidos contra o procedimento oficial do provedor.

Cobre:

1. Snapshot + diffs contínuos: melhores ofertas, spread e níveis exatos;
2. Nível removido quando a quantidade vem a zero;
3. Perda de eventos (lacuna de U): livro descartado, estado
   ressincronizando, snapshot novo devolve o estado válido;
4. Reconexão: queda com gap + snapshot de reconexão na fita -> o estado
   final vem do segundo snapshot em diante;
5. Sobreposição e dados antigos: reenvio com u < id descartado (livro
   intacto, estado defasado), reenvio dentro da faixa aplicado sem
   corromper;
6. Negócios (trades) nunca tocam o livro: fita com e sem trades produz o
   mesmo quadro final;
7. Determinismo: mesma fita, replay duas vezes, saída idêntica.

Uso: python scripts/binance_livro_testes.py
Código de saída 0 se todos os casos passarem.
"""
from __future__ import annotations

import asyncio
import json
import subprocess
import sys
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_LIVRO = BASE / "target" / "debug" / ("wt_livro.exe" if sys.platform == "win32" else "wt_livro")
TESTDIR = BASE / "data" / "binance" / "testes-livro"
T0 = 1797000000000

# Preços em milionésimos de USDT na grade do tick (0,01 = 10.000 micros):
# 90000.00 -> 9_000_000_000_000 micros? não: 90000.00 USDT = 90000*1e6 micros.
P1 = 90_000_000_000   # 90000.00 USDT em milionésimos
P2 = 89_999_000_000   # 89999.00
P3 = 90_001_000_000   # 90001.00
Q1 = 500_000          # 0.005 BTC em satoshi


def pasta_exclusiva(nome: str) -> Path:
    p = TESTDIR / f"{nome}-{time.time_ns()}"
    p.mkdir(parents=True)
    return p


def preco_str(micros: int) -> str:
    """Decimal exato sem notação científica (90000.00 etc.)."""
    inteiro, resto = divmod(micros, 1_000_000)
    if resto == 0:
        return f"{inteiro}.0"
    frac = f"{resto:06d}".rstrip("0")
    return f"{inteiro}.{frac}"


def qtd_str(sats: int) -> str:
    """Decimal exato sem notação científica (0.005 etc.)."""
    inteiro, resto = divmod(sats, 100_000_000)
    if resto == 0:
        return str(inteiro)
    frac = f"{resto:08d}".rstrip("0")
    return f"{inteiro}.{frac}"


def snap(luid: int, bids, asks, motivo: str | None = None) -> dict:
    d = {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": luid,
         "bids": [[preco_str(p), qtd_str(q)] for p, q in bids],
         "asks": [[preco_str(p), qtd_str(q)] for p, q in asks]}
    if motivo:
        d["motivo"] = motivo
    return d


def depth(U: int, u: int, bids=(), asks=(), E: int = 0) -> dict:
    return {"tipo": "depth", "received_local_ms": T0 + E,
            "raw": {"e": "depthUpdate", "E": T0 + E, "s": "BTCUSDT",
                    "U": U, "u": u,
                    "b": [[preco_str(p), qtd_str(q)] for p, q in bids],
                    "a": [[preco_str(p), qtd_str(q)] for p, q in asks]}}


def trade(t: int, E: int = 0) -> dict:
    return {"tipo": "trade", "received_local_ms": T0 + E,
            "raw": {"e": "trade", "E": T0 + E, "s": "BTCUSDT", "t": t,
                    "p": "90000.00", "q": "0.00100000", "T": T0 + E, "m": True}}


def gravar_fita(outdir: Path, linhas) -> Path:
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        for l in linhas:
            f.write(json.dumps(l) + "\n")
    return raw


def rodar_replay(raw: Path, quadros_every: int = 1):
    proc = subprocess.run(
        [str(APP_LIVRO), "replay", "--raw", str(raw),
         "--quadros-every", str(quadros_every), "--profundidade", "5"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    if proc.returncode != 0:
        raise RuntimeError(f"replay falhou: {proc.stderr.decode('utf-8', 'replace')[:300]}")
    saida = proc.stdout.decode("utf-8", "replace")
    linhas = [json.loads(l) for l in saida.splitlines() if l.strip()]
    quadros = [x for x in linhas if x.get("tipo") == "quadro"]
    relatorio = next((x for x in linhas if x.get("tipo") == "relatorio"), None)
    return quadros, relatorio, saida


def estado_de(q: dict) -> str:
    return (q.get("estado") or {}).get("estado")


# ---------------------------------------------------------------------------
# Casos

def caso_snapshot_e_diffs():
    outdir = pasta_exclusiva("livro-snapshot-diffs")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1), (P2, 300_000)], [(P3, 400_000), (P3 + 10_000_000, 700_000)]),
        depth(101, 105, bids=[(P2, 0)], asks=[(P3, 999_000)], E=100),
        trade(1, 110),
        trade(2, 120),
    ])
    quadros, rel, _ = rodar_replay(raw)
    if not quadros:
        return False, "replay sem quadros"
    final = quadros[-1]
    if final["melhor_compra"] != [P1, Q1]:
        return False, f"melhor compra errada: {final['melhor_compra']}"
    if final["melhor_venda"] != [P3, 999_000]:
        return False, f"melhor venda errada (diff não aplicado?): {final['melhor_venda']}"
    if final["spread_micros"] != P3 - P1:
        return False, f"spread errado: {final['spread_micros']}"
    if rel["trades_vistos"] != 2:
        return False, f"trades não contados: {rel['trades_vistos']}"
    if rel["diffs_aplicados"] != 1 or rel["snapshots"] != 1:
        return False, f"contadores errados: {rel['diffs_aplicados']}/{rel['snapshots']}"
    return True, "melhores ofertas, spread e contadores exatos; trades só contados"


def caso_remocao_por_zero():
    outdir = pasta_exclusiva("livro-remocao-zero")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1), (P2, 300_000)], [(P3, 400_000)]),
        depth(101, 101, bids=[(P2, 0)], E=100),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    niveis = final["profundidade"]["compra_niveis"]
    if niveis != 1:
        return False, f"nível com quantidade zero não foi removido: {niveis} níveis"
    if any(p == P2 for p, _ in final["bids"]):
        return False, "nível removido por zero ainda aparece nos top níveis"
    return True, "quantidade zero removeu o nível (snapshot 2 -> 1 nível de compra)"


def caso_perda_e_ressincronizacao():
    outdir = pasta_exclusiva("livro-perda-ressinc")
    # Lacuna: livro em id 100, chega diff com U=150 -> evento perdido.
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth(150, 160, bids=[(P1, 1)], E=100),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    if estado_de(final) != "ressincronizando":
        return False, f"estado esperado ressincronizando: {estado_de(final)}"
    if final["profundidade"]["compra_niveis"] != 0 or final["melhor_compra"] is not None:
        return False, "livro não foi descartado após a lacuna"
    if rel["resincronizacoes"] < 1:
        return False, f"ressincronização não contada: {rel['resincronizacoes']}"
    # Snapshot novo devolve o estado válido e os diffs voltam a aplicar.
    (outdir / "recuperacao").mkdir()
    raw2 = gravar_fita(outdir / "recuperacao", [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth(150, 160, bids=[(P1, 1)], E=100),
        snap(200, [(P1, 700_000)], [(P3, 800_000)], motivo="reconexao"),
        depth(201, 205, asks=[(P3, 0)], E=200),
    ])
    quadros2, rel2, _ = rodar_replay(raw2)
    final2 = quadros2[-1]
    if estado_de(final2) != "valido":
        return False, f"snapshot novo não devolveu estado válido: {estado_de(final2)}"
    if final2["melhor_venda"] is not None:
        return False, "diff pós-ressincronização não removeu o nível de venda"
    if final2["melhor_compra"] != [P1, 700_000]:
        return False, f"estado pós-ressincronização errado: {final2['melhor_compra']}"
    return True, "lacuna -> ressincronizando; snapshot novo -> válido com diffs aplicados"


def caso_reconexao():
    outdir = pasta_exclusiva("livro-reconexao")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth(101, 101, bids=[(P1, 600_000)], E=100),
        depth(150, 160, E=200),  # gap durante a "queda"
        snap(200, [(P2, 900_000)], [(P1, 100_000)], motivo="reconexao"),
        depth(201, 202, asks=[(P1, 50_000)], E=300),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    if estado_de(final) != "valido":
        return False, f"estado final deveria ser válido: {estado_de(final)}"
    if final["melhor_compra"] != [P2, 900_000]:
        return False, f"estado final não vem do snapshot de reconexão: {final['melhor_compra']}"
    if final["melhor_venda"] != [P1, 50_000]:
        return False, f"diff pós-reconexão não aplicado: {final['melhor_venda']}"
    if rel["resincronizacoes"] < 1 or rel["snapshots"] != 2:
        return False, f"contadores: resync={rel['resincronizacoes']} snapshots={rel['snapshots']}"
    return True, "queda com gap + snapshot de reconexão; estado final do segundo snapshot"


def caso_sobreposicao_e_dados_antigos():
    outdir = pasta_exclusiva("livro-sobreposicao-antigos")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        # Dados antigos: u < id do livro -> descarta, livro intacto
        depth(90, 95, bids=[(P2, 1)], E=100),
        # Sobreposição dentro da faixa: aplica sem corromper
        depth(100, 100, bids=[(P1, Q1)], E=110),
        depth(101, 102, asks=[(P3, 123_456)], E=120),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    if rel["descartados_antigos"] != 1:
        return False, f"evento antigo não descartado: {rel['descartados_antigos']}"
    if final["melhor_compra"] != [P1, Q1]:
        return False, f"livro corrompido por sobreposição: {final['melhor_compra']}"
    if final["melhor_venda"] != [P3, 123_456]:
        return False, f"diff final não aplicado: {final['melhor_venda']}"
    if estado_de(final) != "valido":
        return False, f"estado final deveria voltar a válido: {estado_de(final)}"
    return True, "antigo descartado (livro intacto) e sobreposição aplicado sem corromper"


def caso_trades_nao_tocam_o_livro():
    base = [snap(100, [(P1, Q1)], [(P3, 400_000)]),
            depth(101, 101, asks=[(P3, 111_111)], E=100)]
    outdir = pasta_exclusiva("livro-trades-separados")
    sem = gravar_fita(outdir, base)
    raw_com = outdir / "com-trades.jsonl"
    with open(raw_com, "w", encoding="utf-8") as f:
        for i, l in enumerate(base):
            f.write(json.dumps(l) + "\n")
            f.write(json.dumps(trade(1000 + i, 50 + i)) + "\n")
    q1, r1, _ = rodar_replay(sem)
    q2, r2, _ = rodar_replay(raw_com)
    if r2["trades_vistos"] != 2:
        return False, f"trades não contados: {r2['trades_vistos']}"
    f1, f2 = q1[-1], q2[-1]
    for campo in ("melhor_compra", "melhor_venda", "spread_micros", "bids", "asks",
                  "profundidade", "ultimo_update_id"):
        if f1[campo] != f2[campo]:
            return False, f"trades alteraram o livro em {campo}"
    return True, "fitas com e sem trades produzem o mesmo livro; trades só contados"


def caso_determinismo():
    outdir = pasta_exclusiva("livro-determinismo")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1), (P2, 200_000)], [(P3, 300_000)]),
        depth(101, 105, bids=[(P2, 0)], E=100),
        depth(106, 106, asks=[(P3, 0)], E=110),
        depth(107, 110, bids=[(P2, 50_000)], asks=[(P3 + 10_000_000, 700_000)], E=120),
        trade(7, 130),
    ])
    _, _, saida1 = rodar_replay(raw)
    _, _, saida2 = rodar_replay(raw)
    linhas1 = [l for l in saida1.splitlines() if l.strip()]
    linhas2 = [l for l in saida2.splitlines() if l.strip()]
    if len(linhas1) != len(linhas2):
        return False, "replay determinístico: saídas com comprimentos diferentes"
    # Os quadros (estado do livro) precisam ser byte a byte idênticos. O
    # relatório final carrega medições de tempo reais (processamento), que
    # variam por execução; os demais campos do relatório também comparam.
    if linhas1[:-1] != linhas2[:-1]:
        return False, "replay determinístico: quadros diferentes para a mesma fita"
    r1 = json.loads(linhas1[-1])
    r2 = json.loads(linhas2[-1])
    r1.pop("processamento", None)
    r2.pop("processamento", None)
    if r1 != r2:
        return False, "replay determinístico: relatório (sem tempo) divergente"
    return True, "mesma fita, duas execuções: quadros idênticos e relatório estável"


# ---------------------------------------------------------------------------
# Protocolo de captura (snapshot REST + ponte), com fábricas injetadas

CAPTURE = BASE / "scripts" / "binance_livro_capture.py"


def msg_depth(U: int, u: int, E: int = T0, bids=(("90000.00", "1"),), asks=(("90001.00", "1"),)):
    return json.dumps({"stream": "btcusdt@depth@100ms",
                       "data": {"e": "depthUpdate", "E": E, "s": "BTCUSDT",
                                "U": U, "u": u,
                                "b": [list(b) for b in bids],
                                "a": [list(a) for a in asks]}})


def msg_trade(t: int, E: int = T0):
    return json.dumps({"stream": "btcusdt@trade",
                       "data": {"e": "trade", "E": E, "s": "BTCUSDT", "t": t,
                                "p": "90000.00", "q": "0.00100000", "T": E,
                                "m": True}})


class FakeWS:
    """Conexão falsa: mensagens com atraso opcional e queda opcional."""

    def __init__(self, messages, delay=0.0, queda_apos=None):
        self.messages = list(messages)
        self.delay = delay
        self.queda_apos = queda_apos
        self.enviadas = 0

    async def recv(self):
        if self.enviadas >= len(self.messages) and self.queda_apos is not None:
            import websockets.exceptions
            raise websockets.exceptions.ConnectionClosedError(None, None)
        if self.enviadas < len(self.messages):
            if self.delay:
                await asyncio.sleep(self.delay)
            msg = self.messages[self.enviadas]
            self.enviadas += 1
            if self.queda_apos is not None and self.enviadas == self.queda_apos:
                import websockets.exceptions
                raise websockets.exceptions.ConnectionClosedError(None, None)
            return msg
        await asyncio.sleep(3600)

    async def close(self):
        pass


def rodar_captura_livro(outdir: Path, conexoes: list, segundos: float = 6.0,
                        fabrica_snapshot=None, buffer_max=None,
                        max_reconnects: int = 2):
    import subprocess
    idx = {"n": 0}

    async def fabrica_conexao(url):
        i = idx["n"]
        idx["n"] += 1
        cfg = conexoes[i] if i < len(conexoes) else {"messages": []}
        return FakeWS(cfg.get("messages", []), cfg.get("delay", 0.0),
                      cfg.get("queda_apos"))

    kwargs = dict(fabrica_conexao=fabrica_conexao)
    if fabrica_snapshot is not None:
        kwargs["fabrica_snapshot"] = fabrica_snapshot
    if buffer_max is not None:
        kwargs["buffer_max"] = buffer_max
    # Executa a captura in-process com as fábricas injetadas.
    import importlib.util
    spec = importlib.util.spec_from_file_location("bcl", CAPTURE)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    arq = open(outdir / "fita-raw.jsonl", "w", encoding="utf-8")
    try:
        cap = mod.CapturaLivro("ws://fake", segundos, arq, max_reconnects, **kwargs)
        asyncio.run(cap.executar())
        meta = cap.meta
    finally:
        arq.close()
    (outdir / "captura.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2),
                                         encoding="utf-8")
    return meta


def ler_fita(outdir: Path):
    return [json.loads(l) for l in
            (outdir / "fita-raw.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]


def decisoes(fita):
    return [l["decisao"] for l in fita if l.get("tipo") == "decisao"]


SNAP_OK = lambda: {"last_update_id": 500,
                   "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}


def caso_capture_snapshot_lento():
    """REST demorado: eventos continuam sendo gravados durante a busca;
    instante da solicitação e recebimento efetivo registrados."""
    outdir = pasta_exclusiva("capture-snapshot-lento")

    def snapshot_lento():
        time.sleep(1.5)
        return SNAP_OK()

    msgs = [msg_trade(1), msg_trade(2)] + [msg_depth(100 + i, 100 + i) for i in range(3)]
    meta = rodar_captura_livro(outdir, [{"messages": msgs, "delay": 0.15}],
                               segundos=6.0, fabrica_snapshot=snapshot_lento)
    fita = ler_fita(outdir)
    tipos = [l["tipo"] for l in fita]
    if tipos.index("snapshot") < 5:
        return False, "eventos deveriam vir antes do snapshot na fita"
    snap = next(l for l in fita if l["tipo"] == "snapshot")
    if not (snap["solicitado_ms"] < snap["recebido_ms"] and snap["latencia_ms"] >= 1400):
        return False, f"solicitação/recebimento mal registrados: {snap.get('latencia_ms')} ms"
    dec = decisoes(fita)
    if "snapshot_solicitado" not in dec or "snapshot_recebido" not in dec:
        return False, f"decisões ausentes: {dec}"
    eventos_iniciais = [l for l in fita[:6] if l["tipo"] in ("trade", "depth")]
    fases = [l.get("fase") for l in eventos_iniciais]
    if not eventos_iniciais or not all(f == "inicializacao" for f in fases):
        return False, f"eventos durante o REST sem fase inicializacao: {fases}"
    quadros, rel, _ = rodar_replay(outdir / "fita-raw.jsonl")
    if quadros[-1]["estado"]["estado"] != "valido":
        return False, "livro não habilitado após snapshot"
    return True, (f"eventos gravados durante REST de {snap['latencia_ms']} ms; "
                  f"solicitação e recebimento distintos na fita; livro habilitado")


def caso_capture_snapshot_falha():
    """REST falha duas vezes e succeeds na terceira: tentativas gravadas,
    livro só habilita com snapshot."""
    outdir = pasta_exclusiva("capture-snapshot-falha")
    tentativas = {"n": 0}

    def snapshot_com_falhas():
        tentativas["n"] += 1
        if tentativas["n"] <= 2:
            raise RuntimeError("REST fora do ar")
        # Sucesso com luid à frente dos eventos: ponte determinística
        return {"last_update_id": 600,
                "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}

    msgs = [msg_trade(1), msg_depth(501, 501)]
    meta = rodar_captura_livro(outdir, [{"messages": msgs, "delay": 0.2}],
                               segundos=8.0, fabrica_snapshot=snapshot_com_falhas)
    fita = ler_fita(outdir)
    dec = decisoes(fita)
    if dec.count("snapshot_falhou") != 2:
        return False, f"falhas de snapshot não gravadas: {dec}"
    if not any(l["tipo"] == "snapshot" for l in fita):
        return False, "snapshot final ausente"
    if meta.get("falha"):
        return False, f"captura não deveria falhar: {meta['falha']}"
    quadros, rel, _ = rodar_replay(outdir / "fita-raw.jsonl")
    if quadros[-1]["estado"]["estado"] != "valido":
        return False, "livro não habilitado após snapshot bem-sucedido"
    return True, "2 falhas + 1 sucesso gravados como tentativas; livro habilitado no fim"


def caso_capture_snapshot_falha_total():
    """REST sempre falha: captura sai com falha explícita, livro NUNCA é
    habilitado e a fita registra as tentativas."""
    outdir = pasta_exclusiva("capture-snapshot-falha-total")

    def snapshot_sempre_falha():
        raise RuntimeError("REST fora do ar")

    msgs = [msg_trade(1)]
    meta = rodar_captura_livro(outdir, [{"messages": msgs}], segundos=5.0,
                               fabrica_snapshot=snapshot_sempre_falha)
    if not meta.get("falha") or "não habilitado" not in meta["falha"]:
        return False, f"falha esperada na captura: {meta.get('falha')}"
    fita = ler_fita(outdir)
    dec = decisoes(fita)
    if dec.count("snapshot_falhou") != 3:
        return False, f"3 tentativas esperadas: {dec}"
    if any(l["tipo"] == "snapshot" for l in fita):
        return False, "snapshot indevido sem REST sucesso"
    quadros, rel, _ = rodar_replay(outdir / "fita-raw.jsonl")
    if quadros[-1]["estado"]["estado"] != "ressincronizando":
        return False, "livro habilitado sem snapshot!"
    return True, "captura falhou explicitamente; 3 tentativas gravadas; livro nunca válido"


def caso_capture_buffer_cheio():
    """Estouro do buffer na inicialização reinicia o procedimento com
    snapshot novo (nunca avança por cima do estouro)."""
    outdir = pasta_exclusiva("capture-buffer-cheio")
    chamadas = {"n": 0}

    def snapshot_lento_primeiro():
        chamadas["n"] += 1
        if chamadas["n"] == 1:
            time.sleep(2.0)  # lento: o buffer enche durante a busca
        return {"last_update_id": 900,
                "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}

    msgs = [msg_depth(100 + i, 100 + i) for i in range(6)]  # 6 > buffer_max 5
    meta = rodar_captura_livro(outdir, [{"messages": msgs, "delay": 0.15}],
                               segundos=8.0, fabrica_snapshot=snapshot_lento_primeiro,
                               buffer_max=5)
    fita = ler_fita(outdir)
    dec = decisoes(fita)
    if "buffer_cheio" not in dec:
        return False, f"estouro não registrado: {dec}"
    if dec.count("snapshot_solicitado") < 2:
        return False, f"procedimento não reiniciado: {dec}"
    quadros, rel, _ = rodar_replay(outdir / "fita-raw.jsonl")
    # Sem reinício por ciclo, os 6 retidos não seriam aplicados ao livro
    # velho nem perdidos da fita: o snapshot novo define o livro.
    if quadros[-1]["estado"]["estado"] != "valido":
        return False, f"livro não habilitado após reinício: {quadros[-1]['estado']}"
    if quadros[-1]["melhor_compra"] is None:
        return False, "livro sem níveis após reinício"
    if rel.get("diffs_aplicados", 0) != 0:
        return False, (f"diffs do ciclo estourado aplicados ao livro: "
                       f"{rel.get('diffs_aplicados')}")
    n_depths_fita = sum(1 for l in ler_fita(outdir) if l.get("tipo") == "depth")
    if n_depths_fita < 6:
        return False, f"eventos do ciclo estourado não estão na fita: {n_depths_fita}"
    return True, ("buffer cheio reiniciou o procedimento por ciclo; livro do "
                  "snapshot novo; eventos estourados preservados na fita")


def caso_capture_reconexao_queda():
    """Queda com reconexão: período inválido gravado, procedimento repetido
    com snapshot novo; livro final vem do segundo snapshot."""
    outdir = pasta_exclusiva("capture-reconexao-queda")
    snap_ids = {"n": 0}

    def snapshot_seq():
        snap_ids["n"] += 1
        return {"last_update_id": 100 * snap_ids["n"],  # 100, 200
                "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}

    conn1 = {"messages": [msg_trade(1, T0 + 300), msg_depth(101, 101, T0 + 400)],
             "delay": 0.2, "queda_apos": 2}
    conn2 = {"messages": [msg_trade(2, T0 + 2500), msg_depth(201, 201, T0 + 2600)],
             "delay": 0.2}
    meta = rodar_captura_livro(outdir, [conn1, conn2], segundos=8.0,
                               fabrica_snapshot=snapshot_seq)
    fita = ler_fita(outdir)
    dec = decisoes(fita)
    if "queda_de_conexao" not in dec or "reconectado" not in dec:
        return False, f"decisões de queda/reconexão ausentes: {dec}"
    if not any(l["tipo"] == "periodo_invalido" and l["motivo"] == "queda_de_conexao"
               for l in fita):
        return False, "período inválido da queda não gravado"
    snaps = [l for l in fita if l["tipo"] == "snapshot"]
    if len(snaps) < 2:
        return False, f"snapshots inicial + reconexão ausentes: {len(snaps)}"
    quadros, rel, _ = rodar_replay(outdir / "fita-raw.jsonl")
    final = quadros[-1]
    if final["estado"]["estado"] != "valido" or final["ultimo_update_id"] < 201:
        return False, f"estado final errado: {final['estado']} uid {final['ultimo_update_id']}"
    return True, "queda + reconexão gravadas; procedimento repetido; livro do 2º snapshot"


# --- replay: ponte, quarentena atômica e snapshot inválido -----------------

def caso_ponte_inicial():
    outdir = pasta_exclusiva("ponte-inicial")
    # Superados: eventos retidos com u <= lastUpdateId são descartados.
    raw = gravar_fita(outdir, [
        depth(50, 60, bids=[(P1, 1)]),
        depth(61, 65, bids=[(P1, 2)]),
        snap(70, [(P1, Q1)], [(P3, 400_000)]),
        depth(71, 75, asks=[(P3, 500_000)]),
    ])
    quadros, rel, _ = rodar_replay(raw)
    pi = rel.get("ponte_inicial") or {}
    if pi.get("superados") != 2:
        return False, f"superados pela ponte: {pi}"
    if quadros[-1]["estado"]["estado"] != "valido":
        return False, "livro inválido após ponte sem remanescentes"
    # Ponte com remanescentes: retidos com u > lastUpdateId são aplicados.
    # O preço do remanescente é MAIOR que P1 para virar melhor compra.
    PB = 90_000_010_000  # 90000.01, acima de P1 (90000.00)
    raw2 = outdir / "remanescentes.jsonl"
    with open(raw2, "w", encoding="utf-8") as f:
        for l in [depth(60, 65, bids=[(PB, 7)]),
                  snap(62, [(P1, Q1)], [(P3, 400_000)]),
                  depth(63, 68, bids=[(PB, 9)])]:
            f.write(json.dumps(l) + "\n")
    quadros2, rel2, _ = rodar_replay(raw2)
    pi2 = rel2.get("ponte_inicial") or {}
    if pi2.get("status") != "ok" or pi2.get("aplicados", 0) < 1:
        return False, f"ponte com remanescentes falhou: {pi2}"
    if quadros2[-1]["melhor_compra"] != [PB, 9]:
        return False, f"remanescente não aplicado: {quadros2[-1]['melhor_compra']}"
    return True, "ponte descarta superados e aplica remanescentes contínuos"


def caso_ponte_falha():
    outdir = pasta_exclusiva("ponte-falha")
    raw = gravar_fita(outdir, [
        depth(80, 85, bids=[(P1, 3)]),  # retido com U=80 > 55+1: perda entre
        snap(55, [(P1, Q1)], [(P3, 400_000)]),  # snapshot e stream
    ])
    quadros, rel, _ = rodar_replay(raw)
    pi = rel.get("ponte_inicial") or {}
    if pi.get("status") != "falha":
        return False, f"ponte deveria falhar: {pi}"
    if quadros[-1]["estado"]["estado"] != "ressincronizando":
        return False, f"livro deveria ficar ressincronizando: {quadros[-1]['estado']}"
    if rel["diffs_aplicados"] != 0:
        return False, "ponte parcial aplicada indevidamente"
    return True, "ponte falha -> nada aplicado; livro ressincronizando (sem avanço por cima da perda)"


def caso_quarentena_atomica():
    outdir = pasta_exclusiva("quarentena-atomica")
    depth_com_nivel_invalido = {
        "tipo": "depth", "received_local_ms": T0 + 100,
        "raw": {"e": "depthUpdate", "E": T0 + 100, "s": "BTCUSDT",
                "U": 101, "u": 101,
                "b": [[preco_str(P1), qtd_str(100_000)], ["abc", "1"]],
                "a": []},
    }
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth_com_nivel_invalido,  # um nível inválido quarentena o evento inteiro
    ])
    quadros, rel, _ = rodar_replay(raw)
    if rel["eventos_invalidos"] != 1:
        return False, f"evento inválido não quarentenado: {rel['eventos_invalidos']}"
    if rel["diffs_aplicados"] != 0:
        return False, "evento com nível inválido aplicado (livro parcial!)"
    if quadros[-1]["melhor_compra"] != [P1, Q1]:
        return False, "livro mudou com evento quarentenado"
    return True, "nível inválido quarentena o evento inteiro; nada aplicado parcialmente"


def caso_snapshot_invalido():
    outdir = pasta_exclusiva("snapshot-invalido")
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        f.write(json.dumps({"tipo": "snapshot", "received_local_ms": T0,
                            "last_update_id": 100,
                            "bids": [["abc", "1"]], "asks": [["90001.00", "1"]]}) + "\n")
        f.write(json.dumps(depth(101, 101, bids=[(P1, 1)])) + "\n")
    quadros, rel, _ = rodar_replay(raw)
    if rel["linhas_invalidas"] < 1:
        return False, f"snapshot inválido não contabilizado: {rel['linhas_invalidas']}"
    if quadros[-1]["estado"]["estado"] != "ressincronizando":
        return False, "livro habilitado com snapshot inválido"
    return True, "snapshot inválido não habilita o livro; diffs ficam retidos"


# ---------------------------------------------------------------------------
# Verificador: grade independente + testes negativos dirigidos

CHECK_LIVRO = BASE / "scripts" / "binance_livro_check.py"


def rodar_check_livro(raw: Path, *extra):
    import subprocess
    return subprocess.run(
        [sys.executable, str(CHECK_LIVRO), "--raw", str(raw), *extra],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=180)


def fita_sintetica_check(outdir: Path) -> Path:
    """Captura sintética mínima: snapshot + 10 diffs contínuos + fim_coleta
    + metadados coerentes (a nova validação exige sessão completa)."""
    linhas = [snap(100, [(P1, Q1), (P2, 300_000)], [(P3, 400_000)])]
    for i in range(10):
        linhas.append(depth(101 + i, 101 + i, bids=[(P2, 10_000 + i)], E=100 + i))
    linhas.append({"tipo": "fim_coleta", "received_local_ms": T0 + 5000,
                   "em_utc": "2026-12-12T00:00:05Z"})
    eventos = 11  # snapshot + 10 diffs (fim_coleta não é evento)
    gravar_fita(outdir, linhas)
    (outdir / "captura.json").write_text(json.dumps({
        "inicio_ms": T0, "fim_coleta_ms": T0 + 5000, "duracao_ms": 6000,
        "mensagens": eventos, "depths": 10, "trades": 0, "snapshots": 1,
        "ressincronizacoes_ao_vivo": 0, "quedas": []}),
        encoding="utf-8")
    return outdir / "fita-raw.jsonl"


def caso_verificador_grade_completa():
    outdir = pasta_exclusiva("verificador-grade")
    raw = fita_sintetica_check(outdir)
    proc = rodar_check_livro(raw, "--quadros-every", "2")
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    if verif["veredito"] != "PASS":
        return False, (f"esperava PASS na grade completa: {verif['veredito']} "
                       f"{verif['divergencias'][:2]}")
    if verif["quadros_esperados"] != verif["quadros_verificados"]:
        return False, f"contagem: {verif['quadros_esperados']}/{verif['quadros_verificados']}"
    return True, (f"grade independente conferida ({verif['quadros_esperados']} quadros), "
                  f"PASS limpo")


def _adulterar_quadros(outdir: Path, nome: str, fn) -> Path:
    quadros = [json.loads(l) for l in
               (outdir / "quadros-livro.jsonl").read_text(encoding="utf-8").splitlines()
               if l.strip()]
    fn(quadros)
    path = outdir / nome
    path.write_text("\n".join(json.dumps(q) for q in quadros) + "\n", encoding="utf-8")
    return path


def caso_verificador_omite_quadro():
    outdir = pasta_exclusiva("verificador-omissao")
    raw = fita_sintetica_check(outdir)
    rodar_check_livro(raw, "--quadros-every", "2")
    quadros = [json.loads(l) for l in
               (outdir / "quadros-livro.jsonl").read_text(encoding="utf-8").splitlines()
               if l.strip()]
    if len(quadros) < 3:
        return False, "poucos quadros para testar omissão"
    adulterados = [q for q in quadros if q.get("tipo") != "relatorio"]
    del adulterados[1]  # omite um quadro do meio
    path = outdir / "quadros-omitidos.jsonl"
    path.write_text("\n".join(json.dumps(q) for q in adulterados), encoding="utf-8")
    proc = rodar_check_livro(raw, "--quadros", str(path))
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    items = [d["item"] for d in verif["divergencias"]]
    if verif["veredito"] != "FAIL" or "grade.quantidade" not in items:
        return False, f"omissão não detectada: {verif['veredito']} {items}"
    return True, "omissão de quadro -> FAIL grade.quantidade"


def caso_verificador_duplica_quadro():
    outdir = pasta_exclusiva("verificador-duplicacao")
    raw = fita_sintetica_check(outdir)
    rodar_check_livro(raw, "--quadros-every", "2")
    quadros = [json.loads(l) for l in
               (outdir / "quadros-livro.jsonl").read_text(encoding="utf-8").splitlines()
               if l.strip()]
    adulterados = [q for q in quadros if q.get("tipo") != "relatorio"]
    adulterados.insert(1, dict(adulterados[0]))  # duplica
    path = outdir / "quadros-duplicados.jsonl"
    path.write_text("\n".join(json.dumps(q) for q in adulterados), encoding="utf-8")
    rodar_check_livro(raw, "--quadros", str(path))
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    items = [d["item"] for d in verif["divergencias"]]
    if verif["veredito"] != "FAIL" or "grade.quantidade" not in items:
        return False, f"duplicação não detectada: {verif['veredito']} {items}"
    return True, "duplicação de quadro -> FAIL grade.quantidade"


def caso_verificador_adultera_niveis():
    outdir = pasta_exclusiva("verificador-adulteracao")
    raw = fita_sintetica_check(outdir)
    rodar_check_livro(raw, "--quadros-every", "2")
    quadros = [json.loads(l) for l in
               (outdir / "quadros-livro.jsonl").read_text(encoding="utf-8").splitlines()
               if l.strip()]
    for q in quadros:
        if q.get("tipo") == "quadro" and q.get("bids"):
            q["bids"][0][1] = q["bids"][0][1] + 1  # adultera quantidade de um nível
            break
    path = outdir / "quadros-adulterados.jsonl"
    path.write_text("\n".join(json.dumps(q) for q in quadros), encoding="utf-8")
    rodar_check_livro(raw, "--quadros", str(path))
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    items = [d["item"] for d in verif["divergencias"]]
    if verif["veredito"] != "FAIL" or not any(i in items for i in ("bids", "profundidade")):
        return False, f"adulteração de níveis não detectada: {verif['veredito']} {items}"
    return True, "adulteração de nível -> FAIL na grade (níveis/totais)"


def caso_verificador_metadados_ausentes():
    outdir = pasta_exclusiva("verificador-meta-ausente")
    raw = fita_sintetica_check(outdir)
    (outdir / "captura.json").unlink()
    rodar_check_livro(raw, "--quadros-every", "2")
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    items = [d["item"] for d in verif["divergencias"]]
    if verif["veredito"] != "FAIL" or "metadados.ausentes" not in items:
        return False, f"metadados ausentes não marcados: {verif['veredito']} {items}"
    return True, "captura.json ausente -> FAIL metadados.ausentes (sessão sem evidência válida)"


def caso_verificador_metadados_corrompidos():
    outdir = pasta_exclusiva("verificador-meta-corrompido")
    raw = fita_sintetica_check(outdir)
    (outdir / "captura.json").write_text("{ json inválido !!!", encoding="utf-8")
    rodar_check_livro(raw, "--quadros-every", "2")
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    items = [d["item"] for d in verif["divergencias"]]
    if verif["veredito"] != "FAIL" or "metadados.corrompidos" not in items:
        return False, f"metadados corrompidos não marcados: {verif['veredito']} {items}"
    return True, "captura.json corrompido -> FAIL metadados.corrompidos"



# ---------------------------------------------------------------------------
# Rodada do PIT: reentrada real no replay, idade unificada e estourar repetido

def caso_reentrada_ciclo_replay():
    """Reentrada real: evento recebido DURANTE o REST do 2º snapshot é retido
    e aplicado pela ponte do novo snapshot (não ao livro velho, nem perdido).
    Cenário dirigido: 2ª foto S=200, evento que termina em 200 retido antes
    do 201, diff 201 alterando o topo recebido em pleno REST. Fixture sem
    livro cruzado (venda 90501 > topo 90500) e idade final exigida: 250 ms
    (fim da coleta em T0+900 menos a recepção do diff 201 em T0+650)."""
    outdir = pasta_exclusiva("reentrada-ciclo")
    P_TOP = 90_500_000_000   # 90500.00: topo trazido pelo diff 201
    P_VENDA2 = 90_501_000_000  # 90501.00: venda do 2º snapshot (sem cruzar)
    linhas = [
        {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": 100,
         "bids": [[preco_str(P1), qtd_str(Q1)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
    ]
    for i in range(50):  # diffs contínuos em nível não-topo
        linhas.append(depth(101 + i, 101 + i, bids=[(P2, 1000 + i)], E=10 + i))
    linhas.append({"tipo": "decisao", "decisao": "snapshot_solicitado",
                   "motivo": "gap_de_update_ids", "em_ms": T0 + 600,
                   "fase": "inicializacao"})
    linhas.append(depth(195, 200, bids=[(P2, 500)], E=640))   # termina em S
    linhas.append(depth(201, 201, bids=[(P_TOP, 777_000)], E=650))  # no REST
    linhas.append({"tipo": "snapshot", "received_local_ms": T0 + 700,
                   "last_update_id": 200,
                   "bids": [[preco_str(P2), qtd_str(1_000_000)]],
                   "asks": [[preco_str(P_VENDA2), qtd_str(Q1)]]})
    linhas.append({"tipo": "fim_coleta", "received_local_ms": T0 + 900,
                   "em_utc": "2026-12-12T00:00:00Z"})
    raw = gravar_fita(outdir, linhas)
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    final = quadros[-1]
    if final["ultimo_update_id"] != 201:
        return False, f"uid final {final['ultimo_update_id']}, esperado 201"
    if final["melhor_compra"] is None or final["melhor_compra"][0] != P_TOP:
        return False, f"topo final {final['melhor_compra']}, esperado {P_TOP}"
    if final["estado_exibido"] != "valido":
        return False, f"estado final não válido: {final['estado_exibido']}"
    if final["idade_recepcao_ms"] != 250:
        return False, (f"idade final {final['idade_recepcao_ms']} ms, "
                       f"esperada 250 (900 - recepção 650 do diff 201)")
    if final["idade_fonte"] != "fim_coleta":
        return False, f"fonte da idade: {final['idade_fonte']}"
    if rel["ponte_inicial"]["status"] != "sem_eventos":
        return False, f"ponte inicial inesperada: {rel['ponte_inicial']['status']}"
    ini = next(i for i, l in enumerate(linhas)
               if l.get("decisao") == "snapshot_solicitado")
    fim = next(i for i, l in enumerate(linhas)
               if i > ini and l.get("tipo") == "snapshot")
    no_ciclo = [q for q in quadros if ini + 2 <= q["linha"] <= fim]
    if no_ciclo:
        return False, (f"quadros válidos no intervalo inválido: "
                       f"{[q['quadro'] for q in no_ciclo]}")
    # Conferência independente da mesma fita (metadados coerentes).
    (outdir / "captura.json").write_text(json.dumps({
        "inicio_ms": T0, "fim_coleta_ms": T0 + 900, "duracao_ms": 900,
        "mensagens": 54, "depths": 52, "trades": 0, "snapshots": 2,
        "ressincronizacoes_ao_vivo": 0, "quedas": []}), encoding="utf-8")
    proc = rodar_check_livro(raw, "--quadros-every", "2")
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    # PASS_COM_NOTAS é aceitável só com nota explicativa (a invalidação da
    # abertura de ciclo conta uma ressincronização que a meta sintética não
    # previa); divergência nenhuma é tolerada.
    if verif["divergencias"]:
        return False, (f"conferência independente com divergências: "
                       f"{verif['divergencias'][:3]}")
    if verif["veredito"] not in ("PASS", "PASS_COM_NOTAS"):
        return False, f"conferência independente não passou: {verif['veredito']}"
    if final["idade_recepcao_ms"] != 250:
        return False, "idade divergente na conferência"
    return True, ("reentrada ok: diff 201 retido no ciclo aplicado pela ponte "
                  "(uid 201, topo 90500.00, idade 250 ms); nenhum quadro no "
                  "intervalo inválido; conferência independente PASS")


def caso_reentrada_captura_injetada():
    """O mesmo cenário dirigido, desta vez pela captura injetada (não fita
    escrita à mão): queda com livro válido, reconexão e eventos recebidos
    durante o REST do 2º snapshot (um termina em S=200, o 201 altera o
    topo). Fitа -> replay -> conferência independente."""
    outdir = pasta_exclusiva("reentrada-captura")
    P_TOP = "90500.00"
    P_VENDA2 = "90501.00"

    def fabricas():
        estado = {"n": 0}

        def fab():
            estado["n"] += 1
            if estado["n"] == 1:
                return {"last_update_id": 100,
                        "bids": [["90000.00", "1.0"]],
                        "asks": [["90001.00", "1.0"]]}
            time.sleep(1.0)  # REST do 2º snapshot: eventos chegam no meio
            return {"last_update_id": 200,
                    "bids": [["89999.00", "1.0"]],
                    "asks": [[P_VENDA2, "1.0"]]}
        return fab

    # depth(95,100) cobre a corrida inicial: se vier durante o REST da foto
    # 1 (S=100) é retido e superado pela ponte; se vier depois, é aplicado ao
    # vivo. Em qualquer caminho o ciclo 1 não aciona o passo 3.
    conn1 = {"messages": [msg_depth(95, 100)]
             + [msg_depth(100 + i, 100 + i) for i in range(1, 51)],
             "delay": 0.02, "queda_apos": 51}
    conn2 = {"messages": [
        json.dumps({"stream": "btcusdt@depth@100ms",
                    "data": {"e": "depthUpdate", "s": "BTCUSDT",
                             "U": 195, "u": 200, "E": 1_797_000_000_000,
                             "b": [["89999.50", "2.0"]], "a": []}}),
        json.dumps({"stream": "btcusdt@depth@100ms",
                    "data": {"e": "depthUpdate", "s": "BTCUSDT",
                             "U": 201, "u": 201, "E": 1_797_000_000_001,
                             "b": [[P_TOP, "0.0777"]], "a": []}}),
    ], "delay": 0.05}
    meta = rodar_captura_livro(outdir, [conn1, conn2], segundos=6.0,
                               fabrica_snapshot=fabricas(), max_reconnects=1)
    fita = ler_fita(outdir)
    snaps = [l for l in fita if l.get("tipo") == "snapshot"]
    if len(snaps) != 2:
        return False, f"esperados 2 snapshots, obtidos {len(snaps)}"
    raw = outdir / "fita-raw.jsonl"
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    final = quadros[-1]
    if final["ultimo_update_id"] != 201:
        return False, f"uid final {final['ultimo_update_id']}, esperado 201"
    mc = final["melhor_compra"]
    if mc is None or mc[0] != 90_500_000_000:
        return False, f"topo final {mc}, esperado 90500.00"
    if final["estado_exibido"] != "valido":
        return False, f"estado final: {final['estado_exibido']}"
    if final["idade_fonte"] != "fim_coleta" or final["idade_recepcao_ms"] is None:
        return False, f"idade mal registrada: {final['idade_fonte']}"
    proc = rodar_check_livro(raw, "--quadros-every", "2")
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    # PASS_COM_NOTAS aceitável só com nota explicativa (a invalidação da
    # abertura de ciclo conta ressincronização que o contador ao_vivo da
    # captura não previa); divergência nenhuma é tolerada.
    if verif["divergencias"]:
        return False, (f"conferência independente com divergências: "
                       f"{verif['divergencias'][:3]}")
    if verif["veredito"] not in ("PASS", "PASS_COM_NOTAS"):
        return False, f"conferência independente não passou: {verif['veredito']}"
    return True, ("captura injetada: queda -> reconexão -> eventos no REST do "
                  "2º snapshot retidos e aplicados pela ponte; uid 201, topo "
                  "90500.00; conferência independente PASS")


def caso_passo3_primeira_mensagem_ciclo():
    """Caso separado do PIT: primeira mensagem do ciclo com U=201 e snapshot
    S=200 implica repetir a foto (passo 3 oficial por procedimento: a
    referência é a do NOVO procedimento, não global). A ponte falha, nada é
    aplicado; o livro só volta com snapshot novo."""
    outdir = pasta_exclusiva("passo3-prim-mensagem")
    linhas = [
        {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": 100,
         "bids": [[preco_str(P1), qtd_str(Q1)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        depth(101, 101, bids=[(P2, 500)], E=10),
        {"tipo": "decisao", "decisao": "snapshot_solicitado", "motivo": "queda",
         "em_ms": T0 + 100, "fase": "inicializacao"},
        depth(201, 201, bids=[(P_TOP := 90_500_000_000, 600)], E=150),
        {"tipo": "snapshot", "received_local_ms": T0 + 200, "last_update_id": 200,
         "bids": [[preco_str(P2), qtd_str(1_000_000)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        {"tipo": "snapshot", "received_local_ms": T0 + 300, "last_update_id": 250,
         "bids": [[preco_str(P2), qtd_str(1_000_000)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        {"tipo": "fim_coleta", "received_local_ms": T0 + 400,
         "em_utc": "2026-12-12T00:00:00Z"},
    ]
    raw = gravar_fita(outdir, linhas)
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    if rel["pontes_falha"] != 1:
        return False, f"ponte falha inesperada: {rel['pontes_falha']}"
    final = quadros[-1]
    if final["ultimo_update_id"] != 250:
        return False, f"uid final {final['ultimo_update_id']}, esperado 250"
    if final["estado_exibido"] != "valido":
        return False, f"estado final: {final['estado_exibido']}"
    if final["melhor_compra"][0] != P2:
        return False, f"topo final {final['melhor_compra']}, esperado {P2}"
    return True, ("passo 3 por procedimento: primeira mensagem do ciclo U=201 "
                  "com S=200 -> repetir foto; ponte falhou sem aplicar nada; "
                  "snapshot novo restaurou o livro")


def caso_reentrada_ponte_falha_sucesso():
    """Ponte falha (cadeia quebrada no buffer do ciclo) seguida de sucesso:
    nada parcial é aplicado; o livro só volta com ponte que confirma
    continuidade. Fixture ajustada ao protocolo do PIT: cada ciclo retém
    também um evento que termina em S (passo 3 por procedimento ok); a
    falha vem da cadeia quebrada, não do passo 3 (caso do passo 3 testado
    separadamente em caso_passo3_primeira_mensagem_ciclo)."""
    outdir = pasta_exclusiva("reentrada-falha-sucesso")
    linhas = [
        {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": 100,
         "bids": [[preco_str(P1), qtd_str(Q1)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        depth(101, 101, bids=[(P2, 500)], E=10),
        {"tipo": "decisao", "decisao": "snapshot_solicitado", "motivo": "gap",
         "em_ms": T0 + 100, "fase": "inicializacao"},
        depth(195, 200, bids=[(P2, 550)], E=140),   # termina em S (passo 3 ok)
        depth(201, 201, bids=[(P2, 600)], E=150),   # cadeia quebrada no ciclo
        depth(300, 300, bids=[(P2, 700)], E=160),   # faltam 202..299
        {"tipo": "snapshot", "received_local_ms": T0 + 200, "last_update_id": 200,
         "bids": [[preco_str(P2), qtd_str(1_000_000)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        {"tipo": "decisao", "decisao": "snapshot_solicitado",
         "motivo": "ponte_falha", "em_ms": T0 + 250, "fase": "inicializacao"},
        depth(395, 400, bids=[(P2, 750)], E=290),   # termina em S (passo 3 ok)
        depth(401, 405, bids=[(P2, 800)], E=300),
        {"tipo": "snapshot", "received_local_ms": T0 + 350, "last_update_id": 400,
         "bids": [[preco_str(P2), qtd_str(2_000_000)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        {"tipo": "fim_coleta", "received_local_ms": T0 + 400,
         "em_utc": "2026-12-12T00:00:00Z"},
    ]
    raw = gravar_fita(outdir, linhas)
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    if rel.get("pontes_falha") != 1:
        return False, f"pontes_falha {rel.get('pontes_falha')}, esperado 1"
    if rel.get("resincronizacoes", 0) < 1:
        return False, f"ressincronização não registrada: {rel.get('resincronizacoes')}"
    final = quadros[-1]
    if final["estado"]["estado"] != "valido":
        return False, f"estado final {final['estado']}"
    if final["ultimo_update_id"] != 405:
        return False, f"uid final {final['ultimo_update_id']}, esperado 405"
    if final["melhor_compra"] != [P2, 800]:
        return False, (f"livro parcial vazou: melhor_compra "
                       f"{final['melhor_compra']}, esperado {[P2, 800]}")
    return True, "ponte falhou sem aplicar nada; sucesso posterior habilitou o livro"


def caso_queda_sem_recuperacao():
    """Queda sem reconexão: período inválido com início observado e
    intervalo inválido aberto nos metadados (incompletude evidente)."""
    outdir = pasta_exclusiva("queda-sem-recuperacao")
    msgs = [msg_trade(1), msg_depth(101, 101), msg_depth(102, 102)]
    # uma conexão só: após a queda, max_reconnects esgota (fabrica devolve
    # conexão sem mensagens e a captura encerra com intervalo aberto)
    meta = rodar_captura_livro(outdir, [{"messages": msgs, "delay": 0.1,
                                         "queda_apos": 3}],
                               segundos=4.0, fabrica_snapshot=SNAP_OK,
                               max_reconnects=0)
    fita = ler_fita(outdir)
    per = [l for l in fita if l.get("tipo") == "periodo_invalido"]
    if not per:
        return False, "período inválido da queda não gravado"
    if any(l.get("de_ms") == l.get("ate_ms") - 1 for l in per):
        return False, "período artificial agora-1 ainda presente"
    ivi = meta.get("intervalo_invalido_aberto")
    if not ivi:
        return False, "intervalo inválido aberto não registrado na meta"
    # Término <5 s após a queda: terminal, JSON e verificador mostram o
    # livro fora de validade (ressincronizando, idade sem evidência).
    raw = outdir / "fita-raw.jsonl"
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    final = quadros[-1]
    if not final["estado_exibido"].startswith("ressincronizando"):
        return False, f"estado após a queda não é ressincronizando: {final['estado_exibido']}"
    if final["idade_fonte"] != "sem_evidencia":
        return False, f"fonte da idade após a queda: {final['idade_fonte']}"
    proc = subprocess.run([str(APP_LIVRO), "display", "--raw", str(raw),
                           "--quadros-every", "1"],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    if "ressincronizando" not in proc.stdout.decode("utf-8", "replace"):
        return False, "terminal não mostra ressincronizando após a queda"
    rodar_check_livro(raw, "--quadros-every", "2")
    verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
    items = [d["item"] for d in verif["divergencias"]]
    if verif["veredito"] != "FAIL":
        return False, f"sessão sem recuperação deveria FAIL: {verif['veredito']}"
    if ("sincronizacao.nao_concluida" not in items
            or "sessao.intervalo_invalido_aberto" not in items):
        return False, f"motivos de FAIL ausentes: {items}"
    return True, (f"queda sem recuperação: período inválido de {per[0]['de_ms']} "
                  f"a {per[0]['ate_ms']} (início observado); meta com intervalo "
                  f"aberto; terminal/JSON/verificador com livro inválido")


def caso_livro_cruzado():
    """Livro cruzado (melhor compra > melhor venda) nunca sai como válido:
    JSON, relatório e terminal exibem defasado (livro cruzado); o livro em
    si segue tecnicamente válido (snapshot + diffs contínuos)."""
    outdir = pasta_exclusiva("livro-cruzado")
    P_CROSS = 90_500_000_000  # 90500.00 > melhor venda 90001.00
    linhas = [
        {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": 100,
         "bids": [[preco_str(P1), qtd_str(Q1)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        depth(101, 101, bids=[(P_CROSS, 500)], E=10),
        {"tipo": "fim_coleta", "received_local_ms": T0 + 500,
         "em_utc": "2026-12-12T00:00:00Z"},
    ]
    raw = gravar_fita(outdir, linhas)
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    final = quadros[-1]
    if final["estado_exibido"] == "valido":
        return False, "livro cruzado exibido como válido"
    if "livro cruzado" not in final["estado_exibido"]:
        return False, f"cruzamento não sinalizado no JSON: {final['estado_exibido']}"
    if "livro cruzado" not in rel["estado_exibido"]:
        return False, f"cruzamento ausente do relatório: {rel['estado_exibido']}"
    proc = subprocess.run([str(APP_LIVRO), "display", "--raw", str(raw),
                           "--quadros-every", "1"],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    if "livro cruzado" not in proc.stdout.decode("utf-8", "replace"):
        return False, "terminal não sinalizou o livro cruzado"
    return True, "livro cruzado: JSON, relatório e terminal exibem defasado (livro cruzado)"


def caso_estouro_repetido():
    """Estouros repetidos: o hold é reiniciado por ciclo (limite efetivo) e
    não cresce sem fim entre estouros."""
    outdir = pasta_exclusiva("estouro-repetido")
    msgs = [msg_depth(100 + i, 100 + i) for i in range(30)]

    def snapshot_nunca_completa():
        time.sleep(1.0)  # nunca completa antes do próximo estouro
        return SNAP_OK()

    meta = rodar_captura_livro(outdir, [{"messages": msgs, "delay": 0.1}],
                               segundos=3.0, fabrica_snapshot=snapshot_nunca_completa,
                               buffer_max=3)
    fita = ler_fita(outdir)
    dec = decisoes(fita)
    n_estouros = dec.count("buffer_cheio")
    if n_estouros < 3:
        return False, f"estouros insuficientes: {n_estouros}"
    hold_max = meta.get("hold_max_observado")
    if hold_max is None or hold_max > 3:
        return False, f"limite efetivo do hold não comprovado: {hold_max}"
    return True, (f"{n_estouros} estouros repetidos; hold observado <= 3 "
                  f"(máx {hold_max}); reinício por ciclo comprovado")


def caso_idade_quadros():
    """Idade unificada: quadros com idade_recepcao_ms não nulo, defasagem por
    silêncio visível mesmo com negócios continuando, e fonte da idade."""
    outdir = pasta_exclusiva("idade-quadros")
    linhas = [
        {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": 100,
         "bids": [[preco_str(P1), qtd_str(Q1)]],
         "asks": [[preco_str(P3), qtd_str(Q1)]]},
        depth(101, 101, bids=[(P2, 500)], E=10),      # último depth válido
        trade(7, E=200),                               # negócio continua depois
        {"tipo": "fim_coleta", "received_local_ms": T0 + 13000,
         "em_utc": "2026-12-12T00:00:13Z"},
    ]
    raw = gravar_fita(outdir, linhas)
    quadros, rel, _ = rodar_replay(raw, quadros_every=1)
    if not quadros:
        return False, "nenhum quadro"
    nulas = [q["quadro"] for q in quadros if q.get("idade_recepcao_ms") is None]
    if nulas:
        return False, f"quadros com idade nula: {nulas}"
    final = quadros[-1]
    if final["idade_fonte"] != "fim_coleta":
        return False, f"fonte da idade final: {final['idade_fonte']}"
    meio = quadros[0]
    if meio["idade_fonte"] != "recepcao_quadro":
        return False, f"fonte da idade do meio: {meio['idade_fonte']}"
    if not final["estado_exibido"].startswith("defasado (profundidade sem updates há"):
        return False, f"defasagem por silêncio ausente: {final['estado_exibido']}"
    if "negócios continuaram" not in final["estado_exibido"]:
        return False, f"continuidade de negócios não evidenciada: {final['estado_exibido']}"
    if final["ultimos_negocios_ms"] is None:
        return False, "ultimos_negocios_ms nulo"
    return True, (f"idade unificada: {len(quadros)} quadros com idade, defasado "
                  f"por silêncio ({final['idade_recepcao_ms']} ms) com negócios "
                  f"continuando")


def caso_verificador_mutacao_idade():
    """Mutações dirigidas no verificador: idade, estado exibido e índice de
    quadro adulterados geram FAIL na grade."""
    outdir = pasta_exclusiva("verificador-mutacao-idade")
    raw = fita_sintetica_check(outdir)
    rodar_check_livro(raw, "--quadros-every", "2")
    base = [json.loads(l) for l in
            (outdir / "quadros-livro.jsonl").read_text(encoding="utf-8").splitlines()
            if l.strip()]
    alvos = [
        ("idade_recepcao_ms", lambda q: q.update({"idade_recepcao_ms": 999999})),
        ("estado_exibido", lambda q: q.update({"estado_exibido": "defasado (x)"})),
        ("quadro", lambda q: q.update({"quadro": q.get("quadro", 0) + 7})),
    ]
    for nome, mutar in alvos:
        adulterados = [dict(q) for q in base]
        for q in adulterados:
            if q.get("tipo") == "quadro":
                mutar(q)
                break
        path = outdir / f"quadros-mut-{nome}.jsonl"
        path.write_text("\n".join(json.dumps(q) for q in adulterados),
                        encoding="utf-8")
        rodar_check_livro(raw, "--quadros", str(path))
        verif = json.loads((outdir / "verificacao-livro.json").read_text(encoding="utf-8"))
        items = [d["item"] for d in verif["divergencias"]]
        if verif["veredito"] != "FAIL" or nome not in items:
            return False, (f"mutação de {nome} não detectada: "
                           f"{verif['veredito']} {items[:4]}")
    return True, "mutações de idade, estado exibido e índice de quadro -> FAIL"



def caso_ativo_exchange_info():
    """r34: passo de preço, base e cotação lidos da resposta pública de
    exchangeInfo; símbolo inexistente, fora de negociação ou sem passo é
    erro (nunca se chuta). Sem rede: só a função pura."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import binance_livro_capture as cap
    dados = {"symbols": [{
        "symbol": "ETHUSDT", "status": "TRADING", "baseAsset": "ETH", "quoteAsset": "USDT",
        "filters": [{"filterType": "PRICE_FILTER", "tickSize": "0.01000000"},
                    {"filterType": "LOT_SIZE", "stepSize": "0.00010000"}]}]}
    a = cap.ativo_de_exchange_info(dados, "ethusdt")
    if (a["simbolo"], a["tick"], a["base"], a["cotacao"]) != ("ETHUSDT", "0.01000000", "ETH", "USDT"):
        return False, f"ativo errado: {a}"
    erros = 0
    for d, s in [(dados, "SOLUSDT"),
                 ({"symbols": [dict(dados["symbols"][0], status="BREAK")]}, "ETHUSDT"),
                 ({"symbols": [dict(dados["symbols"][0], filters=[])]}, "ETHUSDT"),
                 (dados, "ETH-USDT")]:
        try:
            cap.ativo_de_exchange_info(d, s)
        except ValueError:
            erros += 1
    if erros != 4:
        return False, f"só {erros}/4 casos inválidos recusados"
    snap, stream = cap.urls_do_simbolo("ethusdt")
    if "symbol=ETHUSDT" not in snap or "ethusdt@trade/ethusdt@depth@100ms" not in stream:
        return False, f"URLs erradas: {snap} {stream}"
    return True, "ETHUSDT lido; inexistente, parado, sem passo e símbolo inválido recusados"

CASOS = [
    ("snapshot + diffs contínuos", caso_snapshot_e_diffs),
    ("remoção por quantidade zero", caso_remocao_por_zero),
    ("perda com ressincronização", caso_perda_e_ressincronizacao),
    ("reconexão com snapshot novo", caso_reconexao),
    ("sobreposição e dados antigos", caso_sobreposicao_e_dados_antigos),
    ("trades separados do livro", caso_trades_nao_tocam_o_livro),
    ("determinismo do replay", caso_determinismo),
    ("ponte inicial por IDs", caso_ponte_inicial),
    ("ponte falha sem avanço", caso_ponte_falha),
    ("quarentena atômica do evento", caso_quarentena_atomica),
    ("snapshot inválido não habilita", caso_snapshot_invalido),
    ("captura: snapshot lento", caso_capture_snapshot_lento),
    ("captura: falha e repetição do REST", caso_capture_snapshot_falha),
    ("captura: REST sempre falho", caso_capture_snapshot_falha_total),
    ("captura: buffer cheio reinicia", caso_capture_buffer_cheio),
    ("captura: queda e reconexão", caso_capture_reconexao_queda),
    ("verificador: grade completa", caso_verificador_grade_completa),
    ("verificador: omissão de quadro", caso_verificador_omite_quadro),
    ("verificador: duplicação de quadro", caso_verificador_duplica_quadro),
    ("verificador: níveis adulterados", caso_verificador_adultera_niveis),
    ("verificador: metadados ausentes", caso_verificador_metadados_ausentes),
    ("verificador: metadados corrompidos", caso_verificador_metadados_corrompidos),
    ("reentrada: ciclo de replay", caso_reentrada_ciclo_replay),
    ("reentrada: captura injetada", caso_reentrada_captura_injetada),
    ("passo 3: primeira mensagem do ciclo", caso_passo3_primeira_mensagem_ciclo),
    ("livro cruzado nunca válido", caso_livro_cruzado),
    ("reentrada: ponte falha e sucesso", caso_reentrada_ponte_falha_sucesso),
    ("captura: queda sem recuperação", caso_queda_sem_recuperacao),
    ("captura: estouro repetido", caso_estouro_repetido),
    ("idade: quadros unificados", caso_idade_quadros),
    ("verificador: mutação de idade/estado/índice", caso_verificador_mutacao_idade),
    ("ativo: passo de preço da lista pública", caso_ativo_exchange_info),
]


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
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