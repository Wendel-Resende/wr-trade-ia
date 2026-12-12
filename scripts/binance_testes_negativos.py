#!/usr/bin/env python3
"""Testes negativos offline do conector Binance Spot da WR Trade IA.

Roda tudo em localhost com um servidor WebSocket falso (biblioteca websockets,
nenhum acesso à internet), com conexões injetadas determinísticas e com
arquivos sintéticos. Cada caso usa pasta de teste EXCLUSIVA em D:
(data/binance/testes-negativos/<caso>-<timestamp>) e nada pré-existente é
apagado. Cobre:

1. Falha ao reconectar sem mensagens: servidor que fecha a conexão a cada
   tentativa -> captura sai com erro, `captura.json` existe com o motivo e a
   fita parcial é preservada.
2. Queda com retomada e IDs descontínuos: primeira conexão envia 5 negócios e
   cai; a retomada envia mais 4 com IDs saltados (lacuna real) -> queda
   registrada e verificação SEM PASS: lacuna listada, replay trava no ponto.
3. IDs descontínuos direto na gravação -> lacuna listada, sem PASS.
4. Janela omitida no quadro do motor -> `conferir_quadro` detecta e reporta.
5. Linha inválida na gravação -> quarentena contada com motivo, sem PASS limpo.
6. Sessão existente NÃO é sobrescrita: captura recusa pasta não vazia com
   mensagem específica, usando duração válida, e nada é alterado.
7. Fita com 5 quadros e UMA duplicata idêntica -> veredito PASS com a
   duplicata contada pelo motor e volumes sem dupla contagem.
8. Fita com ID conflitante -> quarentena contada, veredito sem PASS limpo.
9. Fechamento lento (unidade, conexão injetada): fim de coleta marcado antes
   do fechamento; fechamento medido separadamente; silêncio final não inclui
   o tempo de fechamento.
10. Falha ao abrir reconexão APÓS mensagens (unidade): fita parcial
    preservada, queda e erro de reconexão registrados, captura marcada como
    falha.
11. Silêncio real (servidor localhost que envia negócios e depois silencia
    mantendo a conexão): sem queda falsa, silêncio grande registrado e aviso
    de silêncio final.
12. Saída adulterada no HORÁRIO: quadros do motor gravados, as_of retornado
    adulterado no quadro do meio E no quadro final -> FAIL com divergência
    explícita (o retornado precisa ser igual ao enviado).
13. Saída adulterada nas DUPLICATAS: contagem do motor no quadro final
    adulterada -> FAIL comparando motor, normalizador e brutos separadamente.
14. Saída adulterada na OMISSÃO de ID: contagem de aceitos do quadro final
    rebaixada -> FAIL na conferência de contagem.
15. Regressão na captura antiga (capture-20261212T122358Z): mesma pasta
    copiada para teste, veredito idêntico ao original e arquivos originais
    intactos (hash antes/depois).
16. Regressão na captura nova (capture-20261212T131058Z): idem, PASS limpo.

Uso: python scripts/binance_testes_negativos.py
Código de saída 0 se todos os casos passarem.
"""
from __future__ import annotations

import asyncio
import importlib.util
import io
import json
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


def pasta_exclusiva(nome: str) -> Path:
    """Pasta exclusiva em D:; nada pré-existente é apagado."""
    p = TESTDIR / f"{nome}-{time.time_ns()}"
    p.mkdir(parents=True)
    return p


def trade(t: int, i: int, m: bool = True, price: str = "90000.00") -> dict:
    T = T0 + i * 1000
    return {"e": "trade", "E": T + 1, "s": "BTCUSDT", "t": t,
            "p": price, "q": "0.00100000", "T": T, "m": m, "M": True}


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
        await asyncio.Future()

    def run():
        loop = asyncio.new_event_loop()
        asyncio.set_event_loop(loop)
        loop.run_until_complete(amain())

    threading.Thread(target=run, daemon=True).start()
    pronto.wait(timeout=10)

    def parar():
        server = holder.get("server")
        if server is not None:
            server.close()

    return holder["porta"], parar


def rodar_captura(url: str, outdir: Path, segundos: float = 5.0,
                  max_reconnects: int = 2):
    import subprocess
    return subprocess.run(
        [sys.executable, str(CAPTURE), "--url", url, "--seconds", str(segundos),
         "--outdir", str(outdir), "--max-reconnects", str(max_reconnects)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=90)


def rodar_check(raw: Path, frames: Path = None):
    import subprocess
    cmd = [sys.executable, str(CHECK), "--raw", str(raw)]
    if frames is not None:
        cmd += ["--frames", str(frames)]
    return subprocess.run(
        cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=180)


def carregar_captura():
    spec = importlib.util.spec_from_file_location("bc", CAPTURE)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def carregar_check():
    spec = importlib.util.spec_from_file_location("chk", CHECK)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


# ---------------------------------------------------------------------------
# Casos

def caso_falha_reconectar():
    async def handler(ws):
        await ws.close()  # aceita e fecha imediatamente, sempre

    porta, parar = servidor(handler)
    outdir = pasta_exclusiva("falha-reconectar")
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


def caso_queda_com_retomada():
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
            await asyncio.sleep(120)

    porta, parar = servidor(handler)
    outdir = pasta_exclusiva("queda-retomada")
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
        rodar_check(outdir / "fita-raw.jsonl")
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


def caso_ids_descontinuos_direto():
    outdir = pasta_exclusiva("ids-descontinuos")
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        for idx, t in enumerate([100, 101, 102, 105, 106, 107]):
            f.write(linha(T0 + idx * 1000 + 50, trade(t, idx)) + "\n")
    rodar_check(raw)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] == "PASS":
        return False, "PASS com IDs descontínuos"
    if not verif["ids"]["lacunas"]:
        return False, "lacuna não listada"
    return True, f"veredito={verif['veredito']}, lacuna {verif['ids']['lacunas']}"


def caso_janela_omitida():
    chk = carregar_check()
    frame = {
        "accumulated": {"buy": 0, "sell": 0, "unknown": 0},
        "accepted": 0, "last_price_micros": 0, "last_trade_ms": 0,
        "windows": [],  # janelas omitidas de propósito
    }
    esperado = {"id_set": set(), "contagem": 0,
                "volume": {"buy": 0, "sell": 0, "unknown": 0},
                "preco_ultimo_micros": None, "hora_ultimo_negocio_ms": None}
    div = chk.conferir_quadro(frame, esperado, [], 1000)
    omitidas = [d for d in div if "omitida" in d["item"]]
    if len(omitidas) != 2:
        return False, f"esperava 2 divergências de janela omitida, veio {len(omitidas)}"
    return True, "janela 15 s e 60 s omitidas detectadas"


def caso_linha_invalida():
    outdir = pasta_exclusiva("linha-invalida")
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        for i in range(5):
            f.write(linha(T0 + i * 1000 + 50, trade(200 + i, i)) + "\n")
        f.write("{isso não é json\n")
        payload = trade(205, 5)
        payload["e"] = "depthUpdate"
        f.write(linha(T0 + 6 * 1000 + 50, payload) + "\n")
    rodar_check(raw)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] == "PASS":
        return False, "PASS com linha inválida na gravação"
    if len(verif["contagens"]["problemas_esquema_python"]) != 2:
        return False, f"problemas de esquema inesperados: {verif['contagens']['problemas_esquema_python']}"
    if verif["contagens"]["quarentenados"] != 2:
        return False, f"quarentenas inesperadas: {verif['contagens']['quarentenados']}"
    return True, (f"veredito={verif['veredito']}, 2 problemas de esquema, "
                  f"2 quarentenas com motivo")


def caso_nao_sobrescrever():
    outdir = pasta_exclusiva("nao-sobrescrever")
    marcador = outdir / "captura.json"
    marcador.write_text('{"sinal": "preexistente"}', encoding="utf-8")
    proc = rodar_captura("ws://127.0.0.1:1/x", outdir, segundos=5.0)
    try:
        err = proc.stderr.decode("utf-8")
    except UnicodeDecodeError:
        err = proc.stderr.decode("cp1252", "replace")
    if proc.returncode != 2:
        return False, f"esperava recusa (exit 2), veio {proc.returncode}: {err[:120]}"
    if "sessão existente" not in err:
        return False, f"recusa sem mensagem específica de sessão existente: {err[:160]}"
    if marcador.read_text(encoding="utf-8") != '{"sinal": "preexistente"}':
        return False, "arquivo preexistente foi alterado"
    if (outdir / "fita-raw.jsonl").exists():
        return False, "fita nova foi criada sobre pasta existente"
    return True, "pasta não vazia recusada com exit 2 e mensagem específica; nada alterado"


def fita_completa(outdir: Path, repetir=None, price_repetido=None):
    """Fita de 70 s (suficiente para 5 quadros: 4 alvos + final)."""
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        for i in range(70):
            f.write(linha(T0 + i * 1000 + 50, trade(400 + i, i)) + "\n")
        if repetir is not None:
            payload = trade(400 + repetir, repetir,
                            price=price_repetido or "90000.00")
            f.write(linha(T0 + 200000, payload) + "\n")
    return raw


def caso_duplicata_identica():
    outdir = pasta_exclusiva("duplicata-identica")
    raw = fita_completa(outdir, repetir=10)
    rodar_check(raw)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    c = verif["contagens"]
    if verif["veredito"] != "PASS":
        return False, f"esperava PASS com duplicata legítima, veio {verif['veredito']}: {verif['divergencias'][:2]}"
    if c["repeticoes_identicas"] != 1 or c["duplicatas_motor"] != 1:
        return False, f"contagem de duplicatas errada: {c}"
    if c["ids_unicos"] != 70 or c["linhas_validas_na_gravacao"] != 71:
        return False, f"contagem bruta errada: {c}"
    pontos = verif["pontos_verificados"]
    if len(pontos) != 5:
        return False, f"esperava 5 quadros verificados, veio {len(pontos)}"
    return True, (f"PASS com 1 duplicata contada pelo motor, 5 quadros, "
                  f"volumes sem dupla contagem")


def caso_id_conflitante():
    outdir = pasta_exclusiva("id-conflitante")
    raw = fita_completa(outdir, repetir=10, price_repetido="90000.01")
    rodar_check(raw)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    c = verif["contagens"]
    if verif["veredito"] == "PASS":
        return False, "PASS com ID conflitante"
    if len(c["repeticoes_conflitantes"]) != 1:
        return False, f"conflito não classificado: {c}"
    if c["quarentenados"] < 1:
        return False, f"conflito não foi para quarentena: {c}"
    return True, (f"veredito={verif['veredito']}, conflito classificado e em "
                  f"quarentena")


class FakeWS:
    """Conexão falsa determinística para testes de unidade da captura."""

    def __init__(self, messages, falha_apos=False, close_delay=0.0):
        self.messages = list(messages)
        self.falha_apos = falha_apos
        self.close_delay = close_delay

    async def recv(self):
        if self.messages:
            return self.messages.pop(0)
        if self.falha_apos:
            raise websockets.exceptions.ConnectionClosedError(None, None)
        await asyncio.sleep(3600)  # silêncio até o timeout da captura

    async def close(self):
        if self.close_delay:
            await asyncio.sleep(self.close_delay)


def caso_fechamento_lento():
    bc = carregar_captura()
    outdir = pasta_exclusiva("fechamento-lento")
    arquivo = io.StringIO()
    msg = json.dumps(trade(500, 0))
    chamadas = {"n": 0}

    async def fabrica(url):
        chamadas["n"] += 1
        return FakeWS([msg], close_delay=0.8)  # fechamento lento de propósito

    captura = bc.Captura("ws://fake/x", 1.0, arquivo, 2, fabrica_conexao=fabrica)
    asyncio.run(captura.executar())
    meta = captura.meta
    if "fim_coleta_ms" not in meta or "fechamento_ms" not in meta:
        return False, f"campos de fechamento ausentes: {sorted(meta)}"
    if not (600 <= meta["fechamento_ms"] <= 2500):
        return False, f"fechamento lento não medido: {meta['fechamento_ms']} ms"
    if meta["fim_coleta_ms"] > meta["fim_ms"]:
        return False, "fim de coleta depois do fim"
    # Orçamento de 1 s com negócio no início: o silêncio real é ~1 s. Se a
    # medição incluísse o fechamento (0,8 s), daria ~1,8 s.
    if meta["silencio_final_ms"] > 1300:
        return False, (f"silêncio final incluiu o fechamento: "
                       f"{meta['silencio_final_ms']} ms")
    return True, (f"fechamento medido à parte ({meta['fechamento_ms']} ms), "
                  f"silêncio final {meta['silencio_final_ms']} ms sem o fechamento")


def caso_falha_reconexao_apos_mensagens():
    bc = carregar_captura()
    outdir = pasta_exclusiva("falha-reconexao-pos-mensagens")
    arquivo = io.StringIO()
    chamadas = {"n": 0}

    async def fabrica(url):
        chamadas["n"] += 1
        if chamadas["n"] == 1:
            return FakeWS([json.dumps(trade(600 + i, i)) for i in range(2)],
                          falha_apos=True)
        raise ConnectionRefusedError("conexão recusada")

    captura = bc.Captura("ws://fake/x", 5.0, arquivo, 1, fabrica_conexao=fabrica)
    asyncio.run(captura.executar())
    meta = captura.meta
    if meta.get("mensagens") != 2:
        return False, f"mensagens esperadas 2, veio {meta.get('mensagens')}"
    if len(meta.get("quedas", [])) != 1:
        return False, f"queda não registrada: {meta.get('quedas')}"
    if not meta.get("erros_de_conexao"):
        return False, "erro ao abrir a reconexão não registrado"
    if not meta.get("falha"):
        return False, "captura não marcada como falha"
    if arquivo.getvalue().count("\n") != 2:
        return False, "fita parcial não preservada"
    if meta.get("conexoes_bem_sucedidas") != 1 or meta.get("conexoes_tentadas") != 2:
        return False, f"contagem de conexões errada: {meta.get('conexoes_tentadas')}/{meta.get('conexoes_bem_sucedidas')}"
    return True, (f"2 mensagens preservadas, queda + erro de reconexão "
                  f"registrados, captura marcada como falha")


def caso_silencio_real():
    async def handler(ws):
        for i in range(3):
            await ws.send(json.dumps(trade(700 + i, i)))
            await asyncio.sleep(0.05)
        await asyncio.sleep(120)  # conexão viva, em silêncio

    porta, parar = servidor(handler)
    outdir = pasta_exclusiva("silencio-real")
    try:
        proc = rodar_captura(f"ws://127.0.0.1:{porta}/x", outdir, segundos=8.0)
        meta = json.loads((outdir / "captura.json").read_text(encoding="utf-8"))
        if meta.get("mensagens") != 3:
            return False, f"mensagens inesperadas: {meta.get('mensagens')}"
        if meta.get("quedas"):
            return False, f"queda falsa em silêncio real: {meta.get('quedas')}"
        if meta.get("silencio_final_ms", 0) < 5000:
            return False, f"silêncio final não registrado: {meta.get('silencio_final_ms')}"
        if not meta.get("aviso_silencio_final"):
            return False, "silêncio final sem queda não recebeu aviso"
        return True, (f"sem queda falsa, silêncio final {meta['silencio_final_ms']} ms "
                      f"na conexão viva, aviso emitido")
    finally:
        parar()


def carregar_quadros_motor(outdir: Path):
    """Lê os quadros exatamente como o motor devolveu (gravados pelo checker)."""
    path = outdir / "quadros-motor.jsonl"
    return [json.loads(l) for l in
            path.read_text(encoding="utf-8").splitlines() if l.strip()]


def gravar_quadros_adulterados(outdir: Path, nome: str, quadros) -> Path:
    path = outdir / nome
    path.write_text("\n".join(json.dumps(q) for q in quadros) + "\n",
                    encoding="utf-8")
    return path


def caso_adulteracao_horario():
    """Retornado != enviado no horário tem de falhar, inclusive no quadro
    final (alvo None)."""
    outdir = pasta_exclusiva("adulteracao-horario")
    raw = fita_completa(outdir)
    rodar_check(raw)
    base = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if base["veredito"] != "PASS":
        return False, (f"base deveria ser PASS: {base['veredito']} "
                       f"{base['divergencias'][:2]}")
    quadros = carregar_quadros_motor(outdir)
    if len(quadros) != 5:
        return False, f"esperava 5 quadros de base, veio {len(quadros)}"
    quadros[2]["as_of_ms"] += 5000     # quadro do meio
    quadros[-1]["as_of_ms"] -= 7000    # quadro final (alvo None)
    tampered = gravar_quadros_adulterados(outdir, "quadros-adulterados-horario.jsonl", quadros)
    rodar_check(raw, frames=tampered)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] != "FAIL":
        return False, f"saída adulterada no horário não falhou: {verif['veredito']}"
    items = [d["item"] for d in verif["divergencias"]]
    if items.count("as_of.retornado_diverge_do_enviado") != 2:
        return False, f"esperava 2 divergências de as_of: {items}"
    final = [p for p in verif["pontos_verificados"] if p["alvo_ms"] is None]
    if not final or final[0]["as_of_ms_retornado"] == final[0]["as_of_ms_enviado"]:
        return False, "quadro final não registrou retornado != enviado"
    return True, ("FAIL com divergência explícita no meio e no quadro final; "
                  "alvo/enviado/retornado gravados separadamente")


def caso_adulteracao_duplicatas():
    """Contagem de duplicatas do motor adulterada no quadro final tem de
    falhar contra brutos E contra o normalizador, separadamente."""
    outdir = pasta_exclusiva("adulteracao-duplicatas")
    raw = fita_completa(outdir, repetir=10)
    rodar_check(raw)
    base = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if base["veredito"] != "PASS":
        return False, f"base deveria ser PASS: {base['veredito']}"
    quadros = carregar_quadros_motor(outdir)
    if quadros[-1].get("duplicates") != 1:
        return False, f"base esperava 1 duplicata do motor: {quadros[-1].get('duplicates')}"
    quadros[-1]["duplicates"] = 2
    tampered = gravar_quadros_adulterados(outdir, "quadros-adulterados-duplicatas.jsonl", quadros)
    rodar_check(raw, frames=tampered)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] != "FAIL":
        return False, f"duplicatas adulteradas não falharam: {verif['veredito']}"
    items = [d["item"] for d in verif["divergencias"]]
    for item in ("motor.duplicatas_vs_repeticoes_identicas_brutas",
                 "motor.duplicatas_vs_normalizador"):
        if item not in items:
            return False, f"divergência esperada ausente: {item} em {items}"
    return True, "FAIL com motor x brutos e motor x normalizador reportados separadamente"


def caso_adulteracao_omissao_id():
    """Negócio omitido na saída do motor (aceitos rebaixados no quadro
    final) tem de falhar na conferência de contagem."""
    outdir = pasta_exclusiva("adulteracao-omissao-id")
    raw = fita_completa(outdir)
    rodar_check(raw)
    base = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if base["veredito"] != "PASS":
        return False, f"base deveria ser PASS: {base['veredito']}"
    quadros = carregar_quadros_motor(outdir)
    quadros[-1]["accepted"] -= 1
    tampered = gravar_quadros_adulterados(outdir, "quadros-adulterados-omissao.jsonl", quadros)
    rodar_check(raw, frames=tampered)
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    if verif["veredito"] != "FAIL":
        return False, f"omissão de ID não falhou: {verif['veredito']}"
    items = [d["item"] for d in verif["divergencias"]]
    if "contagem.aceitos" not in items:
        return False, f"divergência contagem.aceitos ausente: {items}"
    return True, "FAIL na contagem de aceitos com ID omitido no quadro final"


def _hash_pasta(pasta: Path):
    import hashlib
    h = {}
    for f in sorted(pasta.iterdir()):
        if f.is_file():
            h[f.name] = hashlib.sha256(f.read_bytes()).hexdigest()
    return h


def _regressao_captura(pasta_nome: str, veredito_esperado: str):
    src = BASE / "data" / "binance" / pasta_nome
    raw_src = src / "fita-raw.jsonl"
    if not raw_src.exists():
        return False, f"captura de regressão ausente: {raw_src}"
    antes = _hash_pasta(src)
    outdir = pasta_exclusiva(f"regressao-{pasta_nome.lower()}")
    import shutil
    shutil.copy2(raw_src, outdir / "fita-raw.jsonl")
    if (src / "captura.json").exists():
        shutil.copy2(src / "captura.json", outdir / "captura.json")
    rodar_check(outdir / "fita-raw.jsonl")
    verif = json.loads((outdir / "verificacao.json").read_text(encoding="utf-8"))
    verif_original = src / "verificacao.json"
    if verif_original.exists():
        esperado_guardado = json.loads(
            verif_original.read_text(encoding="utf-8"))["veredito"]
        if verif["veredito"] != esperado_guardado:
            return False, (f"veredito mudou na regressão: {verif['veredito']} "
                           f"!= {esperado_guardado}")
    if verif["veredito"] != veredito_esperado:
        return False, (f"esperava {veredito_esperado}, veio {verif['veredito']}: "
                       f"{verif['divergencias'][:2]}")
    depois = _hash_pasta(src)
    if antes != depois:
        return False, "originais da captura foram alterados pela regressão"
    return True, (f"veredito {verif['veredito']} igual ao original; "
                  f"{len(antes)} arquivos originais intactos (hash)")


def caso_regressao_captura_antiga():
    ok, detalhe = _regressao_captura("capture-20261212T122358Z", "PASS_COM_NOTAS")
    if ok:
        detalhe += "; nota de silêncio antigo mantida"
    return ok, detalhe


def caso_regressao_captura_nova():
    return _regressao_captura("capture-20261212T131058Z", "PASS")


CASOS = [
    ("falha ao reconectar", caso_falha_reconectar),
    ("queda com retomada e IDs descontínuos", caso_queda_com_retomada),
    ("IDs descontínuos direto na gravação", caso_ids_descontinuos_direto),
    ("janela omitida no quadro", caso_janela_omitida),
    ("linha inválida na gravação", caso_linha_invalida),
    ("sessão existente não sobrescrita", caso_nao_sobrescrever),
    ("duplicata idêntica com 5 quadros", caso_duplicata_identica),
    ("ID conflitante", caso_id_conflitante),
    ("fechamento lento medido à parte", caso_fechamento_lento),
    ("falha ao reconectar após mensagens", caso_falha_reconexao_apos_mensagens),
    ("silêncio real sem queda falsa", caso_silencio_real),
    ("saída adulterada no horário", caso_adulteracao_horario),
    ("saída adulterada nas duplicatas", caso_adulteracao_duplicatas),
    ("saída adulterada na omissão de ID", caso_adulteracao_omissao_id),
    ("regressão captura antiga", caso_regressao_captura_antiga),
    ("regressão captura nova", caso_regressao_captura_nova),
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