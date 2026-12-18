# aprumo — 0.3: reações (handlers, triggers, proveniência)

**Objetivo:** um app reage a Events sem código fora do aprumo. Exemplos: notificar quem foi mencionado, escalar uma aprovação parada há dois dias úteis, fechar um pedido quando todos os itens chegarem. Tudo com a mesma autorização das Operations, e com a origem de cada valor rastreada.

**Desenho:** §4 (`triggers`, Operation aninhada), §5 (handlers, proveniência, `Tainted`), §5.1 (`deliver`), B1 (workers, fila por raiz).

**Fora da 0.3:**
- confirmação humana para agentes (0.4) e agentes executados pela base (0.9);
- `call` e `deliver` externo por e-mail (0.8);
- rate limit geral (0.7).

Vale o `docs/autonomia.md` inteiro. O prefixo de branch é `r<N>-<nome>`.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Eventos que um handler escuta
`on:` aceita só os kinds que o executor já grava (M4b), conferidos na compilação contra o `catalog!`:
- `<Tipo>.created`;
- `<Tipo>.<action>`;
- `<Link>.created`;
- `<Link>.removed`;
- `<tipo>.<op>` (o Event da Operation);
- `Tick(<cron>)` (agendado).

Kind inexistente não compila.

### D2. Outbox na mesma transação, worker fora dela
- A tabela `aprumo.outbox` tem as colunas `(root, id, event_seq, handler, due_at, attempts, state, last_error_code)`:
  - RLS e FK composta `(root, ...)`;
  - `state` vale `pending`, `running`, `done` ou `dead`.
- O executor grava uma linha por handler cujo `on` casa com algum Event da Operation, **na mesma transação**, com `due_at = statement_timestamp() + after`.
- O worker roda em transações de uma raiz só (`SET LOCAL app.root`, B1):
  - pega lotes com `FOR UPDATE SKIP LOCKED`;
  - roda o handler;
  - marca `done`.
- Cada transação do worker dura no máximo 5 s (B1).
- Handler longo não existe: o `do` só chama `op!`, `deliver` e, a partir da 0.8, `call`.

### D3. Entrega pelo menos uma vez, efeito uma vez só
- Cada `op!` disparado por um handler usa uma `Idempotency-Key` determinística: `aprumo/handler/v1 ‖ raiz ‖ event_seq ‖ handler ‖ índice do op! no do`.
- Se o worker cair e repetir, a Operation devolve a resposta guardada e não executa de novo (§11).
- `deliver` (D9) tem a mesma chave.

### D4. Tentativas, falhas e justiça entre raízes
- Falha **transitória** (timeout, serialização, 5xx de infraestrutura) é tentada de novo com espera exponencial: `RETRY_BASE = 10s`, dobrando, até `MAX_ATTEMPTS = 10`. Depois disso a linha vira `dead`.
- Falha **definitiva** (recusa de autorização, invariante, 409) vira `dead` na hora.
- Toda linha `dead` grava um Event `aprumo.handler.dead` com o handler, o `event_seq` e o código do erro, sem valores.
- O escalonamento é justo: round-robin por raiz, no máximo `MAX_BATCH_PER_ROOT = 50` linhas por raiz por volta.
- O atraso por raiz (o `due_at` mais antigo ainda `pending`) é exposto como métrica.

### D5. `after` e `Tick`
- **`after`:**
  - `after: 30m` usa o parser de duração comum (teto `MAX_AFTER = 365d`);
  - `after: 2 business_days(br)` usa um calendário declarado:
    ```rust
    define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }
    ```
    - O arquivo traz uma data `AAAA-MM-DD` por linha e entra por `include_str!` na compilação.
    - `tz` é obrigatório.
    - A conta pula fim de semana e feriado, e o horário vence à mesma hora local.
- **`Tick(<cron>)`:**
  - o cron usa 5 campos em UTC e é validado na compilação;
  - a tabela `aprumo.schedules (root, handler, next_at)` guarda o próximo disparo, e o worker cria a linha no outbox e avança o `next_at` na mesma transação;
  - disparos perdidos (worker parado) geram **um** disparo, não N;
  - intervalo mínimo: `MIN_TICK = 1m`.

### D6. O disparo relê e reautoriza
- O handler recebe só a referência do Event (raiz, seq, kind e ids dos Objects).
- Tudo o que ele precisa ler entra por `uses`, como numa Operation, e é lido **no momento do disparo**, com a autoridade do handler.
- Se o Object não existe mais, ou o handler não pode lê-lo, a linha vira `done`, sem efeito, com Event `aprumo.handler.skipped`.

### D7. `as:` (de quem é a autoridade)
- **`as: causer`:** o handler age como quem causou o Event, com a autoridade dele **no momento do disparo** (cargos, grants e delegação relidos).
  - Se ele perdeu o acesso, o efeito é recusado e a linha vira `dead`.
  - Nunca há step-up, então um `op!` de Operation `sensitive` com `causer` não compila.
  - Se o causer era um agente, vale a interseção da delegação (R4), e o efeito estrutural é recusado até a 0.4, que o transforma em confirmação.
- **`as: system(owner: <cargo>, ops: [<op>, ...])`:**
  - o principal é `System`, com a autoridade dos grupos do cargo `owner`;
  - `ops` é o teto exato: `op!` fora da lista não compila;
  - Operation `sensitive` na lista não compila (§5);
  - Operation estrutural (Link estrutural, `access`) na lista também não compila na 0.3 (R1); a 0.4 reabre isso com confirmação de um membro do cargo (plan-0.4-confirmacao.md, D2).

### D8. `triggers` na Operation
- Uma Operation lista em `triggers: [...]` **exatamente** os handlers cujo `on` casa com algum Event que ela pode gerar, inclusive pelas Operations aninhadas (transitivo, §4).
  - Faltar um handler é erro de compilação, com o nome do que falta.
  - Sobrar um handler também é erro.
- `base fix` reescreve o campo `triggers` no código-fonte, editando só aquela lista com `syn`, para quem acrescentou um handler novo.
- `base check` falha se `triggers` estiver desatualizado.

### D9. `deliver` na 0.3: caixa de entrada interna
- Na 0.3, `deliver(caminho)` entrega na **caixa de entrada da base**. O caminho é o destinatário: uma Person ou um Contact, por Link.
  - Cada entrega é um Object `aprumo.Message`, com `to` (Link para o destinatário), `subject` (o Object de origem, Link `ref`), `kind` (o nome do handler) e `body` (os `fields` declarados no handler).
- O payload é filtrado pela leitura do destinatário: só vão os campos que ele pode ler naquele Object, no momento da entrega. Os que ele não pode ler saem do payload (§5.1).
- A base declara o read model `inbox` (`scope: owner(aprumo.MessageTo)`). Cada pessoa lê só as próprias mensagens, pela rota `GET /r/{raiz}/views/inbox`. Marcar como lida é a Operation da base `message.read`.
- O canal externo (e-mail) chega na 0.8, implementado como mais um destino do mesmo `deliver`.

### D10. `guard!` e `check`
- `guard!(cond)?` no `do` encerra o handler sem efeito quando a condição falha. Não é erro: a linha vira `done`, com Event `aprumo.handler.skipped` e o motivo `guard`.

### D11. Proveniência por atributo
- Cada Object guarda, por atributo, a origem e os autores da última escrita, na coluna `attr_meta jsonb`:
  - formato: `{attr: {"origin": "direct|by_agent|system|imported", "authors": ["<id>", ...]}}`;
  - teto `MAX_AUTHORS = 16`: passou disso, guarda `"authors": "many"`, que conta como não confiável.
- **Regras de autoria (§5):**
  - valor do `input` de uma pessoa: autor é ela;
  - valor copiado de outro Object no `apply`: os autores da fonte;
  - Link estrutural, `access` e `cedar_attr`: sempre confiáveis.
- Os setters gerados aceitam `T` (valor do input, autoria de quem chama) ou `Authored<T>` (valor lido, que carrega os autores).
- `GET` e listas devolvem, ao lado de `attrs`, a chave `provenance` (reservada na 0.2) só para os atributos com origem diferente de `direct` ou com autor diferente de quem escreveu: `{"provenance": {"body": {"origin": "system", "authors": 2}}}`. Só a **contagem** de autores, nunca os ids (os ids poderiam revelar principais).

### D12. `Tainted<T>` e `.trust`
- **Onde vale:** no `do` de handlers (e, na 0.9, nos agentes da base).
- **Quando um valor lido é `Tainted<T>`:** quando algum autor dele não é o causer (em `as: causer`), ou não é confiável para `system`.
- **O que se pode fazer com ele:**
  - comparar em `guard!` e `check`;
  - passar como input comum de `op!`, levando os autores junto;
  - usar como **alvo, destinatário de `deliver` ou chave de busca** só com `.trust("motivo")`. Sem isso, não compila.
- Cada `.trust` é listado pelo `base check`, com arquivo, linha e motivo, e o arquivo da lista (`trust.lock`) fica sob CODEOWNERS. Um `.trust` novo sem entrada no `trust.lock` faz o `base check` falhar.
- No `apply` de uma Operation chamada por humano, os valores lidos não são `Tainted`: o humano decide. Mesmo assim, os autores continuam acompanhando o valor (D11).

---

## Marcos

### R1 — Outbox, worker e `op!`

**Entrega:**
- `define_handler!` com `on` (sem `Tick` ainda), `as`, `do` só com `op!` e `guard!`, e o `catalog! { handlers: [...] }`.
- `triggers` conferido (D8).
- Migração do outbox (D2).
- Worker no módulo `aprumo_postgres::worker` (sem crate novo, RV-11), com binário de exemplo.
- Idempotência (D3), tentativas e `dead` (D4), releitura (D6) e `as` (D7).

**Testes de ataque:**
- Handler `causer` depois de o causer perder o cargo: efeito recusado e `dead`.
- Handler `system` chamando Operation fora de `ops`: não compila.
- Handler `system` com Operation `sensitive` ou estrutural em `ops`: não compila.
- Worker que cai depois de executar e antes de marcar `done`: a repetição não duplica o efeito.
- Outbox da raiz A nunca é processado com `app.root` = B (RLS, teste com o worker forçado).
- Uma raiz com 10 mil pendências não atrasa as outras mais que uma volta (justiça).
- `triggers` faltando ou sobrando: não compila. `base check` com `triggers` desatualizado: falha.

**Pronto quando:** o `examples/sales` (ou o bank) tem um handler `causer` e um `system` rodando ponta a ponta com o worker, e os testes de ataque passam.

### R2 — `after`, calendários e `Tick`

**Entrega:**
- `after` com duração e `business_days`, `define_calendar!` e `Tick(cron)` com `schedules`, tudo pela D5.
- `base explain` mostra o próximo disparo de cada handler agendado.

**Testes:**
- Cálculo de dias úteis com feriado, virada de ano e fuso, contra um modelo puro (proptest).
- Disparos perdidos geram um disparo só.
- `MIN_TICK`: cron mais frequente que isso não compila.
- Envelhecer `due_at` e `next_at` pelo papel dono do banco nos testes (R27).

### R3 — `deliver` interno e caixa de entrada

**Entrega:**
- D9: o tipo `aprumo.Message`, o Link `aprumo.MessageTo`, o read model `inbox` e as Operations `message.read` e `message.archive`.

**Testes de ataque:**
- Payload sem os campos que o destinatário não lê, mesmo que o handler os peça.
- Destinatário de outra raiz: impossível (Link na mesma raiz).
- Pessoa A não lê a caixa de B.
- `deliver` para um destino `Tainted` sem `.trust`: não compila.

### R4 — Proveniência e `Tainted`

**Entrega:**
- D11 e D12: a migração com `attr_meta` (backfill: `origin = direct`, `authors` = o ator do último Event de cada atributo, ou `"many"` se não der para saber).
- Os setters com `Authored<T>`.
- `provenance` nas respostas de leitura.
- `Tainted<T>`, `.trust`, `trust.lock` e `base check`.

**Testes de ataque:**
- Texto de um Contact copiado por uma pessoa para outro Object mantém o Contact como autor.
- Handler `causer` que usa como destinatário um valor escrito por outra pessoa: não compila sem `.trust`.
- `.trust` sem entrada no `trust.lock`: `base check` falha.
- A resposta de leitura nunca revela ids de autores.
- Equivalência (proptest): os autores gravados batem com um modelo puro de cópia entre Objects.

### R5 — Revisão final e preparo da 0.3
Mesmo formato do L5 da leitura:
- quatro revisores, com no máximo 3 rodadas;
- CHANGELOG com a migração da 0.2 (`attr_meta`, `triggers` obrigatório quando houver handler, worker no módulo `aprumo_postgres::worker`, RV-11);
- README com um exemplo de handler;
- versão 0.3.0;
- parada da tag.

**Feito até a parada da tag** (branch `r5-release-0.3`, D-0118 a D-0128): versão 0.3.0, CHANGELOG `## 0.3.0` para quem conhece só a 0.2.0 (passos de atualização em ordem, lista de quebras), README da 0.3 (exemplo de handler, caixa de entrada, passos de operação), exemplo de ponta a ponta com `after`, calendário e `Tick` em `examples/sales`, menores da revisão do PR #35 (cancelamento conferido na partida, cancelamento em curso esperado, `max_attempts:<código>`, reexecução que arquiva, `#[non_exhaustive]`), rustdoc sem referências ao plano. Falta: merge, a tag `v0.3.0` (parada) e a data no CHANGELOG depois da publicação (D-0118). A RV-35 (read model `aprumo.dead_handlers`) foi substituída por `dead_handler_rows` (D-0124); o feed fica no plano 0.7.

---

## Pendências que este plano deixa
- **Revisão R1b, rodada 2 (menores):**
  - ~~`dead_handler_rows` mostra só as 100 mais novas, sem cursor~~ (feito no R5, D-0099): `dead_handler_rows_after` pagina por `(finished_at, id)`; `malformed_row` em `BORN_DEAD`; índice parcial `outbox_dead` (migração 0017).
  - ~~`dead_handler_rows` toma a trava exclusiva só para ler~~ (feito no R5, D-0099): mesmo portão, trava compartilhada (`admin_read`).
  - ~~`STUCK` é global no processo~~ (decidido no R5, D-0099): fica por processo, de propósito (as threads presas são do processo; dois workers num processo as dividem; mais restritivo, R1). Nota no teste e na doc de `MAX_STUCK_RUNS`: o teste roda sozinho no processo sob `cargo nextest`, como a verificação do `CLAUDE.md` manda.
  - Os motivos de `skipped`/`dead` distinguem `target_missing` de `target_unreadable` e `not_found` de `denied` (a RV-3 dizia "um caso só"): hoje só admin vê. O feed da 0.7 nunca expõe o `code` a quem não é admin (oráculo de existência).
  - `aprumo.handler`/`aprumo.cause` ficam em `event_values`, que o shredding pode apagar: decidir se o elo de auditoria sai do que é redigível (0.6, shredding).
- **Teto de desempenho em release** (D-0051; decidido no R5, D-0100): fica para a 1.0 (estabilização), porque um teto mais apertado por teste pede uma linha de base do hardware do CI (o job `perf` tem poucas rodadas, e a D-0051 nasceu de um teste instável no CI); o teto de 1,5 s (R22) segue valendo e as medições locais em release estão na D-0100.
- `call` e `deliver` por e-mail: 0.8.
- Handler `system` com Operation estrutural, que passa a ser via confirmação de um membro do cargo: 0.4 (confirmação, D2).
- Quem lê os Events `aprumo.handler.*` pela API: feed da 0.7.
- ~~**R1b, reconferir cada `Call` no worker**~~ (feito no R1b, D-0052 a D-0056): (revisão do R1a, S1): antes de executar, o worker confere cada `Call` contra `HandlerMeta.calls` (a Operation está lá, no índice certo), `Authority::System.ops`, `sensitive` e estrutural (os metadados do `Runnable`). As macros já recusam o contrário, mas protegem contra erro, não contra quem burla de propósito (desenho §4); o worker é o que roda. Também confere a identidade do `Call.run` (tipo de `self` e nome) contra `calls[index]`: na compilação, a asserção de cada `op!` já recusa um tipo renomeado por `use` dentro do `do` (D-0049), e o worker repete a conferência. Teste: um `HandlerRun` escrito à mão que registra uma Operation fora de `calls`, outra no lugar da de `calls[index]`, `sensitive` ou estrutural fica `dead`, sem efeito.
- ~~**R1b, chave de idempotência por iteração e alvo**~~ (feito no R1b, D-0052 a D-0056): (S4): `Call.index` é estático; um `do` que chama `op!` num laço repetiria a chave. A chave da RV-4 inclui também a posição da chamada na execução e o alvo. Teste: um handler com `op!` dentro de `for` sobre um alvo de Link registra N chamadas e o worker executa N efeitos, e a repetição da execução não duplica nenhum.
- ~~**R1b, `do` com chamadas arbitrárias**~~ (feito no R1b, D-0052 a D-0056): (S4): o `do` é Rust comum (só `guard!`/`op!` são macros aceitas), então pode chamar funções do app. O que ele faz fora dos `op!` não escreve na base (não tem conexão), mas pode demorar ou entrar em pânico: o worker roda o `do` com limite de tempo escrito e trata pânico como falha da linha (D4). Teste: `do` que entra em laço infinito vira falha por tempo, sem prender o worker.
- ~~**R1b, `causer` cujo causer é `System`**~~ (feito no R1b, D-0052 a D-0056): (S7): um Event causado por um handler `system` acorda um handler `causer`. A autoridade do causer `System` não existe (não é um principal com cargos): recusar na compilação quando o grafo mostra a ligação (Operation só chamada por `system` com `triggers` de um `causer`) e, no worker, a linha vira `dead` com o motivo, nunca roda com autoridade vazia. Teste dos dois lados.
- **R1b, revisão 1 (D-0058 a D-0060), o que ficou:**
  - `origin` do Event da Operation de um handler continua `direct`; o elo é pelos campos `aprumo.handler`/`aprumo.cause`. Um `Origin::Handler` no formato do Event fica para quando a cadeia mudar de versão.
  - Falha transitória no `finish`/`one_less_pending`/`commit`, handler desconhecido (deploy em andamento) e falha ao criar a thread do `do` são tratados (a linha volta), mas sem teste próprio: provocar cada um exige injetar falha no meio da transação. A linha de handler desconhecido gasta tentativas a cada volta e morre em `max_attempts` se o deploy não terminar.
  - A disputa do estado atômico das execuções presas não tem teste determinístico.
  - Resíduos (R7): `aprumo_worker` herda tudo de `aprumo_app` (inclusive inserir em `identities` e `roots`), limitado só pela policy de partição; restringir pede papéis separados por tabela. Linhas que nascem mortas não têm teto próprio (o de pendentes não as conta) nem retenção (`sweep_outbox` só apaga `done`/`skipped`): **fica para a 0.7** (D-0100), porque cada uma nasce de uma Operation de um membro (o teto natural é o rate limit geral da 0.7), não atrasa a fila (não conta em `pending`; a página por cursor do R5 não deixa que escondam as outras) e apagá-las pede que o admin as veja e decida pelo feed da 0.7; o Event `aprumo.handler.dead` fica na cadeia de qualquer forma.
  - Rota HTTP de `dead_handler_rows`/`retry_handler`: feed da 0.7.
- **R2, o que ficou (D-0061 a D-0072):**
  - Alvos de um `Tick`: no R2 um `Tick` não tem `self` nem `uses`, então não chama Operation (`ops: []` na prática). Ler Objects por consulta (e com que autoridade) depende de `Tainted`/proveniência: decidir no R4.
  - `base explain` de um `Tick` com `tz:` mostra só que o disparo é na hora local do fuso: o CLI não tem os dados de fuso (vêm do Postgres). Mostrar o instante pede uma tabela de fusos no CLI ou consultar o banco.
  - Calendário cujos feriados acabam: depois da última data todo dia fora do fim de semana é útil, sem alarme em execução (de propósito, para não virar bomba-relógio). O aviso do `base check` quando a última data está a menos de N dias **fica para a 0.4** (D-0100): é aviso (não abre brecha, R16b), pede escolher o N e ler a data do sistema no CLI; o comportamento está documentado na doc de `define_calendar!`.
  - Agenda de handler que saiu do catálogo fica parada para sempre (o app não tem `DELETE` em `schedules`): **fica para a 0.6** (D-0100), com o papel de shredding e manutenção que chega com os dados pessoais; a agenda órfã não dispara (o worker não acha o handler) e só ocupa uma linha por (raiz, handler); dar `DELETE` ao papel do app afrouxaria o B1.
  - Disparo bloqueado pelo teto de pendentes: a raiz volta à rodada a cada volta enquanto o teto durar (o `next_tick` fica no passado). Aceitável com o teto alto; o recuo **fica para a 0.7** (D-0100), junto dos limites de uso: é custo de uma raiz que já está no teto, medido só pela volta do worker (`MAX_ROOTS_PER_ROUND`), sem efeito em outra raiz.
  - Binários de versões diferentes (deploy em andamento) recalculam `next_tick` cada um com os `Tick` que conhece: o índice pode oscilar até o deploy terminar, sem perder disparo (a agenda é a verdade).
  - **Envelhecer pelo app, não pelo dono do banco** (revisões 1 e 2, D-0066): a R27 deste plano pede "envelhecer `due_at` e `next_at` pelo papel dono do banco nos testes, nunca pelo papel do app"; os testes do R2 envelhecem pelo app com `begin_root`, como o R1b, porque a exceção na lint pede o dono (D-0024). **A R27 não está sendo seguida até o dono decidir:** exceção nomeada (como a D-0039) ou revisão da R27. Item em "Para o dono" no diário.
  - `Tick` que para (`next_at` = `infinity`, cron sem disparo restante) não deixa Event: com um `Cron` válido isso não acontece (o `parse` recusa o que nunca dispara), então não há como testar. Um Event `aprumo.tick.stopped` com motivo fica para quando houver caminho que chegue lá.
  - Ordem declarada entre binários (D-0070): hoje é o início do processo, com o pulo visível em `Report::skipped_ticks` e a regra de deploy escrita. Uma versão de agenda declarada pelo app (campo obrigatório no `catalog!`, gravada em `schedules`/`work_index`; versão menor nem dispara nem reescreve) tira o caso do processo antigo que reinicia no meio do deploy. Também um teste do próprio processo com relógio adiantado (o lado do alinhamento e a recusa `ClockAhead` do `run`; pede injetar o início no `Executor`). Um observador do `Report` em `WorkerSettings` (hoje há a leitura `worker::skipped_ticks`).
  - Os dois 429 (`too_many_pending`, `too_many_waiting`) dizem a quem chama se a raiz tem fila cheia ou esperas demais: resíduo R7, só dentro da própria raiz (quem chama já é membro dela), documentado aqui (D-0068).
  - Perf: o arrendamento trava a linha da raiz em `work_index` (`FOR UPDATE`) a cada tentativa, para a vaga da fila (D-0068). **Fica para a 0.7** (D-0100; a disputa **não foi medida no R5**): a trava dura só o arrendamento (uma linha por raiz, sem espera de rede), os testes de worker e de justiça em release seguem no tempo da D-0100, e medir a disputa com Operations concorrentes na mesma raiz pede um teste de carga, que entra com os limites de uso da 0.7; não abre brecha (R1).
  - Cada reinício de um processo de worker revisita uma vez as raízes da sua partição para alinhar as agendas (D-0067), `MAX_ROOTS_PER_ROUND` por rodada. Guardar no banco a identidade do conjunto de `Tick`s **fica para a 0.7** (D-0100): o custo é uma visita por raiz por reinício, não por volta, limitado a `MAX_ROOTS_PER_ROUND` por rodada; só pesa com muitas raízes e reinícios frequentes, que é a escala da 0.7.
  - A ordem entre binários é o relógio do processo (D-0067): um relógio adiantado faz um binário "mais novo" por mais tempo. Uma versão declarada pelo app (em vez do relógio) fica para quando houver registro de deploy.
  - ~~O 429 `too_many_waiting` sem teste HTTP~~ (feito no R5, D-0099): `the_waiting_ceiling_is_answered_fixed`, com um handler `after: 1h` no app de teste do `aprumo-axum`.
  - Exemplo de ponta a ponta com `after` e `Tick` (`examples/`): **fica para o preparo da 0.3** (segunda parte do R5, junto do README com exemplo de handler, D-0100).
- **R4, o que ficou (D-0073 a D-0087):**
  - A cadeia de Events continua com o ator como único autor de cada campo (formato v1): os autores por atributo moram só em `attr_meta`. Levar os autores ao compromisso pede formato v2 da cadeia.
  - `Tainted` só no primeiro passo: um caminho de handler com mais de um Link (`t.links(A).to.links(B).to`) não existe no R1b/R2; quando existir, decidir se a confiança é a do pior Link do caminho.
  - Um `Tick` continua sem ler Objects (pendência do R2): ler por consulta pede autoridade e `Tainted` próprios; fica para depois da 0.3.
  - Link estrutural com proveniência `direct` mas autores `many` (vindo de um handler que leu muito) continua limpo, porque estrutural é limpo pelo §5; só agente, importação e proveniência desconhecida o sujam.
  - O backfill de Link acha o autor procurando os 32 dígitos do `to` nos valores do input da Operation que o causou; um valor de texto que por acaso contenha esses dígitos daria o ator como autor (falso positivo no sentido de mais limpo). Na base de hoje um Link só nasce de `link(L)` sobre um alvo achado por input ou caminho; um formato de cadeia com o caminho da Operation tiraria a dúvida.
  - Resíduo R7 (D-0085): com `if_*()?`, um membro da raiz que escreve um Link `ref` para um Object não confiável encerra a execução e adia o efeito nos demais Objects; quem não quer isso usa `trusted()`/`authored_by_causer()`.
  - Resíduo R7 (D-0086): a contagem de autores de um valor derivado diz quantos autores distintos havia no que se leu; nunca quem. Texto colado num campo de input é de quem chama.
  - ~~`.id()` num `Tainted` dá só "no method named `id`"~~ (feito no R5, D-0099): `id()` oculto que exige `ClearedFirst` (selado, sem implementação), com as três saídas nas notas.
  - ~~Um `.trust` de uma volta de laço cobre as outras~~ (feito no R5, D-0099): cada `.trust` cobre uma chamada (`keys_trusted` consome).
  - ~~Adoção: `backfill_provenance` devolver as linhas `provenance_unknown`~~ (feito no R5, D-0099): ao terminar a raiz, até `BACKFILL_BATCH` por chamada, dentro do teto de pendentes, cada linha uma vez só (revisão 1, D-0102).
  - ~~**Bloqueia a tag 0.3:** selar `WriteArg` e tornar opacos `Source` e os construtores de `Authored`/`Input`~~ (feito no R5, D-0098 e, na revisão 1, D-0102: o `apply` recebe só o que a declaração deixa ler, também numa Operation escrita à mão): `WriteArg` selado por argumento (o `define_operation!` não gera mais `impl`), `Source` opaca, `__aprumo_read` removido, e o executor confere cada alegação contra o valor que carregou (um `Loaded` falso ou um `Input::__aprumo_given` inventado vira `derived`). trybuild `apply_helper_forges_authored` e `apply_write_arg_forged`; Postgres `a_helper_cannot_make_up_the_authors_of_what_apply_writes`.
  - Link escrito por handler `system` antes da revisão 1 (autor `System` da raiz) não vale para nenhum `owner` (D-0080); não há como regravar sem o Event, então fica assim (mais restritivo).
  - ~~Receita `notify_mention` segue `#[ignore]`: falta o `deliver` (R3).~~ Feito no R3: a receita compila e roda no trybuild.
  - Desempenho: `backfill_batches_stay_short` (2 000 Objects, cada lote abaixo de `BATCH_CEILING`) roda no job `perf`; o preenchimento de uma raiz grande inteira não foi medido.
- **R3, o que ficou (D-0088 a D-0092):**
  - **Feed da 0.7:** nunca mostrar o `to` de um Event `aprumo.message.delivered` a quem não é o próprio destinatário ou admin; senão a falta do Event de um co-destinatário reabre o oráculo da D-0093 (revisão 2 de segurança do PR #33).
  - Quando houver registro só para `role_admin`, um diagnóstico (`base explain` ou nota) de por que alguém não recebeu (revisão 2 de DX).
  - ~~Resíduo R7 (D-0089): tudo ou nada por execução.~~ Revisão 1 (D-0093): entrega por destinatário; quem não lê fica de fora sem Event nem motivo, e os `op!` não dependem disso. Um administrador não vê quem ficou de fora (não há registro sem nomear a pessoa); um registro só para `role_admin` fica para quando houver caso de uso.
  - Um handler de `<Link>.created` não alcança só o Link do seu Event: o `uses` lê todos os Links daquele tipo em `self` (N menções num comentário dariam N² mensagens). A receita escuta a Operation (`comment.post`). Dar ao handler o Link do Event **fica para a 0.4** (D-0100): a receita já evita o N², e o `id` do Link no Event pede sintaxe nova no `uses` (mudança de API que cabe com os agentes da 0.4); não abre brecha.
  - **Bloqueia a 0.4 (D-0096):** a caixa fica fora do Cedar (o envelope é decidido pela base; a D9 pedia `scope: owner(aprumo.MessageTo)`). Modelar `aprumo.Message` como entidade Cedar antes de agentes chegarem à caixa.
  - Resíduo (D-0095): as mensagens arquivadas mais novas que a página entram na varredura da caixa (custo só da própria caixa, pelo índice `message_to`); um teto de varredura entra quando houver arquivamento em massa.
  - Resíduo documentado (RV-33): o corpo lido na hora pode ter sido editado depois do envio. Guardar a versão (o `seq` do último Event do Object na entrega) e mostrar "editado" fica para quando houver leitura por versão.
  - O grupo de gestor `aprumo.inbox` (ler a caixa de outros) não foi feito (D-0090): o RV-33 o cita; entra quando houver caso de uso, com o mesmo portão 403 e grant por subárvore.
  - Agentes na caixa: 403 até a 0.4 (RV-33).
  - ~~O erro de compilação de um destino `Tainted`/`Contact` aponta a palavra `deliver`~~ (feito no R5, D-0099): aponta o argumento (`aprumo::handler::recipient` com o span dele). O de um `fields` com atributo inexistente segue `panic!` de `const` (E0080), que já aponta o campo.
  - Na checagem `deliver_untrusted` do worker, a parte "destino não carregado" é redundante com "destino não limpo" (todo limpo foi carregado); fica como defesa e não tem mutação que a derrube sozinha.
  - O teste HTTP `messages_over_http_tell_nothing_of_anothers_inbox` foi escrito junto da implementação (as rotas não existiam no commit dos testes); os testes de ataque do plano estão no commit anterior.
  - Lista da caixa sem filtro (lidas/não lidas) nem contagem: **fica para a 0.7** (D-0100), quando houver UI e o feed; a lista pagina e mostra `read`, então um cliente filtra; não é segurança.
  - Sem prova por mutação (D-0092): `deliver_not_a_person` (inalcançável por dado: um Link `-> Person` não chega a agente) e a chave de idempotência da entrega (nenhuma execução repete uma entrega gravada). O teto passou a ser o de `MAX_CALLS_PER_RUN` somando `op!` e `deliver` (D-0095), com teste de 65.
- **Receita `abandon_invoice`** (S6): precisa de numeração no `apply` (`n.void`), que nenhuma release planeja, e de `call` (0.8). Fica `#[ignore]` citando esta pendência até um plano trazer a numeração.

---

## Decisões da revisão (rodada 1)

Três revisores (executor, atacante, usuário do framework) leram o plano; estas respostas valem sobre o texto acima.

- **RV-1. Sintaxe única do handler.**
  ```rust
  define_handler! { notify_seller, on: Order.created, as: causer,
      uses: { o: self => read, s: o.links(Seller).to => reference },
      do: |ev, o, s| { guard!(o.total > 0)?; deliver(s, fields: [total, region], channel: inbox) } }
  ```
  - `self` é o Object do Event.
  - `uses` segue as regras de Operation (cada travessia com `read`, §12).
  - `deliver(alvo, fields: [...], channel: inbox|email)` é a única forma (`email` só a partir da 0.8).
  - Chamadas: `op!(nome, args...)` no `do`; nos agentes da 0.9, `op!(ctx, nome, args...)`. Não existe macro como método.
- **RV-2. Kinds.** `on:` aceita exatamente os kinds que o executor grava hoje, **incluindo `<Tipo>.updated`**.
  - A comparação diferencia maiúsculas (`transfer.make` ≠ `Transfer.make`).
  - O erro de kind inexistente sugere o mais próximo (distância de edição).
  - O `explain` mostra se o kind é de Operation ou de Object.
- **RV-3. `skipped` × `dead`:**
  - alvo inexistente, ou ilegível para a autoridade do handler: `skipped` (um caso só, R2);
  - efeito recusado na autorização ou na invariante: `dead`.
  - Os Events `aprumo.handler.*` ficam num grupo da base, `aprumo.ops_view`, e não diferenciam o motivo para quem não é admin: o feed mostra só `aprumo.handler.failed`.
- **RV-4. Outbox de `Tick`.** `event_seq` passa a ser anulável, mais a coluna `tick_at`.
  - A chave de idempotência é `aprumo/handler/v1:` + hex(SHA-256(campos com prefixo de tamanho: raiz, `event_seq` ou `tick_at`, handler, índice estático do `op!`, iteração do laço, id do alvo)), sempre < 255 caracteres.
  - Um laço com três `op!` faz três efeitos (teste).
- **RV-5. `Tick` com fuso:** `Tick(cron, tz: <calendário>)`. Sem `tz`, vale UTC.
- **RV-6. Contagem de autores como string** (R12): `"authors": "2"`, e `"many"` continua.
  - `"many"` conta como não confiável em tudo, e na 0.9 vira rascunho.
  - Backfill do `attr_meta`: o último Event com `act` (agente) grava `origin = by_agent`, nunca `direct`.
- **RV-7. Confiança para `as: system`** (ataque de deputado confuso). Para `system`, um valor é confiável **só** se foi escrito:
  - por membro humano do cargo `owner`;
  - por System a partir de fonte confiável;
  - ou se é Link estrutural.
  
  Link `ref` e ids escritos por qualquer outro principal chegam `Tainted` como alvo.
  
  **Teste:** usuário comum cria Link `ref` para X; o `op!` em X sem `.trust` não compila.
- **RV-8. Handler `system` com Operation estrutural** fica proibido na 0.3 e vira confirmação na 0.4 (C2), com `agent` nulo e `owner_role` preenchido.
- **RV-9. Caixa de entrada:**
  - `aprumo.Message` é filha da raiz;
  - `aprumo.MessageTo` é Link **da base**, não estrutural para o app, criado só pelo executor do `deliver` (nunca por Operation do app);
  - o escopo `owner` do read model `inbox` vem da base.
  - **O corpo guarda só referências** (o Object e os nomes dos campos), nunca valores. O `GET` da mensagem lê os campos **na hora**, com a autorização da hora: quem perdeu o `read` não vê mais, e o shredding não precisa apagar mensagem.
- **RV-10. `triggers` e localidade.**
  - O erro de compilação traz a lista pronta para colar e o comando `base fix`.
  - Handlers da base (reverify da 0.8 e outros) ficam fora de `triggers` e aparecem só no `explain`.
- **RV-11. Sem crate novo.** O worker é módulo e binário dentro de `aprumo-postgres` (bin `aprumo-worker`), porque crate novo exige o bootstrap de Trusted Publishing pelo dono (paradas 1 e 3).
- **RV-12. Reprocessar:** `aprumo.handler.retry` (`role_admin`, sem `sensitive`) devolve uma linha `dead` para `pending`, uma por chamada. A lista de `dead` fica no `explain`.
- **RV-13. `Authored<T>` não quebra apps:** `Authored<T>: Deref<Target = T> + From<T>`.
  - O CHANGELOG lista cada mudança de sintaxe com antes e depois.
  - O `catalog!` ganha a chave `handlers:` (e `calendars:`).
- **RV-14. Receitas compiladas.** O R1 inclui uma suíte trybuild com as receitas do §14 do desenho; as que dependem de release futura ficam `#[ignore]`, com a release citada. Receita que não compila pelas regras atuais é corrigida no desenho no mesmo PR (R30).
- **RV-15. Nomes da base:** toda Operation, grupo, tipo e Link da base fica sob `aprumo.` (`aprumo.message.read`, `aprumo.Message`). O `catalog!` recusa nome do app que comece com `aprumo`.

## Decisões da revisão (rodada 2)

- **RV-16. `by_agent` vence:** um valor escrito por agente chega `Tainted`, mesmo que seja Link estrutural, `access` ou `cedar_attr` (escrito via confirmação da 0.4). A D11 ("estruturais sempre confiáveis") vale só para escrita humana ou System.
- **RV-17. Formato persistido do outbox já na 0.3** (R10): as colunas `authority_snapshot jsonb` e `confirmed_set jsonb`, ambas versionadas (`{"v":1,...}`) e anuláveis.
  - Na 0.3 ficam nulas.
  - A 0.4 grava o retrato reduzido do agente e o conjunto confirmado.
  - A 0.9 grava L e A.
- **RV-18. `define_agent!` (0.9)** entra em `triggers` e na cadeia de confirmação como um handler `system` do seu `owner`.

## Decisões da revisão (rodada 3)

Rodada final (o `docs/roadmap.md` limita a três). Os mesmos três papéis; achados repetidos entre eles viraram uma decisão só. Estas respostas valem sobre o texto acima e sobre as rodadas 1 e 2. O que muda o desenho entra em `docs/design.md` no PR do marco que o implementa (R30), com os dois revisores quando tocar papel, `GRANT` ou policy (B1).

- **RV-19. Worker é função de biblioteca** (revê RV-11). O `do` é código do app, então não existe binário genérico em `aprumo-postgres`.
  - API: `aprumo_postgres::worker::run(WorkerSettings, &catalog)`; `WorkerSettings::new(...) -> Result`, sem `Default` (R18): tamanho de lote, intervalo, `lease`, teto de tentativas e índice da partição, tudo escrito. Na partida, o índice é conferido contra `current_user` (`aprumo_worker_<n>`): diferente, erro. `lease` precisa passar do `transaction_timeout` com margem (`lease ≥ 2 × 5 s`), conferido em `new`. Lote e tentativas são conferidos na partida contra `MAX_BATCH_PER_ROOT` e `MAX_ATTEMPTS` (D4).
  - O binário de exemplo fica em `examples/bank/examples/worker.rs` e roda no CI; o README ganha o passo "rodar o worker".
  - Para teste: `worker::run_pending(&mut client, &executor, root) -> Report`, com teto de linhas, sem laço nem sono (R23).
- **RV-20. Uma transação por linha do outbox** (revê a D2 e a D4). Reler `uses`, rodar todos os `op!` e marcar `done` numa transação só, no `transaction_timeout` de 5 s (R9).
  - Tudo ou nada: falha de qualquer `op!` desfaz os outros. Não existe estado `running` nem efeito parcial.
  - Arrendamento de **uma linha por vez**, logo antes da transação dela (o lote da D4 é só a ordem de visita), em commit próprio: CTE `SELECT ... WHERE state = 'pending' AND due_at <= now() AND (leased_until IS NULL OR leased_until < now()) FOR UPDATE SKIP LOCKED` seguido de `UPDATE ... SET attempts = attempts + 1, leased_until = now() + lease, lease_id = <uuid novo>, due_at = now() + RETRY_BASE · 2^(attempts − 1)`; a transação do trabalho só pega a linha com o seu `lease_id` e `leased_until > now()`. Com isso, conexão perdida também respeita a espera da D4, e o sucesso marca `done` de qualquer forma. A linha que passaria de `MAX_ATTEMPTS` vira `dead` nesse mesmo `UPDATE`, com o Event `aprumo.handler.dead` (D4) na mesma transação. Dois workers nunca contam a mesma tentativa, e uma linha que sempre derruba o processo morre (`dead`) ao passar do teto, sem atrasar as outras (teste do lote envenenado).
  - Entrada nova no executor que recebe a transação aberta; a chave de idempotência da RV-4 fica como defesa extra, não como mecanismo.
  - Transitório (volta para `pending`) é lista fechada de SQLSTATE: `40001`, `40P01`, `57014` e `25P04` (`transaction_timeout`). Transitório volta com `due_at = now() + RETRY_BASE · 2^(attempts − 1)` (D4). Conexão perdida (o `transaction_timeout` do PG17 encerra a sessão) é tratada pela expiração do arrendamento, com a tentativa já contada. Todo o resto é erro definitivo: `dead`.
  - Schema do outbox consolidado (revê a lista da D2): `root`, `id`, `event_seq` (anulável), `tick_at`, `handler`, `state` (`pending`, `done`, `skipped`, `dead`), `attempts`, `due_at`, `leased_until`, `lease_id`, `depth`, `authority_snapshot`, `confirmed_set`. Linhas `done` e `skipped` ficam `OUTBOX_RETENTION` (30 dias, R14) e só então são apagadas.
- **RV-21. Descobrir raízes sem furar o RLS.** Tabela `aprumo.work_index(root, next_due)`, sem payload, mantida pelo executor na mesma transação que grava o outbox ou o `Tick`.
  - Papel `aprumo_worker` sem `BYPASSRLS` (R9); policy de `SELECT` só nessa tabela; o resto ele lê com `app.root` da transação, como o app.
  - Partição (B1: "workers particionados por grupo de raízes"): função `aprumo.partition_of(root) IMMUTABLE` = os 8 primeiros bytes de `sha256(uuid_send(root))` lidos como inteiro sem sinal big-endian, `mod PARTITION_COUNT` (constante da base, R14; nunca `hashtext`; nunca negativo), com vetor de teste fixo (uuid → partição) em SQL e em Rust. `aprumo_worker` é o papel-grupo (`NOLOGIN`) de que os `aprumo_worker_<n>` são membros. Um papel por partição (`aprumo_worker_<n>`); a policy de **toda** tabela de raiz exige, para esses papéis, `aprumo.partition_of(root) = n` além de `app.root`. Um processo comprometido não alcança raiz de outra partição nem com `SET LOCAL app.root`.
  - Testes: o papel do worker sem `app.root` lê zero linhas do outbox; o worker 0 com `app.root` de uma raiz da partição 1 lê zero linhas e não grava.
  - Papel, `GRANT` e policy novos: B1 do desenho, dois revisores no R1.
- **RV-22. Laço e amplificação** (os três revisores).
  - O `catalog!` monta o grafo Operation → kinds que ela pode gerar → handlers → `op!` e recusa ciclo na compilação, com o caminho na mensagem (R16).
  - "Pode gerar" é sobre-aproximação estática: os modos do `uses` mais `<Tipo>.updated`. O que escapar disso (não deveria) é contido em execução por `MAX_HANDLER_DEPTH` (coluna `depth` no outbox; passou, `dead`).
  - `MAX_EFFECTS_PER_RUN` (64) por linha: passou, a linha vira `dead` (o estouro é no worker). `MAX_PENDING_PER_ROOT` (10 000), contado num contador da `work_index` (não `count(*)`), que sobe na transação que cria a linha e desce na que a marca `done`, `skipped` ou `dead`: passou, a Operation que geraria a linha é recusada com 429 fixo. `MAX_HANDLER_DEPTH` (8). Valores conferidos no R1b (R14).
  - 429 recebido por um `op!` dentro de handler é erro definitivo (`dead`).
  - A `work_index` guarda `next_due` e o contador, além de `(raiz, id)` do B1 ("fila global só com `(raiz, id)`"): nenhum conteúdo, mas é divergência; vai escrita no B1 no R1b, com os dois revisores.
  - Resíduos documentados (R7): o 429 diz que a raiz chegou ao teto de pendentes; quem enche a fila de uma raiz bloqueia as Operations com handler dos outros membros dela (negação de serviço dentro da raiz, nunca entre raízes).
  - Testes: ciclo direto, ciclo por dois handlers, profundidade.
- **RV-23. Uma linha do outbox por (Event, handler)**, não por Operation: vinte menções geram vinte linhas (teste).
- **RV-24. Kinds.** Como hoje: o executor grava `<Tipo>.<mudança>` para uma mudança e `<Tipo>.updated` para várias; o R1a só escreve isso no desenho. Operation aninhada não grava `<tipo>.<op>` própria.
  - `on:` aceita só kinds do app; `aprumo.*` não compila.
  - Os nomes já publicados da base (`role.give`, `grant.renounce`, `identity.*`, `delegation.give`, `delegation.take`) ficam reservados; a RV-15 vale para nomes novos. O `catalog!` recusa nome do app com prefixo `aprumo` ou colisão com esses (trybuild, no R1).
- **RV-25. `as: system` tem principal.** Um principal `System` por raiz, criado no `create_root` (e por backfill nas raízes que existem), sem cargo nem grant: a autoridade é calculada a cada execução a partir dos grupos do `owner` daquele handler, com o teto `ops`. `System` precisa estar em `callers` de cada Operation que o handler chama.
  - Teste: um handler com `owner: A` não usa os grupos do cargo B.
  - `Tick` não tem causer nem `self`: `Tick` com `as: causer` não compila.
- **RV-26. Autoridade do `causer` = retrato ∩ atual** (o §5 do desenho). A coluna `authority_snapshot` do outbox (RV-17; os Events não mudam) já é gravada na 0.3, v1: os grupos dos cargos do causer e, se for agente, a delegação; e os ids dos grants vigentes do causer (teto `MAX_SNAPSHOT_GRANTS` = 1 000; passou, a linha nasce `dead`). Na execução vale a interseção: grant ganho depois do Event não amplia nada. Revê a RV-17 só no "nula na 0.3".
  - Delegação diferente da do retrato: `dead`. `context` fixo (`via: handler`). Erro ao avaliar um `forbid` fecha (D-0037).
- **RV-27. `skipped` só na releitura.** Alvo ausente ou ilegível na releitura do `uses`, antes de qualquer `op!`: `skipped`. Erro definitivo de `op!` depois disso: `dead` (transitório: RV-20). `guard!` falso em handler também é `skipped` (numa Operation é 409); a doc da macro diz a diferença.
  - O `ev` do `do` é `HandlerEvent { root, seq | tick_at, kind, causer }`, sem valores do Object: o que se lê vem do `uses`.
- **RV-28. Idempotência fora do alcance do cliente.** O HTTP recusa chave com prefixo `aprumo/` (400). O hash do input do handler é SHA-256 da codificação canônica do input, domínio `aprumo/handler-input/v1` (R27). O registro da chave vive enquanto a linha do outbox existir, não só as 24 h do §11 (completa o desenho no R1b, R30).
- **RV-29. `Tainted` estático e conservador** (os três revisores; resolve a D12 que misturava execução e compilação).
  - Na compilação: `self` e Links estruturais não escritos por agente são limpos (§5, RV-16), para `causer` e para `system`; o resto que se lê é `Tainted`. Para `as: system`, vale ainda a RV-7 (Link `ref` e ids de outros principais chegam `Tainted`). Assim o código do R1b (alvos `self` e Links estruturais) compila igual no R4.
  - Afunilamento em execução: `x.if_authored_by_causer()?` e `x.if_trusted()?`; falhou, `skipped`. `.trust` continua, com o motivo.
  - Campo de input de `op!` usado na Operation chamada como origem de caminho (`uses input.src`, `[attr == input.x]`) exige valor limpo ou `.trust` (teste).
  - O §4.1 ("ids não carregam autoria") não vale para alvo de handler.
- **RV-30. `Authored<T>` não lava autoria** (revê a RV-13).
  - Sem `From<T>` público: só o executor monta um `Authored<T>`. `Clone` devolve `Authored<T>`; `Deref` continua. O setter aceita `T`, `Input<T>` ou `Authored<T>` (o `set_frozen(true)` do §4 segue igual). `Input<T>` é tipo novo no `apply`: quebra apps da 0.2, com antes/depois no CHANGELOG.
  - Valor `T` (literal ou derivado: `format!`, `to_string`, conta): o executor grava como autores a união de quem chama com os autores de todo Object lido no `apply`/`do`. Nunca sai mais limpo do que o que se leu. Vale também em Operations humanas; um literal (um enum de status) fica com os autores da união, o que diverge do §4.1 ("enums não carregam autoria") e vai escrito lá no R4 (mais restritivo, R1). O R4 escreve isso no §4 do desenho (R30).
  - Testes: `clone`, `to_string` e `format!` não saem limpos.
  - O CHANGELOG lista o que passa a chegar `Tainted` e o antes/depois de cada setter.
- **RV-31. Proveniência de Links.** `links` ganha `created_by` e `origin` (migração nova, R10). Backfill em lotes por raiz, retomável, com teste de desempenho (R22): `origin` = `direct` ou `by_agent` (RV-6), pelo `act` do Event de criação; `authors` = quem chamou quando o valor veio do input daquele Event, senão `"many"`. A consulta que conta `many`/`by_agent` fica documentada.
- **RV-32. `trust.lock` estável.** Chave = handler + ponto de uso (o `op!` ou `deliver` e a posição do argumento) + índice da ocorrência + hash da expressão + motivo (não arquivo/linha, que mudam com qualquer edição); copiar um `.trust` para outro alvo pede entrada nova, sob CODEOWNERS; arquivo e linha vão só como informação. `.trust` só existe dentro do `do` (token da macro).
- **RV-33. `deliver` não é oráculo** (revê a D9). *Revista no R3: sem o grupo de gestor `aprumo.inbox` (D-0090) e por destinatário, sem sinal, no lugar do `skipped` da execução inteira (D-0093).* Só entrega se o destinatário tem `read` em todo valor que o handler leu antes (`guard!`, `uses`); senão `skipped`, com o mesmo Event de qualquer `skipped` (R2, R7).
  - Na 0.3, destinatário só `Person`; `Contact` não compila até a 0.8.
  - Grupos `aprumo.inbox_own` e `aprumo.inbox` em algum `define_role!` quando há `deliver` (o `catalog!` confere; a base não dá a toda Person em silêncio, R13). Agente: `never` até a 0.4.
  - `aprumo.MessageTo` é Link da base fora do §3.2 (desenho, dois revisores no R3). Rotas `views/aprumo.inbox` e a do `GET` da mensagem escritas, com trybuild; prefixos `messages` e `handlers` em `RESERVED_PREFIXES` (R17).
  - Resíduo documentado: o corpo lido na hora pode ter sido editado pelo remetente depois do envio.
- **RV-34. `triggers` e `base fix`.** O erro de `triggers` aponta o span da Operation. `base fix` corrige todas de uma vez, lê só as fontes (não precisa que o app compile) e preserva comentários fora da lista que edita. O CHANGELOG avisa o custo de `<Tipo>.updated`; filtrar por atributo (`on: Order.updated(attr)`) fica como pendência.
- **RV-35. Operar.** Read model da base `aprumo.dead_handlers` (grupo `aprumo.ops_view`); `worker::lag(root)` para métrica; o `explain` mostra só o próximo disparo teórico de cada `Tick` (sem banco). Os nomes `dead`, `failed` e `skipped` ficam numa tabela da doc, por público (admin, feed).
- **RV-36. Marcos** (revê a seção "Marcos" acima). O R1 vira **R1a** (declaração: macros, `catalog!`, grafo, trybuild, receitas) e **R1b** (execução: outbox, worker, `op!`). Ordem: R1a → R1b → R2 → R4 → R3, porque o `deliver` depende de `Tainted` e da proveniência.
  - No R1b, alvos só `self` e Links estruturais; o R4 abre o resto com `Tainted`.
  - "Pronto" do R1b inclui justiça medida: o tempo de uma linha da raiz B com 10 mil pendentes na raiz A, com teto escrito (R22).

### Pendências da rodada 3
- `on: <Tipo>.updated(attr)`: filtro por atributo, para não acordar handlers à toa. Fica para depois da 0.3 (R29).
