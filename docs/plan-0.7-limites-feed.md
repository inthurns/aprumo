# aprumo — 0.7: limites de uso, feed, tempo real e efêmeros

**Objetivo:**
- tetos de uso escritos e iguais para todos os caminhos (pessoa, agente, token);
- um feed por raiz para o app acompanhar o que mudou;
- tempo real e sinais efêmeros ("digitando...");
- exportação dos dados de um titular.

**Desenho:** §7 (rate limit agregado), §10 (feed, efêmeros), §12 (rate limit em erros), B1 (fila justa, LISTEN), B2 (reconexão limpa caches).

**Pré-requisito:** 0.6 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `f<N>-<nome>`.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Um mecanismo de limite só
- **Tabela:** `aprumo.usage (root, subject, bucket, window_start, count)`, com `subject` = pessoa (agentes e tokens dela somam na pessoa, §7) ou a própria raiz.
- **Contagem:** por upsert na mesma transação do que é contado; quando não há transação de escrita (leitura), numa transação curta própria.
- **Janela:** de hora cheia (como o aggregate da 0.2, que passa a usar este mecanismo, sem mudar o teto dele).
- **Buckets e tetos padrão:** em constantes nomeadas e sobrescrevíveis para **baixo** no `base.toml`. Sobrescrever para cima é recusado na partida; quem quer mais muda a constante, por PR.

| bucket | por pessoa/hora | por raiz/hora |
|---|---|---|
| `write` (Operations) | 3_000 | 100_000 |
| `read` (GET e listas) | 20_000 | 1_000_000 |
| `lookup` (blind index, 0.6) | 300 | 10_000 |
| `aggregate` | 60 (0.2) | 2_000 |
| `confirmation` | 60 (0.4) | — |
| `deliver_external` | 200 | 20_000 |
| `error` (404, 409 e 403 recebidos) | 1_000 | — |
| `ephemeral` | 3_600 | — |
| `agent_run` (0.9) | 120 por agente | — |

- **Ordem de status (G8):** 429 vem depois de 401, 403 e 400, e antes de 422.
- **Corpo:** `{"error": "rate_limited", "bucket": "<nome>"}`, com `Retry-After` até o fim da janela. O bucket é revelado (o cliente sabe o que fez), mas a contagem não.
- **Bucket `error`:** quem passa do teto de erros recebe 429 em **todas** as requisições até o fim da janela. Isso corta a varredura por 404/409 (§12).
- **Auditoria:** o primeiro 429 de cada bucket por janela grava o Event `aprumo.rate_limited`.

### D2. Feed
- **Rota:** `GET /r/{raiz}/feed?after=<cursor>`, com páginas de até 200 itens.
- **Item:**
  ```json
  {"seq": "123", "kind": "Order.created", "object": {"type": "order", "id": "..."}, "at": "..."}
  ```
  - Só a referência, nunca valores. O app lê o Object pelo GET, com a autorização normal.
- **Filtro na entrega (§10):** o item só aparece se quem lê tem `reference` no Object no momento da leitura.
  - Object apagado (0.6) aparece como `{"kind": "erased"}` só para quem tinha `reference` (guardado no tombstone o conjunto mínimo necessário: o tipo e o pai).
  - Shredding aparece como `subject.shredded` só para quem lê o titular.
- **Cursor:** AEAD como o da 0.2, com o domínio `aprumo/feed/v1`, preso a raiz e principal, guardando o último seq.
  - TTL de `FEED_CURSOR_TTL = 7d`.
  - Cursor velho: 410 com `{"error": "cursor_expired"}`, e o app relê o estado.
- **Ordem:** por seq. Os seqs pulados por filtro não aparecem, e o cursor avança mesmo assim (não revela quantos foram pulados: a página tem tamanho fixo de varredura `FEED_SCAN = 1000` linhas, e pode voltar vazia com cursor novo).
- **Canais (§10):** o `define_feed! { orders, kinds: [Order.created, Order.closed] }` restringe os kinds, na rota `/r/{raiz}/feed/{canal}`. O feed geral lista todos.

### D3. Tempo real
- **Rota:** `GET /r/{raiz}/feed/stream` por Server-Sent Events, com o mesmo filtro, o mesmo item e o mesmo cursor (`Last-Event-ID`).
- **Origem:** um canal único `LISTEN aprumo_events`, com payload `(root, seq)`; o servidor filtra por raiz (B1: LISTEN direto, sem segredo no payload).
- **Na reconexão do LISTEN:** limpa os caches (B2) e reenvia a partir do último seq entregue a cada stream.
- **Tetos:**
  - `MAX_STREAMS_PER_PERSON = 5`;
  - `MAX_STREAMS_PER_PROCESS = 10_000`;
  - cada stream reautoriza a cada `STREAM_REAUTH = 60s` (token vencido ou principal revogado fecha o stream).
- **WebSocket:** não entra (SSE basta para leitura; escrita continua por POST).

### D4. Efêmeros
- **Declaração:**
  ```rust
  define_ephemeral! { typing on Ticket, payload: { active: Bool }, group: ticket_chat }
  ```
- **Envio:** a rota `POST /r/{raiz}/ephemeral/{tipo}/{id}/{nome}`, autorizada pela action `<tipo>.emit`.
  - O payload aceita só enum, booleano, número ou ref, e o emissor precisa de `reference` em cada ref.
- **Fora da cadeia:** sem Event, sem outbox, e não serve de gatilho.
- **Entrega:** pelo stream (D3) a quem tem `read` no Object, com o tipo `ephemeral`.
- **Rate limit:** bucket `ephemeral`.
- **Texto livre** no payload: não compila.

### D5. Exportação do titular (direito de acesso)
- **`subject.export`:** `sensitive`, `role_admin` ou o próprio titular com step-up.
- **O que gera:** um Run que monta um JSON com:
  - os Objects em que ele é titular de algum `Personal` (decifrados);
  - os Objects que ele criou;
  - os Events em que é ator (sem valores de terceiros).
- **Entrega:** o resultado fica disponível por 24h em `GET /r/{raiz}/exports/{id}`, só para quem pediu, como JSON comprimido no próprio banco. Blob chega na 0.8, e então a exportação passa a usar Blob.
- **Operation marcada `export`** do app: acima de `MAX_EXPORT_ROWS = 10_000` linhas, vira `sensitive` (§4).

---

## Marcos

### F1 — Limites
**Entrega:**
- D1; o aggregate da 0.2 migra para o mecanismo comum, com o teste antigo intacto.

**Testes de ataque:**
- Agente e token da mesma pessoa somam.
- Passar do bucket `error` bloqueia tudo até a janela virar.
- O 429 não revela a contagem.
- `base.toml` tentando subir teto: a partida falha.

### F2 — Feed
**Entrega:**
- D2.

**Testes de ataque:**
- Item de Object sem `reference` nunca aparece.
- Página com muitos itens filtrados não revela quantos (tamanho fixo de varredura).
- Cursor de A usado por B: 400 genérico.
- Cursor vencido: 410.
- Item nunca contém valores.

### F3 — Stream
**Entrega:**
- D3.

**Testes de ataque:**
- Principal revogado tem o stream fechado em até `STREAM_REAUTH`.
- Reconexão do LISTEN não perde item.
- Raiz A nunca recebe item de B (teste com duas raízes e um só LISTEN).

### F4 — Efêmeros
**Entrega:**
- D4, com testes de `reference` em ref e de texto livre que não compila.

### F5 — Exportação
**Entrega:**
- D5, com testes de que a exportação não traz `Personal` de outro titular.

### F6 — Revisão final e preparo da 0.7
Formato do L5. Depois:
- versão 0.7.0;
- parada da tag.

---

## Pendências
- Da 0.3 (D-0110, D-0115): medir a raiz muito disputada que perde a vez em toda volta do worker pelo `lock_timeout` ou pelo prazo da linha (`ROW_LOCK_TIMEOUT`, `ROW_DEADLINE`, `WORK_INDEX_LOCK_TIMEOUT`) e não anda. Hoje cada `55P03`/`57014` na transação de trabalho gasta uma tentativa (o arrendamento já a contou): sob disputa contínua a linha morre em `max_attempts` (`MAX_ATTEMPTS` = 10, `RETRY_BASE` de 10 s dobrando: cerca de 2,8 h) e volta só com `retry_handler`. Decidir se ela ganha uma volta com espera maior, uma tentativa que a disputa não gasta (com um teto próprio, para não virar laço sem fim), ou um aviso ao admin pelo feed (`Report::failed`).
- Da 0.3 (D-0100): teto próprio e retenção para as linhas do outbox que nascem `dead` (o teto de pendentes não as conta; `sweep_outbox` só apaga `done`/`skipped`); o admin as vê pelo feed e decide.
- Da 0.3 (D-0100): recuo do disparo de um `Tick` bloqueado pelo teto de pendentes (a raiz volta à rodada a cada volta enquanto o teto durar).
- Da 0.3 (D-0100): medir a disputa da trava de `work_index` (`FOR UPDATE` a cada arrendamento, D-0068) com Operations concorrentes na mesma raiz, num teste de carga; travar só quando a candidata é `waits = true` se pesar. Não medida no R5.
- Da 0.3 (D-0100): guardar no banco a identidade do conjunto de `Tick`s para pular a revisita das raízes a cada reinício do worker (D-0067).
- Da 0.3 (D-0100): filtro (lidas/não lidas) e contagem na lista da caixa de entrada.
- Da 0.4 (RV2-14, D-0141): cada proposta de confirmação conta também no bucket `write` (hoje só nos tetos próprios da 0.4).
- Da 0.3 (D-0124, RV-35): o read model da base das linhas `dead` do outbox (a RV-35 o chamava `aprumo.dead_handlers`, no grupo `aprumo.ops_view`) e a rota HTTP de `dead_handler_rows`/`retry_handler`. Hoje a leitura é só `Executor::dead_handler_rows(_after)`, com o portão de `role_admin` com step-up (D-0060, D-0099). Decidir no feed quem vê o quê, sem expor o `code` a quem não é admin (oráculo de existência).

---

## Decisões da revisão (rodada 1)

- **RV-1. Sem `base.toml`** (a R18 proíbe a base de ler arquivo de configuração).
  - Os limites vêm de `Limits::builder()...build() -> Result`, sem `Default`, montado no código do app (o `base new` o escreve) e validado na partida.
  - **Baixar** um teto: sempre permitido.
  - **Subir** um teto: só com `.raise(bucket, valor, "motivo")`, até `HARD_MAX_<BUCKET>` (10× o padrão, constante), listado pelo `base check` e sob CODEOWNERS no app.
- **RV-2. A tabela `usage` ganha `subject_kind`** (`person`, `agent`, `connection`, `root`) e `window` (`hour`, `day`). Todos os tetos ficam em constantes.
- **RV-3. Contagem fora da transação do que é contado:** tentativas e erros são gravados numa **transação curta separada**, antes da resposta (o rollback de um 409 não pode apagar a contagem).
  - **Teste:** 1001 Operations com 409 → 429.
- **RV-4. Bucket `error` sem derrubar usuário legítimo:**
  - não contam: o 409 de concorrência repetível, devolvido só quando todos os alvos são legíveis (`409 {"error": "retry"}`), e o 404 repetido do mesmo id na mesma janela;
  - o resto conta como antes.
- **RV-5. Feed:**
  - item de **action ou Operation** exige `read` no Object; `reference` só vê `created`/`erased`;
  - o item **não** expõe `seq` (`seq` é global e revelaria o volume de outras raízes); o cursor é opaco.
  - **Teste:** duas raízes, e nenhuma diferença observável.
- **RV-6. Efêmeros:**
  - a action é `<tipo>.<nome>.emit` (um grupo por action);
  - a rota é `/r/{raiz}/ephemeral/{tipo}/{id}/{nome}`;
  - o §10 do desenho é atualizado (R30).
- **RV-7. Exportação:**
  - filtra cada Object e atributo pela leitura **atual** de quem pede, e o titular recebe os próprios `personal`;
  - a pedida por admin é **entregue ao titular** (caixa de entrada), nunca ao admin;
  - o arquivo é cifrado com a DEK do titular, apagado em 24 h e incluído no inventário do shredding.
- **RV-8. Marcador de exportação:** `export: max(N)` na Operation. Acima de `MAX_EXPORT_ROWS`, o compilador exige `sensitive: true`. Em runtime, nada muda de categoria.
- **RV-9. Prefixos reservados novos:** `feed`, `ephemeral`, `exports`, com caso no trybuild.

## Decisões da revisão (rodada 2)

- **RV-10. Exportação pedida por admin:** é filtrada pela leitura **do titular** mais os `personal` dele. A leitura do admin não entra.
- **RV-11. Isenções do bloqueio por `error`:**
  - as rotas de revogação (delegação, agente, sessão), `grant.renounce`, `team.leave` e step-up nunca recebem o 429 do bucket `error`;
  - os erros de agente contam num bucket `agent_error` do agente, não da pessoa.
- **RV-12. Stream:** cada item entregue confere a lista de revogação e o epoch do principal; `STREAM_REAUTH = 5s` (B2).
