# Agente de IA no simulador (r61)

A IA local (pelo MCP) pode pedir ordens ao **simulador** da mesa. Ela nunca
fala com corretora: o único destino é o `SimBroker` dentro da própria mesa,
o mesmo das **Ordens simuladas** (`docs/ORDENS-SIMULADAS.md`).

O painel fica em **Ferramentas › Agente de IA (simulado)**.

## Os dois modos

| Modo | O que acontece com um pedido de ordem |
|---|---|
| **aprovação na tela** (padrão) | vira proposta na boleta simulada, marcada **IA**, e espera você aprovar ou recusar |
| **sozinho com limites** | se passar em todos os limites, vai direto ao simulador; se não passar, é recusado com o motivo |

- A mesa sempre abre em **aprovação na tela**.
- O modo só liga pela tela, com uma confirmação. Não existe ferramenta do MCP
  para ligar o modo nem para mudar os limites: o agente não mexe nos próprios
  limites.
- **Parada geral** desliga o modo, cancela as ordens simuladas abertas e
  recusa as propostas do agente que ainda esperavam aprovação.

## Limites (só na tela)

- tamanho máximo por ordem e posição máxima (contando as ordens abertas como
  se executassem);
- perda máxima do dia, na moeda de cotação do ativo. O dia vira à meia-noite
  de Brasília. Ao atingir, o modo desliga e só volta quando você ligar de novo
  (e só liga se a perda do dia estiver abaixo do limite);
- ordens por período (ex.: 5 ordens em 60 s);
- horário permitido (hora de Brasília pelo relógio do mercado; aceita janela
  que passa da meia-noite);
- ativos permitidos (1 a 20).

Ordem de conferência no modo sozinho: dados, livro válido, ativo, horário,
perda do dia, tamanho e posição, e por último o ritmo de ordens.

## O que desliga o modo sozinho

- parada geral;
- perda máxima do dia;
- queda de dados: leitura ao vivo parada ou mais de 15 s sem eventos, ou fim
  da gravação no replay;
- troca de sessão ou de ativo, e voltar no tempo (as ordens simuladas
  recomeçam).

O motivo aparece no painel (*desligou: …*).

## Pedidos do agente

O MCP grava cada pedido numa fila da sessão (`<sessão>/agente-pedidos.jsonl`)
e a mesa responde em `<sessão>/agente-ordens.json`. A mesa só lê os pedidos
que chegaram depois de abrir a sessão. Um pedido é recusado quando:

- não traz o motivo (`reason`), ou o motivo passa de 1000 caracteres;
- os dados de apoio (`data`) passam de 4000 caracteres;
- tem mais de 30 s na fila;
- é para outro ativo que não o da sessão;
- repete um id já visto.

Ações:

- `order` — compra ou venda a mercado, limite ou stop.
- `cancel` — só cancela ordens que o próprio agente pediu.
- `flatten` — zera a posição; sempre permitido (só reduz). No modo sozinho
  vai direto; no modo aprovação vira proposta.

## Registro

Cada pedido aparece no painel com hora, id, ação, lado, quantidade, preço,
decisão (e o estado da proposta ou a ordem gerada) e o motivo do agente.
Passe o mouse sobre o motivo para ver os dados que o agente mandou. Os
recusados ficam esmaecidos. A mesa guarda os 500 últimos da sessão.

## Binance e B3

Funciona igual no replay e na leitura pública ao vivo da Binance. Campos de
corretora vazios na Binance não bloqueiam nada. Conta real continua fora:
quando houver o conector da ProfitDLL, enviar a uma conta real vai exigir
outra decisão sua e outro caminho, separado deste.
