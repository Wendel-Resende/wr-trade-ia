# Mesa de Replay (somente replay, offline)

Primeira fatia desktop da WR Trade IA: carregar uma sessão GRAVADA e
validada do livro Spot BTCUSDT, exibir livro, fita de negócios, relógio
comum, origem, idade e estado, com pausar/retomar. Ramo `feat/mesa-replay`,
a partir de `223820a` (rodada corretiva do livro). **Nenhuma conta, nenhum
sinal, nenhuma ordem, nenhum socket de mercado**: tudo vem da gravação.

## Arquitetura: um motor só

A orquestração do procedimento oficial do provedor foi extraída do binário
`wt_livro` para a biblioteca `wt_core::replay_livro` (commit deste marco):
retenção por ciclo, ponte oficial tudo-ou-nada, invalidação imediata em
abertura de ciclo/perda/queda, idade unificada e contadores. `wt_livro`
(replay e terminal) e `wt-mesa` (janela desktop) consomem a MESMA
biblioteca — critério técnico do AGENTS.md ("usar a mesma lógica no replay
e na leitura ao vivo"). O estado do livro é o motor real
(`connectors::binance_livro`): snapshot + diffs com validação atômica.

- `crates/wt-core/src/replay_livro.rs` — `ReplaySessao` (alimentar/quadro/
  finalizar), `estado_exibido`, ponte e helpers; 3 testes unitários.
- `crates/wt-core/src/bin/wt_livro.rs` — CLI, medição de processamento e
  exibição (quadros JSON / terminal), sobre a biblioteca.
- `crates/wt-mesa/` — janela Tauri (`wt-mesa`), UI em `ui/index.html`,
  sem dependências novas (mesmas versões já travadas do `wt-ui`).

## Portão da sessão (antes de exibir cotações)

`carregar_sessao` + `validar_sessao` bloqueiam, com motivos explícitos,
sessão vazia, fita sem `fim_coleta` (truncada), sem snapshot, metadados
incompletos (`inicio_ms`, `fim_coleta_ms`, `duracao_ms`, `mensagens`,
`depths`, `trades`, `snapshots`), fim incoerente, captura com falha
declarada, intervalo inválido aberto e divergência de contagens brutas
(fita x metadados). Sessão bloqueada NÃO mostra cotação: a UI exibe a
lista de motivos. Testado em `scripts/binance_mesa_testes.py`.

## Processamento: sequencial, sem evento futuro

A thread de feed avança o relógio virtual da mesa (`tempo_replay_ms`) e
processa as linhas DA GRAVAÇÃO em ordem; o estado exposto é sempre o do
ponto já processado (progresso, relógio, quadro e fita até ali). Pausa
congela o relógio; "passo" processa exatamente UM evento e pausa de novo;
velocidades 1×/5×/10×/50×/100×. Nenhum dado é inventado: preço, quantidade,
agressor, horários e ids vêm da fita.

- Agressor OFICIAL pela marca `m` da Binance: `true` = agressor vendeu,
  `false` = agressor comprou, ausente = **desconhecido** (entra no volume,
  fica fora do saldo). Nunca inferido por preço/cor.
- Saldo acumulado: compra − venda em satoshi, pré-computado pela ordem da
  gravação (função pura dos negócios até o ponto).
- Relógio comum = recepção local registrada na gravação; idade e estado
  vêm do mesmo `ReplaySessao` do replay (incluindo livro cruzado nunca
  válido e defasagem por silêncio).
- Unidades exatas: preço em milionésimos de USDT, quantidade em satoshi.

## Testes

- `scripts/binance_mesa_testes.py` — **10/10** na rodada 2 (portão
  (truncada, metadados
  vazios, falha declarada, pasta inexistente), pontos da gravação x cálculo
  independente em Python (melhores ofertas, spread, uid e saldo na linha do
  snapshot COM ponte e em pontos adiante), determinismo headless (duas
  execuções idênticas), lado desconhecido fora do saldo, saldo assinado
  151902Z (final −5,50232 BTC), saldo sintético (positivo/zero/negativo/troca
  de sinal/1 sat/reenvio exato/desconhecido), ausência de dado futuro antes
  do 1º negócio, campos inválidos/divergência bloqueando, e métricas
  (VWAP/velas/volume por preço) x cálculo independente em 151902Z e em
  sessão sintética com silêncio/limite/reenvio.
- Testes unitários Rust do `wt-mesa`: **15/15** (formato com sinal sem
  truncar, passo = 1 evento com horários iguais, pausa congela relógio,
  retomada sem pulo, teto do relógio no fim da fita, troca de sessão falha
  limpa estado, duplicata fora do saldo, campo inválido bloqueia).
- Sessões de teste são cópias em `data/binance/mesa-testes/` (originais
  preservadas). O modo headless `wt-mesa verificar --pasta P --pontos
  "l1,l2"` existe para os testes e para conferência sem GUI.
- Regressões do marco: `cargo test --locked --offline -p wt-core` 59 lib +
  9 integração; suíte do livro 31/31; negócios 16/16.

### Rodada corretiva 1 (revisão do PIT sobre 05b8c2b)

- **Saldo assinado**: o total e o saldo por linha saem com sinal
  (`i128`, nada de `saturating_sub` que zerava negativos); formato até 8
  casas decimais sem zeros à direita — 1 sat aparece como 0.00000001, não
  como zero. Reenvio EXATO (t, p, q, m) entra na fita mas não soma saldo
  (mesma regra da verificação de negócios). Tela e JSON conferidos contra
  cálculo independente: 151902Z final −5,50232 BTC (2,17555 − 7,67787).
- **Sem dado futuro**: contagem zero não consulta o negócio 1 (o
  `saturating_sub(1)` antigo vazava o primeiro negócio antes de qualquer
  negócio ser processado — achado do PIT, corrigido no JSON e no headless).
- **Validação numérica**: `t`, `p`, `q` e `received_local_ms` inválidos ou
  ausentes num negócio bloqueiam a sessão (motivo por linha); fim
  incoerente, contagens divergentes e falha declarada seguem bloqueando.
- **Troca de sessão**: falha na carga (pasta errada/ilegível) LIMPA o
  estado; a mesa nunca continua exibindo cotação de sessão antiga.
- **Relógio**: passo avança exatamente UM evento mesmo com horários
  iguais e não avança o relógio; pausa congela; retomada não pula;
  silêncio avança pelo pacing; no fim o relógio tem teto (maior horário da
  fita). `--velocidade N` e `--parar-em-linha L` no CLI; o seletor da UI
  espelha a velocidade efetiva.
- **Evidência visual só da janela** (sem área de trabalho privada):
  `mesa-151902Z-intermediario.png` (1500/3006, 49,9%, PAUSADO, saldo
  −3,10437 BTC / 969 negócios == headless −310437000 sats) e
  `mesa-151902Z-final.png` (3006/3006, 100%, fim, saldo −5,50232 BTC /
  2027 negócios, idade 54 ms fim_coleta). Capturas via
  `captura_mesa.ps1` (recorte pelo retângulo da janela). Capturas de tela
  cheia antigas removidas. `pontos-151902Z.json` regenerado com
  `saldo_liquido_sats`.
- Limitação observada: a vazão da thread de feed depende da carga da
  máquina (capturas de evidência usam 100× e pausa automática para serem
  determinísticas).

### Rodada corretiva 2 (revisão do PIT sobre 7153d0f): métricas e legibilidade

- **Métricas no replay offline**: velas temporais OHLCV + saldo por
  intervalo (período 1 s), VWAP da sessão e volume negociado por preço
  (top 10 ticks de 0,01 USDT), em painéis da própria mesa. Só negócios
  JÁ PROCESSADOS, cada um uma vez (reenvio exato fora); ordens do livro
  não entram nas métricas; lado desconhecido entra no volume e no VWAP,
  fora do saldo.
- Cada painel indica **período** (1 s), **fonte de horário** (recepção
  local) e **vela parcial** (marcação "parcial" em âmbar até o bucket
  fechar no relógio virtual).
- **Legibilidade**: topo do livro destacado (melhor compra/venda em fundo
  mais forte); fita rola até o negócio mais recente (e para quando o
  usuário sobe a fita para inspecionar).
- **Referência de tempo explícita** dos indicadores: `relogio_ref` no
  estado e chip "ref" na UI (em andamento / pausado no último evento /
  fim_coleta); passo e pausa não antecipam evento (teste unitário).
- **Testes**: `binance_mesa_testes.py` **10/10** (novos: métricas da
  151902Z nos pontos 177/1500/3006 contra cálculo independente — VWAP
  num/den exatos, todas as velas, volume por preço; métricas sintéticas:
  silêncio sem bucket, limite de bucket 2999 ms, reenvio e desconhecido);
  unitários wt-mesa **15/15** (OHLCV/VWAP/volume por preço, pausa/passo
  estáveis); regressões wt-core 59 lib + 9 integração, livro 31/31,
  negócios 16/16.
- **Evidência**: capturas da área cliente com os painéis
  (`mesa-151902Z-intermediario.png`: 1500/3006 PAUSADO, −3,10437 BTC/969;
  `mesa-151902Z-final.png`: 3006/3006 fim, −5,50232 BTC/2027, VWAP
  48084,46 USDT — valor reconciliado na rodada 3; a grafia 48085,40
  antiga era leitura equivocada da captura). Conferidas antes de entregar.

### Rodada corretiva 3 (revisão parcial do PIT sobre 0b83ac2)

- **Conflito de ID bloqueia**: mesmo `t` com preço/quantidade/lado
  normalizados diferentes NÃO são dois negócios: a sessão conflante
  bloqueia com motivo e número de linha, na janela e no verificador sem
  janela, antes de exibir dados. Reenvio equivalente (conteúdo
  normalizado igual) conta uma vez. Testes cobrem divergência de preço,
  quantidade e lado; o oráculo Python (`conflitos_na_fita`) detecta o
  mesmo conflito e não o repete.
- **`fim_coleta` na fita x meta x eventos**: hora do fim coerente com
  `fim_coleta_ms` da meta e nunca anterior ao último evento processado
  (presença e posição já eram verificadas).
- **Instante unificado**: relógio exibido, idades, velas e verificação
  sem janela usam o instante do último evento processado (monótono);
  o relógio do agendador (`tempo_replay_ms`) ficou interno ao pacing e
  não aparece. Pausa automática, passo entre segundos, retomada,
  silêncio e fim não fecham vela antecipadamente nem mostram tempo
  anterior ao evento; `parcial` comparado nos testes e na janela em
  velocidades distintas (capturas 100× com pausa automática).
- **VWAP reconciliado**: numerador/denominador e regra de exibição
  (truncar `num//den` ao tick de 0,01) conferidos com cálculo
  independente nos pontos 177/1500/3006 da 151902Z (48076,95 /
  48077,42 / 48084,46 USDT); evidência JSON nova com métricas:
  `mesa-evidencia/pontos-151902Z-com-metricas.json` (a antiga
  `pontos-151902Z.json` preservada).
- **Janela**: motivos como texto literal (`textContent`, sem `innerHTML`);
  troca inválida limpa cabeçalho e painéis imediatamente; sequência
  válida→inválida→válida verificada na janela final via handler real do
  botão (`--auto-troca`), capturas `troca-{1-valida,2-invalida,
  3-valida}-r3.png`; títulos da fita visíveis ao rolar (sticky).
- **Testes**: unitários wt-mesa **17/17** (conflito bloqueia com linha,
  reenvio conta uma vez, `fim_coleta` x meta/eventos, instante
  unificado congela velas); mesa **11/11** (conflito bloqueia no
  headless e o oráculo detecta; `parcial` e `vwap_micros` conferidos por
  ponto); regressões wt-core 11 blocos ok, livro 31/31, negócios 16/16.
- **Velocidades reais**: a vazão da thread de feed depende da carga da
  máquina; 10× já correu mais lento que o nominal sob carga (evidência
  intermediária antiga parou em 904/3006). Evidências usam 100× com
  pausa automática em linha fixa, que é determinística.

### Evidência r4 (ressalva do PIT sobre a r3)

- **Ressalva registrada**: os arquivos `troca-1-valida-r3.png` e
  `troca-2-invalida-r3.png` saíram IDÊNTICOS (SHA256 iguais, ambos
  bloqueados) por atrasos fixos entre passos; originais preservados,
  substituídos pela r4.
- **r4 com confirmação de estado visível**: a sequência `--auto-troca`
  só avança quando o estado visível confirma cada etapa (bloqueio com
  motivos; recuperação até 3006/3006), com marca visível na barra de
  aviso. Capturas `troca-{1-valida,2-invalida,3-valida}-r4.png` com
  SHA256 distintos e pontos reconhecíveis: 1500/3006 PAUSADO
  (−3,10437 BTC/969, vela parcial) → bloqueio sem dados (motivo de
  conflito como texto, cabeçalho "—") → 3006/3006 fim (−5,50232
  BTC/2027). `mesa_retomar` limpa o ponto de parada de abertura,
  para a recuperação não pausar de novo em 1500.
- **Sobreposição corrigida**: títulos da fita formam bloco contínuo e
  opaco (h2 sticky + cabeçalho sticky), sem linhas recortadas atrás.
- **Mesmo ponto em 10× e 100×**: `pausado-1500-10x-r4.png` e
  `pausado-1500-100x-r4.png` (ambos 1500/3006 PAUSADO, mesmo instante
  15:19:57.934 e mesmo saldo); a vazão real depende da carga da
  máquina e não é prometida como velocidade efetiva.

### Marco visual (gráficos reais) — sobre 289861d

- **Gráficos integrados à mesa desktop offline** (SVG inline, sem
  biblioteca nova, referência visual `Mesa-WR.html` sem dados dela):
  candles 1 s com preço/tempo legíveis e VWAP cumulativo **até cada
  instante** (série `(hora, micros)` por negócio contado; o ponto final
  nunca aparece em pontos anteriores); volume e saldo por intervalo;
  perfil de volume em barras alinhadas ao preço (comprado|vendido),
  com bandas de 0,01 agregadas quando há muitos níveis.
- **Alternância tabelas/gráficos** na barra de controles; detalhes
  tabulares permanecem acessíveis (tabela fatia últimas 12 velas e top
  10 por volume). Livro com melhores ofertas destacados e fita legível
  mantidos nas duas visões.
- **Tamanhos diferentes**: janela estreita (≤1100 px) empilha e rola o
  main com controles fixos — nada cortado (captura 980×720).
- **Motor único**: mesmos dados processados das tabelas; `--visao
  graficos` abre já na visão de gráficos para evidência; período 1 s,
  vela parcial em âmbar, pausa/passo/retomada/fim/troca inalterados.
- **Verificações**: `vwap_serie` conferida contra cálculo independente
  em 177/1500/3006 (comprimento = negócios contados; último ponto =
  VWAP do instante — sem futuro); unitários **18/18** (série cumulativa
  sem reenvio); mesa **11/11**; regressões wt-core 11 blocos, livro
  31/31, negócios 16/16.
- **Evidência**: `mesa-evidencia/graficos-final-r5.png` (1520×940, fim,
  candles+VWAP+volume/saldo+perfil) e `graficos-1500-r5.png` (980×720,
  1500 PAUSADO, controles intactos); `pontos-151902Z-com-metricas.json`
  regenerado com a série.

## Rodada corretiva visual (r6)

- **Contrato da janela corrigido**: `renderVolLiq` usava `vol_sats`, que o
  `estado_json` não enviava nas velas (só strings `*_btc`) — daí o NaN.
  Agora as velas trazem `vol_sats`/`vol_buy_sats`/`vol_sell_sats` numéricos
  para os gráficos; as tabelas seguem com as strings btc.
- **Zero não vira barra**: saldo 0 do intervalo não desenha barra; sem
  dados, o painel mostra estado claro (“sem volume/velas processadas”).
- **Largura temporal real**: candles e barras dimensionados pelo durador
  do eixo (`periodo_ms`); lacunas de tempo ficam vazias.
- **Perfil com faixas de largura monetária constante** (0,05 USDT =
  5 ticks de 0,01): posição pelo preço (lacunas de preço preservadas),
  rótulo da faixa e unidade identificados, e soma de volume/lados
  conferida em tela antes de desenhar (divergência = estado de erro).
- **Sessão longa**: a série VWAP decima in-place (mantém forma e
  extremos) acima de 8192 pontos; o acumulado da sessão vive em
  `vwap_num/vwap_den` e nunca se perde; estado envia janela de 900
  velas (gráfico de tempo legível). Teste com 8500 negócios: série com
  teto, decimação gradual, acumulado exato.
- **Faixa cortada acima da fita**: removida (sem padding-top na seção;
  o título fixo não deixa linha espiar atrás).
- **Janela estreita**: trilha auto de `main` colapsava a 0 quando as
  outras trilhas consumiam a altura (linha dos gráficos com 2 px);
  `min-height` forçado na linha, `main` rolável e a UI leva os gráficos
  para a visão ao abrir em janela estreita. Controles fixos no topo.
- **Verificações**: unit **19/19** (contrato numérico + sessão longa);
  mesa **11/11**; regressões wt-core 11 blocos, livro 31/31,
  negócios 16/16.
- **Evidência r6** (área cliente, sem sobrescrever r5): 
  `graficos-final-r6.png` (1520×940, fim, candles+VWAP+volume/saldo
  com barras reais e perfil parcial rolável), `graficos-estreito-graficos-r6.png`
  (980×720 rolado até os três gráficos, controles intactos, estado
  válido 3006/3006 −5,50232 BTC).

## Primeiro marco de leitura pública ao vivo

- **Modo explícito**: `wt-mesa --ao-vivo [--duracao S] [--pasta-ao-vivo DIR]`.
  Sem a flag, a mesa segue **somente replay** (padrão). A captura pública
  usa o procedimento oficial já auditado
  (`scripts/binance_livro_capture.py`: snapshot REST + stream, ponte de
  update IDs, ressinc com snapshot novo); a mesa faz tail da fita gravada
  com o MESMO motor (`AcumuladorNegocios` + `ReplaySessao`), sem lógica
  paralela, sem credencial, sem ordem, sem sinal, sem conta.
- **Janela**: chip de modo “AO VIVO — dados públicos”, origem/símbolo da
  sessão viva, botão “parar ao vivo”, velocidade 1× (tempo real), idade
  REAL (relógio de parede − último evento processado) e aviso não
  bloqueante “sem eventos há X s”. Falha do processo de captura bloqueia
  (nada exibido como atual); livro inválido/desatualizado continua sendo
  mostrado como tal (estado/idade do motor). Estados vazios claros
  (“sem velas processadas ainda” etc.).
- **Reconciliação vivo × replay nos mesmos eventos**: `wt-mesa vivo
  --pasta DIR` (caminho ao vivo, headless) vs `wt-mesa verificar --pasta
  DIR` (caminho replay). Captura pública de ~90 s
  (`data/binance/ao-vivo-1797111125639`): 3680 linhas e 2801 negócios nos
  dois caminhos; VWAP final 47908752158 micros (47.908,75 USDT) idêntico;
  estado válido. Captura anterior de ~75 s idêntica (1507/789, 47876134084).
- **Testes controlados** (`scripts/binance_ao_vivo_testes.py`, conexões
  falsas, sem rede): queda + lacuna de U + ressinc com snapshot novo;
  silêncio final sinalizado em `captura.json`; reconciliação controlada
  vivo × replay campo a campo (uid, ofertas, negócio, contagens, saldo,
  VWAP, motivos); leitura incremental com linha escrita em pedaços,
  linha inválida e truncamento; trades sem atualização de profundidade
  (livro não renova; defasado por idade real); conflito após estado válido
  e recuperação (estado nunca “valido” por cima do conflito). **6/6**.
  Unit **22/22**; regressões wt-core 11 blocos, livro 31/31,
  negócios 16/16, mesa 11/11.
- **Evidência** (área cliente): `mesa-evidencia/ao-vivo-janela-r6.png`
  (abertura, estado claro) e `ao-vivo-janela2-r6.png` (livro válido ao
  vivo, idade real 1,3 s). **Retificação**: a leitura anterior “−1,34827
  BTC/2419 negócios” estava incorreta; conferido contra a linha, a
  captura mostra **−1,36027 BTC em 2419 negócios** na linha 3015 de
  3098 processadas (idêntico nos dois caminhos; `vivo` e `verificar` no
  ponto 3015).
- **O que foi real, o que foi simulado**: real = as capturas públicas
  (Binance, dados públicos) e os números reconciliados; simulado =
  queda/lacuna/silêncio/pedaços/truncamento/conflito dos testes
  controlados (conexões falsas), nunca contra a Binance.

## Rodada corretiva de integridade ao vivo (r7)

- **Idades separadas por fonte**: `idade_recepcao_ms` (profundidade =
  última atualização de livro EFETIVAMENTE aplicada),
  `ultimos_negocios_ms` (último negócio) e `idade_bolsa_ms` (qualquer
  evento recebido, ou indisponível). Trade/auditoria não renovam o
  livro. Estado reavaliado em tempo real mesmo sem próxima linha.
- **Estados inequívocos**: `valido`, `defasado (…)`, `ressincronizando
  (…)` do motor + prefixos da mesa `parada_manual (…INCOMPLETA…)`,
  `falha_de_leitura`, `erro_integridade`, `pausado — …`, fim normal;
  nada parecer atual em nenhum deles. `bloqueado`/`motivos` reais mesmo
  com sessão existente.
- **Parar/fechar seguros**: botão e gancho CLI `--parar-ao-vivo-apos`
  matam o capturador e ESPERAM, preservam a fita e indicam INCOMPLETA
  sem `fim_coleta`; fechar a janela faz o mesmo (evento de close).
  Iniciar/parar/reiniciar pela UI; carregar replay recusado com ao vivo
  ativo (comando e janela).
- **Cursor único do tail**: offset = EOF da leitura anterior; linha
  parcial em pedaços, linha inválida contada e amostrada, truncamento
  reinicia e é contado, arquivo indisponível sinalizado — sem duplicar
  nem descartar linha silenciosamente. Sem ritmo artificial de replay no
  ao vivo; atraso e fila registrados na execução real.
- **Relatório comparável**: `scripts/binance_ao_vivo_relatorio.py` grava
  JSON+MD em `data/binance/mesa-evidencia/relatorio-ao-vivo-replay-…`
  com linha, uid, melhores ofertas, negócio, contagens, saldo, VWAP,
  motivos, idade real vs relógio e fila nos mesmos pontos; igualdade
  campo a campo entre os caminhos (pasta pública 3680 linhas).
- **Evidência r7**: `vivo-valido-r7.png`, `vivo-estreito-r7.png`
  (rótulos legíveis, títulos sem corte), `vivo-parada-manual-r7.png`
  (parada manual INCOMPLETA + “reiniciar ao vivo”).
- Testes: unit 22/22; ao vivo 6/6; regressões completas.

## Rodada corretiva (r8): isolamento de modos, idades reais e
## observação durante a coleta — sobre 49ffdc9

- **Modos isolados nos dois sentidos**: `limpar_estado` (zera acúmulo,
  replay, métricas e bloqueios) só roda ao CRIAR uma sessão nova; carregar
  replay (`mesa_carregar` / `cmd_carregar`) passa a limpar `st.vivo`, então
  replay→vivo→parar→replay→vivo não reaproveita estado anterior. A fita
  gravada nunca é apagada.
- **Ciclo da captura explícito** (`aguardando`, `ativo`, `pausado`,
  `encerrado`, `interrompido`, `falha`), distinto do badge de estado:
  - `encerrado` só com saída de sucesso E `fim_coleta` confirmado (o script
    grava `captura.json` logo após fechar o socket: espera-se ~2 s com
    reconfirmação antes de declarar falha);
  - fila vazia NÃO é fim (o rodapé vivo mostra `· fila N · ciclo X`);
  - falha de início visível mesmo sem sessão (spawn falho empurra bloqueio);
  - truncamento ou linha corrompida: empurra bloqueio com amostra e REINICIA
    a sessão viva (nada de "estado íntegro" sem prova; segmentos não se
    misturam).
- **Idades pela recepção real**: a idade de profundidade/negócio/bolsa sai do
  instante de recepção da linha (campo `hora`), não do relógio de
  processamento; lote atrasado entregue agora NÃO rejuvenesce o livro;
  eventos de auditoria não renovam cotações. Teste unit
  `idades_pela_recepcao_lote_atrasado`.
- **Observação DURANTE a coleta**: a instância que alimenta a janela grava
  `<pasta>/observacoes.jsonl` (relógio de parede, linha, uid, fila, ciclo,
  origem, instantes, ofertas, negócio, contagens, saldo, VWAP, estado,
  bloqueios) enquanto o ciclo é aguardando/ativo/pausado. `--durante` do
  relatório compara essas observações com o replay nas MESMAS linhas
  registradas (presentes, ordenadas, correspondentes): pasta
  `ao-vivo-1797116367056`, 744 linhas idênticas.
- **Comparações endurecidas**: `comparar_pontos` exige pontos presentes,
  ordenados e correspondentes e compara também `instante_ms` e `bloqueios`;
  negatives (listas vazias, ausentes, desalinhadas) rejeitados.
- **Transições da janela (ganchos de CLI, NÃO cliques)**: o mesmo código dos
  botões roda via `--gancho-iniciar-vivo/--gancho-parar-vivo/--gancho-carregar`
  (ocorrências repetidas em ordem de tempo). Evidências: `r8-replay.png`,
  `r8-ativo.png`, `r8-interrompido.png`, `r8-replay-pos-vivo.png`,
  `r8-reiniciado.png`.
- **Relatório de 22:14:15 é RETROSPECTIVO** (9 pontos, pós-coleta; a fita
  havia terminado 40 min antes): preservado como está e rotulado como tal no
  script (`tipo: retrospectivo`); o relatório novo usa `--durante`.
- Testes: unit 23/23; ao vivo 7/7 (inclui negativos da comparação e não
  mistura de segmentos); regressões completas (wt-core 59, livro 31/31,
  negócios 16/16, mesa 11/11).

## Rodada r9: encerramento persistente e relatório durante validado —
## sobre 263e482

- **Encerramento persistente** (`2095cfd`): ciclo terminal
  (encerrado/falha/interrompido) não é sobrescrito por leituras seguintes
  sem linha nova; fim efetivo exige `fim_coleta` na fita **e** metadados;
  fila drenada ≠ fim em todo o estado e na tela (`relogio_ref` vem do
  ciclo no ao vivo; `fila_drenada` explícito); rótulos distinguem relógio de
  recepção local e hora de bolsa; espera da captura nova sem dados da
  sessão passada (UI limpa cabeçalho/painéis com sessão null). Teste unit
  `encerrado_e_falha_persistem_sem_linha_nova` (5 leituras após sucesso e
  após falha). Evidência: `r9-aguardando.png`, `r9-ativo.png`,
  `r9-encerrado.png`, `r9-encerrado-2.png` (ref
  `encerrado_normal_fim_confirmado` estável em duas leituras).
- **Observador e relatório durante** : transições de ciclo gravam mesmo sem
  linha nova; ciclo terminal só registra a transição (sem série periódica
  após o fim — as 5 observações posteriores da captura 6367056 não se
  repetem). `--durante` validado na captura nova
  `ao-vivo-1797117761538` (713 linhas): ordem original do arquivo (repetição
  na mesma linha legítima; recuo só com sinalização de integridade), ciclos
  conhecidos, recepção nunca antes do instante observado, fila ≥ 0, terminal
  só no fim, replay nos pontos presentes/ordenados/correspondentes e
  igualdade campo a campo. Série completa entra UMA vez no JSON; o MD leva
  o resumo (transições, recuos, divergências).
- Capturas anteriores preservadas (`relatorio-durante-*` de 5684151,
  6229930, 6367056 e as pastas ao-vivo originais).
- Testes: unit 24/24; ao vivo 7/7; regressões completas.

## Primeiro Footprint descritivo no replay — sobre 9a28bb2

- **Motor**: `Footprint` acumulado no `Metricas.registrar` (mesmo bucket de
  1 s do candle, pela recepção local do negócio): volume **executado** por
  preço em sats, lado compra/venda pela marca `m` oficial, **desconhecido
  separado** (entra no volume e no VWAP, fora do saldo), saldo com sinal por
  célula. Sem ordens em repouso (só negócios), sem duplicidade (reenvio
  equivalente conta uma vez) e sem futuro (sequencial).
- **Tela**: terceira visão “footprint” (botão e `--visao footprint`):
  grade preço × velas (compra verde / venda vermelha / `?` cinza para o
  desconhecido), rolagem horizontal, totais da sessão e período explícitos
  no título, e **detalhe por célula** (clique mostra sats exatos de compra,
  venda, desconhecido e saldo da célula, vela e preço).
- **Reconciliação independente**: `scripts/binance_footprint_check.py`
  recompute o footprint em Python puro a partir da fita (agressor pela
  marca, tick 0,01, satoshi exatos, bucket pela recepção, dedupe por `t`)
  e compara com o motor por **preço, vela e sessão**: sessões gravada
  `livro-20261212T151902Z` (2027 negócios; compra 2,17555 BTC − venda
  7,67787 BTC = −5,50232 BTC, fecha com o saldo conhecido) e pública
  `ao-vivo-1797117761538` (2464 negócios): idênticos.
  **Unidades (registro corrigido):** 217555000 sats = 2,17555 BTC e
  767787000 sats = 7,67787 BTC (1 BTC = 100000000 sats; dividir por 1e8,
  não por 1e7).
- **Pausa/retomada e troca de sessão**: teste unit
  `footprint_executado_pausa_retomada_troca_sessao` (pausa no meio não
  duplica nem perde; carregar outra pasta zera o footprint, nada da sessão
  passada persiste).
- Evidência: `r9-footprint.png` (área cliente da janela). Testes: unit 25/25;
  regressões wt-core 59, livro 31/31, negócios 16/16, mesa 11/11, ao vivo
  7/7.

## Rodada r10 — encerramento/reporte estabilizados e footprint legível — sobre d0e3d21

- **Pacote 1 (encerramento e relatório)**:
  - `verificar --pontos` mantém o formato COMPLETO padrão (bloco
    `metricas` com vwap num/den, velas OHLC/volume, vol_preco e série);
    a saída compacta fica só no relatório `--durante` (campos comparados
    por ponto + UMA série): o JSON da sessão 1797117761538 caiu de
    ~78 MB para ~1 MB.
  - `vivo_observar` grava idades por fonte (`idade_prof_ms`,
    `idade_neg_ms`, `idade_bolsa_ms`) pela recepção real da linha.
  - Validador de observações com fases separadas por `wall_ms` e
    metadados: DURANTE (antes de `fim_coleta_ms`), FECHAMENTO (entre o
    fim e o primeiro ciclo terminal) e PÓS. Ordem/uid checam em
    durante+fechamento; o PÓS compara com o último ponto EFETIVO da fita
    (repetição legítima; linha nova sem sinal é divergência). Na sessão
    1797117761538 a linha 3113 chega no fechamento e se repete no
    terminal: aceita. Negativos na suíte
    (`caso_validar_observacoes_negativos`): terminal ausente/antecipado,
    ordem quebrada sem sinal, instante após wall e linha nova pós-fim.
  - Estado terminal: painel final só depois da última leitura + dreno da
    fila pendente (inclusive pausado); sem alerta velho nem cotação obsoleta;
    `vivo_terminal` presente também sem sessão; controles
    (carregar/reiniciar) atualizados em falha/espera/bloqueio. Teste unit
    `reentrada_pos_terminal_e_dreno_da_fila_final` (falha sem sessão drena
    a fila; terminal persiste; carregar sessão nova limpa o estado vivo).
- **Pacote 2 (footprint)**:
  - CSS fora do `@media` estreito: largura toda (`grid-column: 1/-1`),
    cabeçalho e coluna de preço fixos na rolagem (sticky), seleção com
    contorno (não só cor), C/V/? rotulados sem depender de cor, Δ com
    sinal e sats exatos (1 sat = 0,00000001 BTC) no detalhe.
  - Sem truncamento silencioso: `rows_lim 0` no estado da janela e na UI;
    cobertura explícita no título (“N preços × 12 velas, sem truncamento”)
    e janela (últimas 12 velas de 1 s) distinguível dos totais da sessão.
    Teste unit `footprint_sem_truncamento_pausa_parcial_reenvio` valida
    72 níveis pelo preço (90000.80 desconhecido/saldo zero; 90000.70
    vendedor; 90000.00 comprador com reenvio contado uma vez), pausa que
    suspende mesmo, parcial sem futuro e estado da janela sem corte.
  - Limpeza: bloqueio/espera trocam grade, detalhe, seleção e gráficos;
    seleção estável entre atualizações (`foot_sel` reaplicada no render).
  - **Método do detalhe**: listener de clique em `#foot-grid` chama o
    handler nomeado `mostrarDetalheCelula(preco, ini)`; sem Computer Use
    nesta rodada não há clique de ponteiro em janela nativa, então o
    gancho CLI `--gancho-foot-det S,preco,ini` aciona o MESMO handler via
    eval da janela (identificado no código e na evidência). A janela
    mostra as últimas 12 velas de 1 s: célula fora da janela não aparece.
  - Evidências (área cliente): `r10-foot-detalhe.png` (larga: título com
    sessão+janela+ cobertura, detalhe C/V/?/Δ, célula selecionada),
    `r10-foot-estreito.png` (1000 px: seção com altura própria — antes a
    trilha auto do grid colapsava a 0) e `r10-encerrado.png` (terminal:
    botão “reiniciar ao vivo”, controles de replay liberados, sem alerta
    velho). Testes: unit 27/27; mesa 11/11; ao vivo 8/8; livro 31/31;
    negativos 16/16.

## Seletor de períodos 1 s / 5 s / 15 s / 1 min — sobre 4a3ec6c (r11)

- **Motor**: agregado pelo período exibido (candles OHLCV, volume, saldo
  por intervalo e footprint) fundindo os buckets de 1 s pela ordem de
  recepção (o = primeiro, c = último, h/l extremos, volumes somados).
  Sem futuro e sem duplicidade: mesma acumulação dos executados. VWAP
  acumulado e totais da sessão NÃO mudam com o período; troca preserva
  relógio, pausa e posição.
- **Janela**: seletor “período” (1 s/5 s/15 s/1 min) espelhado pela CLI
  `--periodo`; na troca, seleção e detalhe são limpos (a célula pode não
  existir no novo agregado); título traz período, lacunas de tempo e
  parcial; barra da toolbar quebra em linha (corte do botão footprint em
  984 px corrigido); sufixo “ms” redundante após HH:MM:SS removido do
  detalhe.
- **Verificação independente**: `scripts/binance_periodo_check.py`
  recomputa o agregado em Python puro e compara bucket a bucket (OHLC,
  saldo, totais do footprint) nos 4 períodos da sessão de referência:
  82/21/7/2 velas conferidas, idênticas.
- **Testes**: unit 29/29, incluindo
  `periodo_agrega_limites_silencio_reenvio_troca` (fronteira a 5000 ms,
  silêncio 10–20 s vira lacuna, reenvio exato contado uma vez, troca de
  período preserva VWAP/totais/posição, parcial na última vela, troca em
  pausa e retomada sem duplicar nem avançar o agregado).
- **Evidências**: `r11-periodo-5s-largo.png` e
  `r11-periodo-5s-estreito.png` (estados comparáveis; toolbar estreita
  com todos os controles acessíveis).

## Revisão das provas da r10 — sobre b8a4caf (r11)

- **Fim normal e falha separados, com comandos reais**: teste
  `reentrada_fim_normal_e_falha_comandos_reais` prova (a) filho sai com 0 e
  captura completa → ciclo `encerrado`, sem botão parar intermediário
  (`parado` nunca toca), e reentrada pelo comando REAL de carregar sessão
  (vivo limpo, replay do zero); (b) filho sai com código ≠ 0 → ciclo
  `falha`, fila drenada, e reentrada pelo comando real também vale.
- **Captura do fim normal** em coleta pública curta nova
  (`ao-vivo-1797156075901`): `r11-encerrado-normal.png` mostra
  `final_captura (valido; … fim confirmado na fita e nos metadados; fila
  drenada não é fim)`, botão “reiniciar ao vivo”, controles de replay
  liberados, idades “sem evidência (fim_coleta)” e sem aviso velho de
  desconexão/defasado (o livro fica congelado como no último evento).
- **Relatório durante**: nome por revisão (`-r11`), sem sobrescrever
  evidências; contagens corrigidas para a sessão 1797117761538: 713
  observações durante, 712 linhas distintas durante + 1 nova no fechamento
  (3113) = 713 distintas no total, 1 observação pós-terminal; repetições e
  terminal com campos invariantes comparados (uid, contados, saldos, vwap,
  bloqueios) — repetição não esconde estado alternativo; idades por fonte
  presentes nos registros novos e **ausentes** na fita antiga (sinalizado
  no relatório).
- **Cópia original do relatório de 78 MB**: NÃO existe — o arquivo foi
  sobrescrito na rodada r10 (regerado no mesmo caminho) e `data/` não é
  versionado. A partir de r11 cada revisão usa nome próprio.
- **Testes**: unit 29/29; mesa 11/11; ao vivo 8/8; livro 31/31; negativos
  16/16; período 4/4 (verificador independente).

## Rodada r12 — escala temporal do período exibido e footprint com vela aberta (sobre bb780f2)

- **Divergência visual corrigida**: `estado_json` enviava
  `metricas.periodo_ms` do acumulador de 1 s enquanto as velas eram do
  período exibido; agora o bloco manda o período exibido. Gráficos de
  candles e volume/saldo usam a mesma escala temporal do período: largura
  REAL das velas (centro em ini+período/2, limite direito em ini+período),
  lacunas de tempo vazias, primeira/última barra no lugar, VWAP até o
  último negócio processado; títulos das seções, aria-labels e legenda
  dinâmicos (1 s/5 s/15 s/60 s). Sem sinalizar período futuro como
  executado: o eixo direito para no limite do último vela processada.
- **Footprint**: cada vela traz `parcial` e o bloco traz `aberta_ms`
  (qual vela está aberta); o título nomeia a vela aberta e o cabeçalho da
  coluna parcial fica âmbar com ◐. A seleção (`foot_sel`) sobrevive às
  atualizações COM o detalhe recomputado (valores novos); se a célula sai
  da grade (troca de período/sessão), a seleção e o detalhe se limpam;
  `carregarPasta` limpa seleção/detalhe na troca; seleção nova centraliza
  a célula sem brigar com o scroll do usuário.
- **Verificador independente completo**
  (`scripts/binance_periodo_check.py`): células POR PREÇO E POR VELA nos
  4 períodos (não só totais), parcial/aberta conferidos, e fase
  `pausa-passos` (pausa intermediária em 500 linhas, troca de período
  pelo comando, retomada e troca para 60 s) comparando o estado gravado
  com o recomputado em Python no mesmo ponto.
- **Testes**: unit 29/29; verificador 4/4 períodos + pausa/retomada;
  footprint idêntico; mesa 11/11; ao vivo 8/8; livro 31/31; negativos 16/16.
- **Evidências** (área cliente, estados comparáveis): `r12-1min-largo.png`,
  `r12-1min-estreito.png`, `r12-5s-graficos.png`, `r12-15s-graficos.png`,
  `r12-foot-aberta-estreito.png` (seleção via handler real, célula
  centralizada).
- **Limitações**: a grade do footprint mantém 12 velas por janela (o
  verificador confere o corte); o scroll horizontal da grade é manual
  (zoom/deslocamento vêm na etapa seguinte); sem Computer Use, seleção é
  via handler real (gancho CLI), nunca declarada como clique de ponteiro.

## Limitações desta fatia

- Leitura ao vivo é EXPLÍCITA (--ao-vivo) e limitada à fita gravada pelo
  procedimento oficial de captura; não há histórico nem outras origens.
- Gráficos são SVG inline (sem biblioteca): sem zoom/pan; perfil usa
  bandas quando há muitos ticks de 0,01. O footprint existente é
  DESCRITIVO (executado por preço × vela de 1 s): ainda não é footprint
  de ordens em repouso nem tem drill-down por nível. A prévia
  `Mesa-WR.html` segue como referência visual com dados fictícios
  (nada de dados dela nesta fatia).
- Sem sinal de compra/venda nesta fatia (fora de escopo, por decisão).
- A janela usa o WebView2 do sistema; o build não altera a instalação
  existente (app NSIS preservado).
- Relatório de processamento da mesa não inclui latência de rede (não há
  rede nesta fatia).
- Janela estreita: o footprint precisa de `min-height` próprio porque a
  trilha auto do grid de `main` colapsa quando as trilhas fixas consomem
  a altura; resolvido, mas a rolagem da seção ainda depende do container.

## Etapa 2 (r12) — zoom e deslocamento horizontal sincronizados (sobre 32bc8e6)

- **Janela de recorte compartilhada** entre candles e volume/saldo: os
  dois painéis mapeiam a MESMA janela [t0, t1] (sincronia por construção).
  Controles: botões − / + (zoom no centro), arrasto horizontal, roda do
  mouse (zoom no instante sob o cursor) e botão “voltar ao mais recente”.
- **Limites**: o limite direito para no ponto processado (última vela +
  período; nada de futuro executado), o esquerdo na primeira vela; janela
  mínima de uma vela; recorte colado dentro do intervalo.
- **Atualizações não tiram o usuário do trecho histórico**: com recorte
  definido e fora do fim, o estado novo não reposiciona; “voltar ao mais
  recente” volta a acompanhar. O chip da toolbar mostra sempre o recorte
  (horários, nº de velas, seguindo o fim ou histórico).
- **Vela sob o cursor**: tooltip com horário/valores (O/H/L/C, vol, n, e
  marca de vela aberta); mesmo handler do mousemove,
  chamado pelo gancho com instante fixo em evidência.
- **Motor intacto**: zoom/pan/toOLTIP são só vista (JS puro); relógio,
  pausa, acumulados e fila não mudam — unit 29/29 sem alteração.
- **Automação ≠ clique**: gancho `--gancho-zoom S,acao` (zoomin/zoomout/
  pan-esq/pan-dir/fim/tooltip:INI) chama as MESMAS funções nomedadas dos
  botões; sem Computer Use não há clique de ponteiro em janela nativa.
- **Evidências**: `r12-zoom-historico.png` (recorte 15:19:32–15:19:59,
  5 velas, tooltip de vela aberta) e `r12-zoom-fim.png` (janela completa,
  21 velas, seguindo o fim).
- **Limitações**: roda/arrasto dependem de eventos do mouse na janela
  nativa (verificados pelo mesmo handler nomedado via gancho); o footprint
  não tem zoom (grade horizontal com scroll manual).

## Marco r14 — critérios de aceite (definidos ANTES da implementação)

Sobre `ff3afa4` (r13). Duas etapas funcionais, mesmas regras (sem futuro,
sem duplicidade, sem sinal, somente leitura pública).

### Etapa 1 — navegação temporal na leitura pública ao vivo

- **C1 intervalo estável**: com recorte explícito (zoom/arrasto), chegarem
  negócios novos NÃO move o recorte `[t0, t1]`; o chip mostra os mesmos
  horários antes e depois das atualizações.
- **C2 dica só na vela visível**: a dica aparece apenas para vela que
  intersecta o recorte (mesmo critério único `interseca`); em cada
  atualização ela some se a vela sair do recorte.
- **C3 retorno ao acompanhamento**: “voltar ao mais recente” volta a
  seguir o fim (chip “seguindo o fim”) sem perda nem duplicação: progresso
  e saldo continuam avançando normalmente.
- **C4 recorte não atravessa segmento**: troca de sessão (carregar, iniciar
  ao vivo, reinício por truncamento) zera recorte e seleção do footprint
  (`carga_seq` no estado; a UI compara e reinicia).
- **C5 motor intacto**: navegar não altera totais, VWAP nem ingestão
  (conferência independente); o limite direito para no ponto processado
  (sem período futuro executado).

### Etapa 2 — grade Footprint sincronizada com o recorte dos gráficos

- **C6 mesmo recorte**: a grade exibe exatamente as velas que intersectam
  o recorte dos gráficos no replay E no ao vivo, com o MESMO critério
  (`ini < t1 && ini+período > t0`, bordas incluídas).
- **C7 vela aberta**: a vela aberta (parcial ◐ âmbar) continua marcada;
  fora do recorte o título diz que está fora (não some sem aviso).
- **C8 troca de período**: trocar período reagrega grade e gráficos com o
  MESMO recorte; totais da sessão e VWAP não mudam.
- **C9 janela estreita**: nada cortado em janela estreita (seção em largura
  toda, grade rolável na horizontal).
- **C10 cobertura explícita**: totais da sessão sempre explícitos; a
  janela exibida é explícita — seguindo o fim, janela padrão de leitura
  (últimas 12 velas, rotulada); com recorte explícito, o recorte exato.
  Sem truncamento silencioso.

### Plano de verificação

- **Determinístico (sem internet)**: unitários Rust (`carga_seq`, recorte
  por interseção, compatibilidade da janela padrão de 12 velas);
  suítes existentes (wt-mesa, mesa, ao vivo, período, footprint).
- **Captura pública real (separada)**: coleta nova com navegação por
  eventos sintéticos nos MESMOS listeners dos botões (roda, arrasto,
  movimento, botões nomeados) — estabilidade do recorte enquanto chegam
  negócios, dica na vela visível, retorno ao fim; reconciliação headless
  `vivo` × `verificar` × cálculo Python após a navegação.

## Resultados da r14 — navegação temporal ao vivo e footprint
## sincronizado com o recorte (sobre ff3afa4)

- **Etapa 1 (C1–C5)**: a navegação temporal (zoom/arrasto/roda/tooltip) já
  vivia nos gráficos desde a r12; nesta rodada foi verificada na leitura
  pública ao vivo e corrigidos dois defeitos reais:
  - **Recorte não atravessa segmento (C4)**: `carga_seq` no estado avança
    em toda sessão nova (carregar, iniciar ao vivo, reinício por
    truncamento); a UI compara e reinicia recorte/seleção. Unit
    `carga_seq_incrementa_em_troca_e_reinicio` + evidência da troca
    (`r14-replay-troca-sessao.png`: sessão 145129Z, chip “seguindo o
    fim”).
  - **Navegação sobre painel oculto (achado da rodada)**: com a visão
    footprint, os gráficos ficam `display:none` e o rect é zero: o
    arrasto sintético (e qualquer evento de ponteiro) calculava ms
    infinito/NaN e contaminava a vista; o IPC então recebia `null` e o
    estado parava de atualizar. Corrigido: eventos com rect zero são
    ignorados nos listeners e `clampView` sanitiza vista não finita
    (volta a acompanhar o fim). Sem isso, troca de período com recorte
    deixava a grade presa ao período antigo.
  - **IPC inteiro**: recorte viaja arredondado (`Math.round`): arrasto
    produz ms fracionados e Tauri exige i64.
- **Etapa 2 (C6–C10)**: `mesa_estado` aceita `recorte [t0, t1]`; com ele,
  o bloco footprint traz EXATAMENTE as velas que intersectam o recorte
  (critério único `ini < t1 && ini+período > t0`, bordas incluídas, o
  mesmo `interseca` dos gráficos), dentro da mesma janela de 900 velas
  dos candles. Sem recorte, a janela padrão de leitura (últimas 12
  velas) permanece e está rotulada no título. `aberta_ms` passou a ser
  computada sobre TODAS as velas da sessão: com recorte que exclui a
  vela aberta, o título diz “(fora do recorte)” (C7), nunca some sem
  aviso. Unit `footprint_estado_recorte_interseccao_bordas` (bordas
  coladas excluem; totais da sessão inalterados; recorte fora de tudo =
  grade vazia com totais; compatibilidade da janela padrão).
- **Verificação independente (C5)**: navegar não altera motor nem
  ingestão. Replay: saldo no ponto pausado 1500/3006 conferido contra
  cálculo Python (−3,10437 BTC / 969 negócios, igual na captura).
  Ao vivo (captura pública `ao-vivo-1797176010081`, 150 s, 9338
  negócios, sem quedas): `vivo` × `verificar` idênticos campo a campo em
  6 pontos (1…10825); footprint e agregado por período idênticos ao
  cálculo Python nos 4 períodos; observações DURANTE × replay idênticas
  nas 1807 linhas.
- **Validador corrigido (achado)**: o checador `--durante` sinalizava
  “uid do livro regressivo” nesta captura; o campo conferido era o id do
  último evento (`uid`), que recua legitimamente na decisão de ponte (o
  id do snapshot antecede os updates aplicados depois dele) e mistura ids
  de negócio com ids de atualização. O campo certo é o do livro
  (`ultimo_update_id`), agora conferido; livro permaneceu íntegro
  (ponte ok, 14 eventos superados descartados, 6 aplicados).
- **Testes**: unit **31/31** (2 novos); mesa **11/11**; ao vivo **8/8**;
  período **4/4** + pausa-passos; footprint idêntico nas duas sessões
  (gravada e pública nova); negativos **16/16**; wt-core 59 lib +
  9 integração; `--durante` 1807 linhas.
- **Evidências** (`data/binance/mesa-evidencia/`):
  - `r14-replay-recorte-1.png` (recorte histórico 15:19:31–15:19:43 ·
    11 velas, tooltip na vela visível, 1500/3006 PAUSADO,
    −3,10437 BTC/969 == cálculo independente);
  - `r14-replay-foot-recorte2.png` (grade = recorte dos gráficos,
    11 velas, cobertura explícita, vela aberta “fora do recorte”);
  - `r14-replay-foot-padrao.png` (janela padrão rotulada, 41 velas no
    recorte completo);
  - `r14-replay-foot-per5s-recorte.png` e
    `r14-replay-foot-per1s-recorte2.png` (C8: período 5 s e volta a 1 s
    com o MESMO recorte; totais da sessão inalterados);
  - `r14-replay-foot-estreito.png` (C9: 1000×720, seção em largura
    toda, grade rolável, controles intactos);
  - `r14-replay-troca-sessao.png` (C4: troca de sessão reinicia recorte);
  - ao vivo: `r14-vivo-recorte-1.png` e `r14-vivo-recorte-2.png`
    (mesmo recorte 15:33:52–15:34:03 · 12 velas com 986→1189 negócios
    chegando — C1), `r14-vivo-tooltip.png` (C2),
    `r14-vivo-foot-recorte.png` (C6 ao vivo, 128 preços × 12 velas),
    `r14-vivo-fim.png` (C3: “seguindo o fim”, 74 velas),
    `r14-vivo-foot-padrao.png`, `r14-vivo-encerrado.png` (ciclo
    encerrado com navegação feita durante a coleta);
  - reconciliação: `relatorio-ao-vivo-replay-ao-vivo-1797176010081.*`
    e `relatorio-durante-ao-vivo-1797176010081-r11.*`.
- **Determinístico × real**: as capturas de replay usam eventos
  sintéticos nos MESMOS listeners dos botões (roda/arrasto/movimento/
  botões nomeados; sem Computer Use não há ponteiro nativo em janela);
  a captura ao vivo é leitura pública real da Binance (sem credencial,
  sem conta, sem sinal, sem ordem).
- **Limitações**: sem Computer Use, clique/arrasto de ponteiro em
  janela nativa não foi executado (ganchos percorrem os mesmos
  listeners); o recorte não sobrevive a troca de sessão/reinício (por
  projeto, C4); janela de 900 velas limita o recorte histórico em
  sessões longas (explícito no chip); relatório `--durante` mantém o
  sufixo de nome da geração r11 (pasta por captura é única).

## r15 — footprint de ordens em repouso e drill-down por nível

Ramo `feat/mesa-repouso` (base `14a57d7`, r14). Duas etapas:

### Etapa 1 — motor, estado e drill-down

- **Registro por vela de 1 s** (`registrar_repouso`): cada linha
  `snapshot`/`depth` que EFETIVAMENTE aplica atualização (mudança de
  update id, mesmo gancho das idades de profundidade) grava o estado do
  livro no bucket da recepção local: por preço, (compra sats, venda sats),
  top `REPOUSO_NIVEIS` = 60 níveis por lado, só com livro válido. Dentro
  do bucket a última aplicação vence (estado ao fim da vela); velas sem
  atualização ficam AUSENTES — nunca se inventa estado. Negócios não
  tocam o repouso (só negócios contam no footprint executado).
- **Fusão por período sem soma** (`repouso_periodo`): cada bucket de
  exibição traz o ÚLTIMO estado registrado dentro dele; ordem em repouso
  persiste entre velas e somar contaria a mesma ordem várias vezes.
- **Bloco `repouso` no estado/relatório**: mesma regra de recorte/janela
  do footprint (critério único de interseção da UI); `verificar` emite
  `repouso` (período de verificação) e `repouso_1s`, mais `repouso_atual`
  por ponto (última vela registrada até o instante, sem futuro).
- **Drill-down por nível** (comando Tauri `repouso_nivel`): série
  `[ini_ms, bid_sats, ask_sats]` do preço nas velas já processadas
  (décima além de 900 pontos, regra do VWAP) + quantidade atual no livro
  + estado do livro.
- **Unitários novos (35/35)**: `repouso_ultimo_estado_aplicado_por_vela`
  (diff substitui nível, resto persiste; negócios fora),
  `repouso_periodo_ultimo_estado_nao_soma_e_recorte` (último vence, não
  soma; recorte pelo critério único),
  `repouso_drilldown_por_nivel_so_processado` (sem futuro; série por
  vela; atual independente da janela), `repouso_zera_em_troca_de_sessao`.

### Etapa 2 — UI e verificação independente

- **Visão “repouso”** na mesa: DOM atual (escada do motor, clique em
  qualquer nível abre o drill-down) + grade por vela (repouso C/V por
  preço; cabeçalho traz as_of e uid de cada vela; parcial marcada). Mesma
  rotina de polling do footprint, sem caminho paralelo.
- **Verificador independente** `scripts/binance_repouso_check.py`: gera o
  repouso ESPERADO pela simulação `decimal.Decimal` de
  `binance_livro_check` (mesmo procedimento oficial) e exige do `verificar`
  a mesma grade nos dois blocos (velas, as_of, update_id, níveis, somas,
  linhas por preço). Sessão de referência 151902Z: 97 velas 1 s idênticas
  campo a campo; `verificacao-repouso.json` na pasta da gravação.
- **Evidências**: `data/binance/mesa-evidencia/r15-verificar-151902Z.json`.
- **Suítes**: unit 35/35; mesa 11/11; ao vivo 8/8; negativos 16/16;
  período 4/4 + pausa-passos; footprint idêntico ao independente; wt-core
  59 lib + 9 integração.

### Limitações registradas

- Top 60 níveis por lado no repouso (limite explícito no bloco/UI); fora
  dele o repouso não é exibido nem somado.
- Sem Computer Use nesta rodada: visão “repouso” não capturada em tela
  (CLI/headless cobrem o mesmo estado; a UI usa os mesmos dados do IPC).
- Recorte dos gráficos não se aplica à visão repouso (janela padrão de
  leitura); o bloco `repouso` do estado aceita recorte para uso futuro.

## Próximo passo

Captura de tela da visão repouso quando Computer Use estiver disponível e
revisão do PIT sobre a r15. Depois: agregação incremental medida sob carga
(memória/latência/vazão) antes do uso contínuo.
