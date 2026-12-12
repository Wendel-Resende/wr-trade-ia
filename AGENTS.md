# WR Trade IA | Orientação de projeto

O Local é responsável pela engenharia, pelo código e pelos testes. PIT define prioridades com o usuário, acompanha marcos e revisa evidências. Trabalhar em português do Brasil e concentrar a implementação no modelo local para preservar as cotas pagas. Manter o papel de assistente geral do Local fora deste projeto.

## Ao iniciar uma entrega

- Conferir o diretório, a versão, o ramo, os remotos e as mudanças locais. Preservar o trabalho em curso. Trabalhar em ramo próprio a partir da base verificada. No computador do usuário, manter fontes de trabalho, builds, temporários, amostras e downloads em D:. Não copiar modelos e manter pelo menos 32.768 tokens nos testes de agentes.
- Consultar a nota de inspeção de plataformas no WR Brain e ler apenas os documentos ligados à etapa. Começar por [Motor de fluxo](docs/MOTOR-FLUXO.md). Registrar data, origem, decisão, testes, limitações e próximo passo ao concluir um marco. Não publicar a memória privada.
- Definir a pergunta do operador, os dados necessários, as falhas previsíveis e o teste que demonstrará valor. Investigar a documentação vigente do provedor, a WR Trade Pro X e uma referência aberta pertinente. Descrever a evidência e conferir a licença antes de incorporar código. Usar o Tryd e o Profit como referências funcionais. Não assumir equivalência ou arquitetura interna sem evidência.
- Fazer uma entrega pequena e utilizável. Corrigir regressões antes de ampliar escopo. Não usar uma demo estática como evidência de integração.

## Direção de produto

1. **Dados e replay.** Começar com BTC/USDT à vista, somente dados públicos da Binance. Conferir os canais de negócios individuais e profundidade na [documentação oficial](https://developers.binance.com/docs/binance-spot-api-docs/web-socket-streams). Não exigir credenciais para dados públicos. Validar gravação e reprodução antes de iniciar a visualização ao vivo.
2. **Livro e fita.** Integrar o livro a partir de fotografia inicial e atualizações sequenciais. Descartar estado inválido e ressincronizar ao perder uma atualização. Comparar os totais por nível. Separar intenções no livro de negócios executados.
3. **Mesa.** Mostrar preço e fluxo juntos, fita, saldo por intervalo e acumulado, volume por preço, velas temporais e VWAP. Usar a densidade do Fincept como referência, com design próprio, boa legibilidade e origem, idade e unidade visíveis. Começar pelo fluxo básico e deixar Renko para depois.
4. **Validação.** Medir com a mesma fita se a agressão se intensifica, se há deslocamento ou divergência. Só então abordar hipóteses de absorção, mapas de liquidez e pesquisa. Não apresentar movimento passado como previsão ou recomendação.
5. **B3.** Integrar um provedor autorizado em etapa própria. Validar calendário, vencimento, escalas, leilões, correções, participantes e regras do provedor contra dados sincronizados. Resultados de cripto não validam WIN ou WDO.

## Critérios técnicos

- Preservar o núcleo determinístico em Rust, a pesquisa independente em Python e a interface Tauri. Propor decisões técnicas com alternativas e evidência. O provedor fica fora do cálculo. Usar a mesma lógica no replay e na leitura ao vivo.
- Documentar instrumento, fonte, sessão, unidade de quantidade, escala de preço, horário do evento e de recebimento, identificação e sequência. Manter precisão inteira ou decimal exata. Conferir limites de conversão e estouro. Não chamar uma fração de BTC de contrato. Não preencher dados ausentes com valores inventados.
- Distinguir negócios individuais de agrupados. Conferir o papel do agressor com casos conhecidos nas duas direções. Não inferir pelo candle. Lado desconhecido entra no volume e fica fora do saldo. Não confundir mesmo horário e preço com duplicata. Não ocultar perda renumerando eventos. Verificar o que cada sequência garante e separar falhas do transporte de baixa atividade.
- Validar inicialização, falhas de conexão, dados antigos, dupla contagem, mensagens fora de ordem, lacunas, relógios, dados malformados e restauração. Exibir motivo de leitura suspensa. Não misturar simulado e real, sessões ou ativos.
- Medir consumo de memória, limite de filas, latência e vazão com carga descrita. Não bloquear a ingestão para desenhar a interface. Não descartar negócios silenciosamente. Usar testes determinísticos sem dependência da internet e testes públicos de integração separados.

## Conclusão e segurança

- Comparar os totais da fita, do perfil, das janelas e do acumulado com cálculo independente, com mesma unidade, filtros e fronteiras de tempo. Repetir o replay e comparar resultados. Conferir também o fluxo visível quando houver interface.
- Isolar leitura, simulação e execução. Não conectar contas, enviar ordens, modificar travas, liberar operações ou contratar serviços durante o desenvolvimento. Não confundir envio com preenchimento. Antes de qualquer futura habilitação, revisar multiplicadores, quantidade, reconciliação e controles de risco com o usuário.
- Antes de versionar, revisar o diff e selecionar arquivos explicitamente. Não incluir segredos, dados de conta, capturas privadas, gravações de mercado, modelos, executáveis ou saídas de build. Não fazer push forçado. Publicar apenas no escopo autorizado.
- Relatar objetivo, alterações, comandos de verificação, resultados, limitações, ramo e revisão. Encaminhar ao PIT um resumo por marco, sem transcrever logs extensos. Escalar somente bloqueios concretos ou decisões de produto.
