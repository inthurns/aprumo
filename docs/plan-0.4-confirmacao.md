# aprumo — 0.4: confirmação humana e agentes externos

**Objetivo:** um agente externo (LLM do app ou script, chamando a API HTTP com token de agente, `act`, RFC 8693) delegado por uma pessoa faz tudo o que a delegação permite. O servidor MCP é da 0.9.
- O que é estrutural, e o que sai para fora (`deliver`, inclusive para a caixa interna salvo a própria pessoa delegante; `call` a partir da 0.8), passa por **confirmação humana**.
- O resto fica marcado `by_agent` e chega `Tainted` a quem ler.

**Desenho:** §4.1 (confirmação, precisões finais), §5 (proveniência), §5.1 (caixa), §7 (revogação), §12.1 (agente nunca estrutural sem humano; step-up).

**Fora da 0.4:** o agente executado pela própria base (`define_agent!`, etiquetas de leitores e autores, `processor: llm`, `classify`, `agent_confirm: off`) fica para a 0.9, porque depende de `call` (0.8). Token HTTP de agente **por cargo** também (0.9/0.10): na 0.4 o agente por cargo existe só pela biblioteca.

**Pré-requisito:** 0.3 publicada. Nenhum merge de código da 0.4 antes da tag `v0.3.0` (parada 1); até lá, só branches empilhados.

Vale o `docs/autonomia.md`. O prefixo de branch é `c<N>-<nome>`.

> **Como ler:** o corpo (D1..D7, marcos, pendências) já está coerente com a seção **"Decisões da revisão (rodada 1, passo 2 do roteiro)"** (itens RV2-1 a RV2-30, D-0130 a D-0151), no fim. As seções "Decisões da revisão do rascunho" (RV-1 a RV-9) são o histórico do rascunho, com a nota de onde cada item foi revisto. Se algo divergir, vale a RV2.

---

## Decisões já tomadas

### D1. Delegação completa (fecha a pendência do plano do núcleo)
- **Estado (RV2-26):** a interseção do §12.1 já está implementada na `main` (6c145a9): duas avaliações, grupos da delegação ∩ grupos da pessoa no momento, `forbid` do agente como `Agent`. O C1 vira marco de **testes e registro**: se um teste achar comportamento diferente do desenho, corrige com teste antes e uma linha no CHANGELOG.
- **Regra (§7 e §12.1):** `allow(agente como Agent, só os forbid da base) ∧ allow(pessoa com grupos = delegação ∩ grupos dela no momento, por cargo ou grant no Object) ∧ Operation em agents: allow | confirm ∧ tipo da pessoa em callers`.
- Valem também nas Operations aninhadas e na leitura (GET, listas, owner e aggregate seguem a 0.2).

### D2. Quando há confirmação (RV2-1, RV2-2, RV2-12)
Quem chama é agente (delegado ou, só pela biblioteca, por cargo) e algum efeito é de um destes tipos:
- **estrutural:** cria ou remove `grant`, `member_of` ou `cedar_attr`, ou escreve atributo `access` (este só com a feature `confirm-access`, D6);
- **`deliver`, inclusive para a caixa interna:** toda entrega posta em marcha por agente vira confirmação, **exceto** quando o único destinatário pedido é a própria pessoa delegante (`on_behalf_of` da delegação de onde a cadeia saiu): essa entra sem confirmação (RV2-1). A partir da 0.8, e-mail pela mesma regra;
- **`call`:** a partir da 0.8;
- **`agents: confirm` declarado:** o app pode marcar qualquer Operation assim (substitui o `confirm: human` do rascunho).

**Dois momentos, sempre separados (RV2-2):**
- **Na chamada (202):** a Operation e as **aninhadas**. Se alguma pede confirmação, a Operation precisa declarar `agents: confirm` (com `agents: allow` não compila, RV2-12), e a chamada do agente responde 202 sem efeito.
- **No worker:** todo efeito de handler (`as: causer` ou `system`) que pede confirmação vira, no worker, uma **confirmação própria** (RV-8 estendida ao `causer`). A Operation que acordou o handler já executou normalmente.
- O `base explain` mostra os dois separados: "202 na chamada" (Operation e aninhadas) e "confirmação no worker" (por handler e efeito).

### D3. A confirmação (RV2-4 a RV2-11, RV2-13, RV2-14)
- **Tabela `aprumo.confirmations`** (não Objects; precedente D-0096), colunas completas na RV2-7: tipo `sync | worker`, linha do outbox (no tipo `worker`), `op`, `input`, `self_ref`, `op_hash`, `target_versions`, `read_versions`, `recipients` (os pedidos), `effects` (o conjunto do worker), `agent`, `on_behalf_of`, `delegation` (id do Link de delegação), `owner_role`, `authority_snapshot`, `display_hash`, `confirmed_by`, `confirmed_at`, `rejected_by`, `created_at`, `expires_at`, `state` (`pending | confirmed | rejected | cancelled | expired | failed`). Imutável pelo gatilho AP012 (RV2-7).
- **Versão do Object (RV2-5):** coluna `objects.version`, incrementada por gatilho em todo UPDATE, nula até a primeira escrita, sem backfill; criar ou remover Link incrementa as duas pontas. `target_versions` e `read_versions` usam essa coluna.
- **Hashes (RV2-11):** `op_hash` = SHA-256 de `aprumo/confirmation/v1` ‖ JCS de `{op, self, input, decl}`, onde `decl` é o hash da declaração da Operation (e das aninhadas; no tipo `worker`, do handler). `display_hash` = SHA-256 de `aprumo/confirmation/display/v1` ‖ JCS de tudo o que o GET mostrou, com o input canônico inteiro. JCS mínimo próprio (sem dependência nova, R24).
- **A proposta (RV2-4):** a chamada do agente roda a **Operation inteira** com a autoridade dele numa transação que é desfeita no fim, ignorando só a recusa "agente não faz estrutural" (e só para os efeitos que a confirmação cobre). O que seria 403/404/409/422/429 dá o mesmo status de sempre, nunca 202. Se passa, grava a confirmação numa transação nova (versões lidas na proposta, conferidas de novo na gravação; mudou no meio = 409 genérico) e responde `202 {"confirmation": "<id>", "expires_at": "<RFC 3339>"}`, com o Event `aprumo.confirmation.requested` (ids e `op`, sem input).
  - A `Idempotency-Key` do agente vale: repetir devolve o mesmo 202, com o `expires_at` relido da linha.
- **Quem confirma:**
  - agente delegado: só a pessoa que delegou;
  - agente por cargo (só biblioteca): qualquer membro **humano atual** do cargo dono, conferido na hora;
  - handler `system`: qualquer membro humano atual do `owner` declarado.
  - Em todos: tem o grupo `aprumo.confirmations_own` por cargo (RV2-7) e lê tudo o que a computação leu (RV2-9).
- **Confirmar** (`aprumo.confirmation.confirm`, `POST /r/{raiz}/confirmations/{id}/confirm`, corpo `{"display_hash": "<hex>"}`):
  - só pessoa, com step-up **preso a esta confirmação** (RV2-3); pela HTTP, só de um cliente da lista de UI humana;
  - `SELECT ... FOR UPDATE` da confirmação; recalcula `op_hash` (catálogo mudou = cancela) e confere `target_versions`/`read_versions` (mudou = cancela, 409 genérico) e o `display_hash` (divergiu = cancela, 409 `confirmation_stale`);
  - **reexecuta e reautoriza** a Operation inteira, na mesma transação que troca o estado: ator = o agente (`on_behalf_of` P), autoridade = a do agente agora (D1) ∩ a de quem confirma (RV-3), `by_agent` em toda linha gravada; quem confirma conta para "si mesmo", "não escalar" e `granted_by` (RV2-10);
  - a chave de idempotência do efeito deriva do id da confirmação;
  - o Event da Operation leva `aprumo.confirmation` e `aprumo.confirmed_by` (RV2-10).
- **Sem lote:** uma confirmação por requisição; `POST /r/{raiz}/confirmations` não existe (404).
- **Tetos (RV2-14, R14):** `MAX_PENDING_CONFIRMATIONS` = 50 (por agente e por pessoa representada), `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR` = 60 (criadas, por pessoa representada; os agentes dela somam nela), `MAX_PENDING_CONFIRMATIONS_PER_ROLE` = 200 (pendentes que um cargo confirma), `MAX_AWAITING_CONFIRMATION` = 50 (linhas do outbox esperando, por quem causou), `CONFIRM_TTL` = 24 h (o app não muda na 0.4), `CONFIRMATION_RETENTION` = 30 d, `CONFIRMATION_WAIT_CEILING` = 1 h.
- **Cancelamento com Event** (`aprumo.confirmation.cancelled`) nos atos explícitos: delegação removida, ou renovada com grupos diferentes; agente sem o cargo; pessoa ou agente revogado (C5); P sem identidade ligada; alvo, leitura ou catálogo mudou (conferido no confirm). A renovação com **os mesmos grupos** (o mesmo Link, `ON CONFLICT ... DO UPDATE`) não cancela; remover e delegar de novo cria outro Link e não ressuscita nada (a confirmação fica presa ao id do Link de delegação).
- **Expiração:** calculada na consulta (`expires_at <= statement_timestamp()`): 404 idêntico ao de inexistente, sem Event. Só a confirmação do tipo `worker` ganha estado `expired` e Event `aprumo.confirmation.expired`, gravados pelo worker quando arrenda a linha no `expires_at` (a linha morre `confirmation_expired`).
- **Rejeitar** (`aprumo.confirmation.reject`): só quem poderia confirmar, sem step-up, grava `rejected_by` e o Event `aprumo.confirmation.rejected`.
- **Encerrada (confirmada, rejeitada, cancelada, `failed`), expirada, de outra raiz ou que quem chama não pode confirmar:** 404 idêntico ao de inexistente (repetir um confirm com a mesma `Idempotency-Key` devolve a resposta guardada).

### D4. O que a confirmação mostra (RV2-8, RV2-9, RV2-24, RV2-25)
- `GET /r/{raiz}/confirmations/{id}` devolve, para quem pode confirmar, o **conteúdo inteiro** do efeito:
  - `op`, o input completo e canônico;
  - os alvos com os atributos que quem confirma lê, pelo modo declarado (RV-4: alvo `reference` mostra só os atributos `display`; principal pelo id, que a UI resolve);
  - os **destinatários pedidos** pelo handler (nunca os filtrados, RV2-8);
  - a `provenance` dos atributos dos alvos lidos (a do input é sempre quem chamou, então não informa nada);
  - cada `Text` com caractere bidi ou de largura zero vem marcado (`"suspicious_chars": true`);
  - `expires_at` e `display_hash`.
- Quem confirma precisa ler todo Object que a computação leu (`uses` com `read` da Operation, das aninhadas e do handler, e os Objects atravessados por caminhos), além de alvos e destinatários; senão, 404 idêntico (RV2-9). O humano não confirma o que não vê.
- O GET grava, numa transação curta separada, `(confirmação, pessoa, display_hash, shown_at)` em `aprumo.confirmation_views` (RV2-3).
- A lista `GET /r/{raiz}/views/aprumo.confirmations_pending` (read model da base, decidido pela base: "quem pode confirmar") mostra as pendentes da pessoa; lista e GET concordam (R21).

### D5. `by_agent` e `Tainted` (RV2-17, RV2-18)
- Toda escrita de agente grava `origin = by_agent` e o agente entre os autores (0.3, D11). Vale também quando a escrita foi confirmada.
- No `do` de handlers, é `Tainted` todo valor com `origin = by_agent`, **ou** com algum autor `Agent`, **ou** com autores `many`/desconhecidos (falhar fechado). Um alvo achado por `unique(lookup)` sobre atributo escrito por agente chega `Tainted`, e a confirmação mostra a proveniência dele.
- A forma da API (handle inteiro `Tainted` ou só o valor) é decidida no C3, com os dois revisores (API pública).
- **PR da R1 (descrito, não feito neste PR):** o C3 abre um PR separado, só em `docs/regras-de-decisao.md`, que **substitui** a exceção escrita da R1 por: "leitura de `by_agent` permitida; a HTTP marca `provenance`; o worker entrega `Tainted`; nada escrito por agente decide autoridade sem confirmação". É parada 5: fica aberto para o dono. Até ele aceitar, vale o texto atual, que não conflita.

### D6. `access` escrito por agente
- Hoje o agente é recusado (decisão do dono, marcador `access` do §3.1). Com a 0.4, a escrita de `access` por agente vira confirmação (D2), e a regra do dono de step-up recente na escrita de `access` que libera Operation `sensitive` vale **para quem confirma**.
- Isso não afrouxa nada, mas muda decisão registrada do dono: **parada 5**. O código vai atrás da feature `confirm-access`, desligada por padrão, com testes nos dois estados, e a pergunta fica em "Para o dono".
- **Feature desligada (RV2-22):** `agents: allow` ou `agents: confirm` numa Operation que escreve `access` (ela ou uma aninhada) é **erro de compilação** do `catalog!`, com culpado e conserto ("use `agents: never`, ou ligue `confirm-access`"); o `base explain` mostra "agentes: nunca (escreve `access`; `confirm-access` desligada)" e o OpenAPI não tem 202 nela. **Ligada:** exige `agents: confirm`; o `explain` mostra "202 na chamada (escreve `access`)" e o OpenAPI, o 202.
- O `ci.yml` ganha um passo com `--features confirm-access` (só acrescentar).

### D7. Revogação de um principal (§7, RV-6, RV2-19)
Revogar uma pessoa ou um agente (`aprumo.principal.revoke`, `sensitive`, `role_admin`, só pela biblioteca na 0.4):
- põe o `aprumo.Principal` no estado `revoked` (formato persistido, dois revisores) numa transação curta: a partir dela, nenhuma requisição do principal nem dos agentes dele passa (R8);
- depois, em lotes de até `MAX_REVOKE_LINKS` (500) Links por transação (≤ 5 s, retomável, a chamada devolve se terminou): remove identidades, delegações dadas e recebidas, cargos, grants recebidos e Links `cedar_attr` que apontam para ele; revoga os Agents que só ele delegava;
- cancela as confirmações pendentes dele (como agente, como pessoa representada) e as da cadeia dele, com Event;
- o worker confere na hora, sem varrer o outbox: linha cujo causer (ou pessoa representada) está revogado morre `principal_revoked`; handlers agendados que agem como ele não disparam;
- segue "não escalar" e a trava do último admin;
- `delegation.give`, `role.give`, grant, `cedar_attr` e `identity.add` **para** um principal revogado: 409; um destinatário revogado não recebe `deliver` (fica de fora como quem não lê, D-0093), e uma confirmação cujo destinatário pedido foi revogado responde 409 genérico no confirm e é cancelada.
- **Restaurar** (`aprumo.principal.restore`, `sensitive`, `role_admin`, step-up): só tira o estado `revoked`; nada removido volta (identidades, cargos, grants, delegações). A identidade seguinte do restaurado só pode ser ligada por um humano **diferente** de quem restaurou (dois humanos), pela regra normal de recuperação (b) do §12.1. Teste.
- **Desfazer:** `Executor::revocation_effects(client, raiz, caller, principal)` (portão `role_admin`, só lê) lista os Events estruturais causados por ele e as mudanças em `access`, para um humano reverter. Biblioteca, não CLI (o CLI não lê banco, R18). Se um dia ganhar rota, o prefixo entra em `RESERVED_PREFIXES`.

---

## Marcos

Todo marco tem "Pronto quando" com: a entrega, os testes de ataque (escritos antes, R19), a verificação padrão inteira (duas vezes seguidas) e o exemplo. Decisão que muda formato persistido ou API pública passa pelos dois revisores do procedimento "Dúvida nova" antes do código. Onde o marco completa o desenho, atualiza `docs/design.md` no mesmo PR (R30, v40 em diante).

### C1 — Delegação completa (testes e registro)

**Entrega:** proptest (R21) de Operations e leituras com agente contra o modelo puro da interseção (D1); registro em `docs/decisoes.md`; linha no CHANGELOG se algum teste achar diferença (e a correção, com teste antes).

**Testes de ataque:**
- Agente da pessoa P sem um grupo que P tem por grant: recusado.
- P perde o grant: o agente perde junto, na chamada seguinte.
- Delegação com grupo que P não tem: a criação é recusada (não escalar).
- `act` diferente do registrado: 401.

| Pronto quando | Como verificar |
|---|---|
| proptest de agente × modelo da interseção | `cargo nextest` (casos curtos); casos longos no `perf` |
| quatro testes de ataque acima | nomes no PR |
| verificação padrão | duas vezes seguidas |
| exemplo | `examples/bank` sem mudança (nenhum comportamento novo) |

### C2a — Confirmação síncrona na biblioteca

**Entrega:**
- migração 0018: `objects.version` (gatilho, sem backfill e sem ler tabela antiga dentro da transação, D-0107), `aprumo.confirmations`, `aprumo.confirmation_views`, `aprumo.confirmation_step_ups`, gatilho AP012, GRANTs e policies de RLS (app e workers da partição); formato com os dois revisores;
- `agents: confirm` no `define_operation!` e no `catalog!` (RV2-12), `confirmed_by` reservado como `via` (RV2-6), `display` com efeito (RV2-23);
- JCS mínimo e os dois hashes (RV2-11);
- `Executor::propose/confirm/reject/confirmation/pending_confirmations/confirmation_state` e `Outcome`/`ExecError` novos (RV2-13);
- a recusa estrutural continua no executor para `execute`; a entrada própria `propose`/`confirm` a ignora só para o que a confirmação cobre (RV2-6);
- tetos da RV2-14;
- `base explain` com "202 na chamada";
- desenho: §4.1 (tabela, proposta, versões, hashes, autoridade, Events), §3.1 (`display` com efeito), §12.1 (recusa no executor, entrada própria), B1 (`objects.version`, AP012).

**Testes de ataque (antes):**
- Agente propõe grant: `Outcome::Pending`, nada muda; a pessoa confirma: aplica, com `by_agent`, `granted_by` = quem confirma e o agente nos autores e no Event.
- Proposta do que seria recusado (403, 404, 409, 422, 429): o mesmo erro de sempre, nunca `Pending`.
- Alvo muda entre a proposta e a confirmação (inclusive só um Link novo numa ponta): 409 e cancelada.
- Object lido pela computação (não alvo) muda: 409 e cancelada.
- Catálogo muda (hash da declaração): cancelada.
- Delegação removida antes da confirmação: 404; removida e dada de novo: continua 404 (não ressuscita); renovada com os mesmos grupos: segue pendente.
- Pessoa B confirmando a confirmação de A: 404 idêntico (bytes). Id de outra raiz: 404 idêntico.
- Agente confirmando, rejeitando, listando ou lendo: 403.
- Quem confirma sem ler um Object que a computação leu: 404 idêntico.
- Input com campo que quem confirma não lê: 404 idêntico, nunca exibido.
- `display_hash` divergente: 409 `confirmation_stale` e cancelada.
- Confirmação vencida por `expires_at` (envelhecida pelo papel dono do banco, R27): 404.
- Gatilho AP012: `aprumo_app` e `aprumo_worker_<n>` não mudam colunas imutáveis nem voltam um estado final a `pending`.
- `execute` de agente em Operation `agents: confirm`: o mesmo erro de hoje; `an_agent_never_creates_structural_links` intacto.
- 51ª pendente do agente; 61ª criada na hora pela pessoa (dois agentes dela somando); 201ª do cargo: 429 com o corpo fixo de cada uma.
- `confirmed_by` no `context:` do app: não compila (trybuild); o executor grava por último.
- `agents: allow` em Operation estrutural (ou com aninhada estrutural): não compila, com culpado e conserto (trybuild).
- Alvo `reference` de tipo sem `display` numa Operation `agents: confirm`: não compila.
- `aprumo.confirmation.confirm` em `ops` de handler ou num `op!`: não compila; com `via == "handler"`: recusada.
- `Text` com bidi ou largura zero: marcado na visão.
- Lista × GET: proptest (R21).

| Pronto quando | Como verificar |
|---|---|
| migração 0018 e AP012 | `schema.rs`, `no_migration_after_0_2_scans_a_table_of_0_2` estendido, dois revisores no PR |
| API da RV2-13 | doc pública, trybuild, testes acima |
| `explain` com "202 na chamada" | snapshot do `explain` do bank |
| prova por mutação de cada guarda nova | lista no PR |
| verificação padrão | duas vezes seguidas |
| exemplo | `examples/bank/tests/execution.rs`: agente chama `appoint` → `Pending` sem mudança; `confirmation` mostra o conteúdo e o `display_hash`; a pessoa confirma; rejeitar; alvo mudado |

### C2b — Confirmação pela HTTP

**Entrega:**
- rotas da RV2-13 (tabela), com `confirmations` em `RESERVED_PREFIXES` e caso no trybuild;
- step-up preso à confirmação e lista de clientes de UI humana no `HttpSettings` (RV2-3);
- OpenAPI: 202 só nas Operations `agents: confirm`; schema do input por Operation no GET; valores dos tetos; snapshot atualizado;
- README: rotas, trecho `curl` de ponta a ponta, "Known limits" com os tetos e `CONFIRM_TTL`;
- desenho: §12.1 (step-up preso à confirmação, clientes de UI), §13 (rotas e status).

**Testes de ataque (antes):**
- Agente chama `appoint` pela HTTP: 202 `{confirmation, expires_at}`, nada muda; repetir com a mesma `Idempotency-Key`: o mesmo 202.
- Confirmação sem step-up recente: 401 `insufficient_user_authentication`, antes de olhar o id (o mesmo para id inexistente).
- Step-up anterior ao `created_at`, ou anterior ao GET que gerou o `display_hash`: 401.
- O mesmo `(pessoa, auth_time)` confirmando duas: a segunda dá 401.
- Token de pessoa de cliente fora da lista de UI: 403 em lista, GET, confirm e reject.
- `POST /r/{raiz}/confirmations` com uma lista: 404 (rota inexistente). Corpo de confirm que não é objeto com `display_hash`: 400.
- Rota de estado: o agente que propôs vê só `pending | closed` e o `seq` quando confirmada; outro agente ou pessoa: 404 idêntico.
- Status na ordem da RV2-13, bytes iguais entre os casos que quem chama não distingue (R2).

| Pronto quando | Como verificar |
|---|---|
| rotas, ordem dos status e corpos fixos | `examples/bank/tests/http.rs`, `crates/aprumo-axum/tests/http.rs` |
| `HttpSettings` com clientes de UI (sem `Default`, validado na partida) | teste de configuração |
| OpenAPI | snapshot sob CODEOWNERS |
| README com `curl` e "Known limits" | revisão de DX |
| verificação padrão | duas vezes seguidas |
| exemplo | `examples/bank/tests/http.rs`: o mesmo roteiro do C2a pela HTTP |

### C2c — Confirmação no worker e caixa por agente

**Entrega:**
- estado `awaiting_confirmation` do outbox (formato com os dois revisores), GRANTs e policy de partição do worker nas tabelas novas;
- todo efeito de handler que pede confirmação (estrutural de `causer`, `deliver` que exige confirmação) vira confirmação própria (RV2-2); a recusa `deliver_by_agent` sai;
- caixa por agente (RV2-1): exceção da pessoa delegante como única destinatária;
- `deliver_by_agent` das linhas da 0.3 fica final (RV2-20);
- `base check` dá erro para `RUN` que não veio do `define_handler!` (RV2-16);
- `base explain` com "confirmação no worker";
- desenho: §4.1 (sai o parágrafo "Até a confirmação existir"; entra a confirmação no worker), §5 (`awaiting_confirmation`, `principal_revoked` fica para o C5), §5.1 (caixa por agente).

**Testes de ataque (antes):**
- `a_deliver_of_a_system_handler_an_agent_woke_dies` e `a_deliver_an_agent_set_off_as_its_causer_dies` mantêm o **nome**; a asserção passa a ser "nada entregue **e** existe uma confirmação para X" (mais forte). `a_row_that_does_not_say_by_agent_still_knows_its_agent` idem.
- Agente cria Object; o `deliver` do handler `system` não sai, e surge uma confirmação para o `owner`; um membro confirma: entrega exatamente aos destinatários pedidos que leem.
- Entrega posta em marcha por agente só para a própria pessoa delegante: entra sem confirmação; com mais um destinatário: confirmação.
- Confirmada, o `do` roda de novo e pede outro conjunto: `skipped` `confirmation_changed`, nada sai.
- Confirmação do worker vencida: a linha morre `confirmation_expired`, com Event.
- `retry_handler` numa linha que virou confirmação: nunca executa o efeito direto (recusa em `awaiting_confirmation`; a `dead` `confirmation_expired` volta e gera confirmação nova).
- Linha `dead` `deliver_by_agent` da 0.3: `retry_handler` recusa.
- Teto `MAX_AWAITING_CONFIRMATION` cheio: a linha espera com recuo até `CONFIRMATION_WAIT_CEILING`, sem gastar tentativa, e a confirmação conta no balde de quem causou, nunca no de quem confirma.
- Execução confirmada grava `by_agent` em toda linha; autoridade = retrato ∩ agora ∩ quem confirma.
- `HandlerRun` escrito à mão: `base check` falha (erro, R16b).

| Pronto quando | Como verificar |
|---|---|
| `awaiting_confirmation`, GRANTs e RLS | `schema.rs`, `isolation.rs` (só acrescentar), dois revisores |
| testes da caixa com nome mantido | `tests-guard` sem remoção |
| `base check` do `HandlerRun` | teste de CLI |
| verificação padrão | duas vezes seguidas |
| exemplo | `examples/sales`: handler que entrega, posto em marcha por agente, vira confirmação |

### C3 — `by_agent` como `Tainted`
- D5, com a forma da API decidida pelos dois revisores.
- **Testes de ataque (do atacante):** cópia por pessoa de um valor escrito por agente segue `Tainted` (os autores vão junto); valor com 17 autores (`many`): `Tainted`; valor sem proveniência gravada: `Tainted`; alvo por `unique(lookup)` sobre atributo de agente: `Tainted`, e a confirmação mostra a proveniência.
- PR separado da R1 aberto para o dono (D5), sem merge.
- Desenho: §5 (`Tainted` por `by_agent`).

| Pronto quando | Como verificar |
|---|---|
| regra de `Tainted` da D5 | testes acima, prova por mutação |
| forma da API | dois revisores no PR |
| PR da R1 aberto | link no diário |
| verificação padrão e exemplo | duas vezes; `examples/sales` compila com a forma nova |

### C4 — `access` por agente atrás de feature
- D6, com testes nos dois estados da feature e o passo novo no `ci.yml`.
- `examples/bank`: `freeze` passa a `agents: never` (CHANGELOG mostra o `agents: confirm` com a feature).

| Pronto quando | Como verificar |
|---|---|
| desligada: não compila (trybuild); `explain` e OpenAPI | trybuild, snapshots |
| ligada: `agents: confirm`, step-up de quem confirma quando o `access` libera `sensitive` | testes com a feature, passo do CI |
| verificação padrão e exemplo | duas vezes; bank nos dois estados |

### C5 — Revogação de principal
- D7. O estado `revoked` passa pelos dois revisores.
- Desenho: §7 (revogação, restaurar com dois humanos), §12.1 (409 para principal revogado).

**Testes de ataque:**
- Depois de revogar, nenhuma requisição do principal ou dos agentes dele passa (na chamada seguinte, R8).
- Confirmações pendentes viram 404 e ganham Event de cancelamento.
- Handlers agendados dele não disparam; linha do outbox dele morre `principal_revoked`.
- `delegation.give`, `role.give`, grant, `cedar_attr`, `identity.add` para revogado: 409.
- Restaurar não devolve nada; quem restaurou não liga a identidade seguinte (403); outro humano liga, com "não escalar".
- Revogação do último admin: recusada.
- Revogação com mais de `MAX_REVOKE_LINKS` Links: cada lote abaixo de 1,5 s (R22, job `perf`).

| Pronto quando | Como verificar |
|---|---|
| D7 inteira | testes acima |
| `revocation_effects` | teste de biblioteca |
| verificação padrão e exemplo | duas vezes; teste no bank |

### C6 — Revisão final e preparo da 0.4
Formato do L5: quatro revisores; versão 0.4.0; parada da tag.
- `HOLIDAY_WARN_DAYS` = 90: o `base check` avisa quando a última data de feriado de um calendário está a menos disso (aviso, não brecha, R16b; RV2-28).
- **CHANGELOG, lista obrigatória (RV2-27):**
  - migração 0018 e o que ela lê (nada de tabela antiga dentro da transação);
  - varredura das confirmações (`CONFIRMATION_RETENTION`) e a linha de `aprumo.confirmations.input` no `SHRED_INVENTORY` da 0.6;
  - grupo `aprumo.confirmations_own` num `define_role!` (passo de migração);
  - `agents: confirm`, antes/depois de `open`, `appoint`, `dismiss` (bank) e `freeze` (`agents: never`, ou `agents: confirm` com `confirm-access`);
  - `display` com efeito;
  - `Outcome` (enum) e `ExecError` (`#[non_exhaustive]`), com o caminho de migração;
  - `deliver_by_agent` saindo, e a consulta para o operador listar as linhas `dead` `deliver_by_agent` antes de atualizar;
  - `HandlerRun` conferido pelo `base check`;
  - 409 de principal revogado;
  - feature `confirm-access`;
  - `confirmed_by` reservado e os campos novos do Event;
  - prefixo `confirmations` em `RESERVED_PREFIXES`;
  - `HttpSettings` com a lista de clientes de UI;
  - snapshot do OpenAPI;
  - README que prometia `define_agent!` na 0.4: passa para 0.9.

| Pronto quando | Como verificar |
|---|---|
| quatro revisores sem bloqueador | PR |
| CHANGELOG com a lista acima | revisão de DX |
| verificação padrão e exemplos | duas vezes |

---

## Pendências
- Etiquetas de leitores e autores, `define_agent!`, `processor: llm`, `classify`, `agent_confirm: off`, e "grant que amplia audiência de algo escrito por agente pede confirmação": 0.9.
- `deliver` por e-mail e `call` pedem confirmação quando existirem (0.8), pela mesma D2. Os testes do rascunho com `deliver(email)` (RV-1, RV-8) foram reescritos com efeitos que existem na 0.4 (caixa e estrutural); o caso de e-mail é da 0.8.
- Da 0.3 (D-0096), revista pela RV2-1: a caixa decide o envelope fora do Cedar (dono + `aprumo.inbox_own`). Isso **bloqueia a chegada de agentes à caixa**: na 0.4 o agente continua com 403 na própria caixa e nas rotas da caixa, e `aprumo.message.read`/`archive` não aceitam agentes. Modelar `aprumo.Message` no Cedar antes de liberar (plano 0.9).
- Da 0.3 (D-0100): handler de `<Link>.created` que alcance só o Link do seu Event: vai para a 0.5 (E4, Operations sobre Link), com uma linha no plano dela (RV2-28).
- Da 0.3 (D-0105): resolvida pela RV2-1/RV2-2 (confirmação no lugar de `deliver_by_agent`, C2c).
- Da 0.3 (D-0108): resolvida pela RV2-16 (erro do `base check`, C2c).
- Bucket `write` contando as propostas (RV-5): 0.7, com o mecanismo único de limite.
- RAR (RFC 9396, `authorization_details` com o id da confirmação) no step-up: depois da 0.4, opcional.
- Participações em equipe removidas na revogação (RV-6): 0.5, com as equipes.
- `CONFIRM_TTL` menor pedido pelo app: não na 0.4 (desenho fixa 24 h).
- Renomear as Operations estruturais antigas (`role.give`, `grant.renounce`, `identity.add`, `delegation.give`) para `aprumo.*`: 1.0 (API estável), com caminho de migração (RV2-30).
- RV-9 e `owner` para si em Object criado pela mesma Operation: perguntas ao dono (RV2-15, RV2-21).

---

## Decisões da revisão do rascunho (rodada 1)

Histórico. Cada item tem a nota de onde foi revisto pela RV2.

- **RV-1. A cadeia inclui handlers de qualquer `as`.** *(Substituída pela RV-8 e pela RV2-2; o teste com `deliver(email)` foi reescrito com a caixa, RV2-26.)*
  - Efeito externo (`deliver` não interno, `call`) ou estrutural de um handler `system`, cujo Event causador tenha sido gerado por agente, vira confirmação do `owner` do handler.
  - **Teste:** um agente cria Object; o handler `system` com `deliver(email)` responde 202 e nada sai.
- **RV-2. A confirmação prende o que foi exibido.** *(Mantida; completada pela RV2-3, RV2-8 e RV2-11.)*
  - O `GET` devolve `display_hash` = SHA-256 (JCS) de tudo o que mostrou: ids resolvidos (inclusive por `unique`), endereços reais, versões de alvos **e de destinatários**.
  - O `POST confirm` exige esse `display_hash`; divergiu, 409 e cancela.
  - Os efeitos assíncronos da cadeia (handlers no worker) carregam o conjunto confirmado e conferem de novo antes de agir; se divergiu, não agem (`skipped`).
- **RV-3. Autoridade na confirmação:** exige as duas ao mesmo tempo. *(Mantida, menos o terceiro ponto: a recusa estrutural fica no executor, não num `forbid` Cedar, RV2-6.)*
  - **A do agente no momento** (D1, o teto que ele tinha).
  - **A de quem confirma**, que é quem conta para "si mesmo", "não escalar" e step-up.
  - O `forbid` da base "agente não faz estrutural" passa a ler `context.confirmed_by`, e só é satisfeito com humano presente.
  - Isso substitui as duas formulações da D3 e da 0.9 D4.
- **RV-4. Modo exigido de quem confirma:** o mesmo modo que a Operation declara para cada alvo. *(Mantida; completada pela RV2-9 e RV2-23.)*
  - Alvo `reference` mostra só os campos `display`.
  - Alvo `read` exige `read`.
  - Continua valendo: nada do input fica oculto de quem confirma.
- **RV-5. Teto de propostas:** *(revista pela RV2-14: tetos completos; o bucket `write` vai para a 0.7.)*
  - `MAX_PENDING_CONFIRMATIONS = 50` por agente e por pessoa; acima disso, 429;
  - cada proposta conta no bucket `write`.
- **RV-6. Revogação de verdade.** *(Revista pela RV2-19: restaurar não devolve nada e pede dois humanos; equipes na 0.5.)*
  - `principal.revoke` põe o principal no estado `revoked`, que bloqueia `identity.add` (409); só `aprumo.principal.restore` (`sensitive`, step-up) desfaz.
  - O revoke também remove os grants recebidos, as participações em equipe (0.5) e os Links `cedar_attr` que apontam para ele.
  - O revoke segue "não escalar" e a trava do último admin.
- **RV-7. Nomes da base:** `aprumo.confirmation.confirm`, `aprumo.confirmation.reject`, `aprumo.principal.revoke`. Rotas sob `/r/{raiz}/confirmations`, com `confirmations` entrando nos prefixos reservados (R17) e caso no trybuild. *(Mantida; a inconsistência com os nomes estruturais antigos está na RV2-30.)*

## Decisões da revisão do rascunho (rodada 2)

- **RV-8. Handler `system` reagindo a Event de agente** (substitui o teste da RV-1): *(estendida ao `causer` pela RV2-2; o teste usa a caixa, RV2-26.)*
  - a Operation do agente executa normalmente;
  - no worker, o efeito externo ou estrutural do handler vira uma confirmação do `owner` do handler;
  - autoridade na confirmação = retrato reduzido do agente (gravado em `authority_snapshot`) ∩ quem confirma;
  - o 202 síncrono vale só para a cadeia `causer`, conhecida na chamada.
  - **Teste:** agente cria Object; o `deliver(email)` do handler `system` não sai, e surge uma confirmação para o `owner`.
- **RV-9. Handler `system` com Operation estrutural em `ops`** (promessa da 0.3 RV-8): passa a compilar, e todo efeito estrutural dele vira confirmação de um membro humano do `owner`, com step-up, qualquer que seja o causador. *(Não entra na 0.4: relaxa o §5 e remove casos de trybuild sob CODEOWNERS; pergunta ao dono, RV2-15.)*

---

## Decisões da revisão (rodada 1, passo 2 do roteiro)

Três revisores independentes (executor, atacante, usuário do framework) leram o plano. Cada item: a dúvida, a escolha, o porquê. Decisões em `docs/decisoes.md` D-0130 a D-0151.

### Bloqueadores

- **RV2-1. Caixa interna por agente** (D-0130).
  - **Dúvida:** a D2 deixava a caixa interna fora da confirmação; a pendência D-0105 e o §4.1 ("a 0.4 troca a recusa pelo rascunho", "até para a caixa interna") dizem o contrário.
  - **Escolha:** o desenho vence. Entrega na caixa posta em marcha por agente vira confirmação, exceto quando o único destinatário pedido é a própria pessoa delegante (essa entra sem confirmação). Os testes `a_deliver_of_a_system_handler_an_agent_woke_dies` e `a_deliver_an_agent_set_off_as_its_causer_dies` mantêm o nome (renomear é parada); a asserção vira "nada entregue e existe uma confirmação para X" (mais forte). Agentes seguem com 403 na própria caixa e nas rotas da caixa (R1); a D-0096 passa a "bloqueia a chegada de agentes à caixa" (pendência posterior); `aprumo.message.read`/`archive` sem agentes. A caixa **não** ganha action de gestor no Cedar.
  - **Por quê:** desenho §4.1 e §5.1 (ordem de autoridade), R1, parada 5 (nome de teste), decisão do dono nesta revisão.
- **RV2-2. Efeitos de handler viram confirmação no worker** (D-0131).
  - **Dúvida:** o 202 síncrono cobria a cadeia `causer`, que só roda no worker.
  - **Escolha:** o 202 cobre só a Operation e as aninhadas. Todo efeito de handler (`causer` ou `system`) que pede confirmação (estrutural, `deliver` que exige confirmação, `access`) vira, no worker, uma confirmação própria (RV-8 estendida ao `causer`). A linha fica em `awaiting_confirmation`, com teto escrito (`MAX_AWAITING_CONFIRMATION`), contado no balde de quem **causou**, nunca de quem confirma; no teto a linha espera com recuo (até `CONFIRMATION_WAIT_CEILING`), sem gastar tentativa, e não morre. Confirmada, volta a `pending`; o worker roda o `do` de novo, compara com o conjunto confirmado e age, ou fica `skipped` (`confirmation_changed`). Vencida: `dead` `confirmation_expired`. Execução confirmada: ator = agente (`on_behalf_of` P), autoridade = retrato ∩ estado atual ∩ quem confirma, `by_agent` em toda linha gravada. Revogar o agente ou a delegação, ou P perder o grant, cancela; a confirmação fica presa ao id do Link de delegação. GRANTs e policy de partição do worker nas tabelas novas.
  - **Por quê:** desenho §4.1 (reexecuta e reautoriza; autoridade reduzida propaga), §5 (execução no worker), R1, R8, decisão do dono. O C2c atualiza o desenho (R30).
- **RV2-3. Step-up preso à confirmação** (D-0132).
  - **Dúvida:** um step-up recente qualquer confirmava qualquer coisa dentro da janela.
  - **Escolha:** o `POST confirm` exige `auth_time` posterior ao `created_at` da confirmação **e** ao GET que gerou o `display_hash` (`aprumo.confirmation_views.shown_at`); cada `(principal, auth_time)` confirma uma só (`aprumo.confirmation_step_ups` guarda o último consumido; exige maior). `HttpSettings` ganha a lista explícita (sem `Default`, validada na partida) de clientes de UI humana (`azp`/`client_id`): só eles usam as rotas de quem confirma; token de pessoa de outro cliente nunca confirma (403). RAR (RFC 9396) fica como pendência. GET sem step-up.
  - **Por quê:** desenho §12.1 ("step-up só interativo do humano"), §4.1, R1, R13, R18. Completa o desenho, mais restritivo: o C2b atualiza o §12.1 (R30).
- **RV2-4. A proposta roda a Operation inteira** (D-0133).
  - **Escolha:** roda com a autoridade do agente numa transação desfeita, ignorando só a recusa "agente não faz estrutural" para os efeitos que a confirmação cobre; o que seria 403/404/409/422/429 dá o mesmo status de sempre, nunca 202.
  - **Por quê:** "nunca 202 para o que é proibido" (D3 do rascunho), R2, R1.
- **RV2-5. Versão do Object** (D-0134).
  - **Escolha:** coluna `objects.version` incrementada por gatilho em todo UPDATE, nula até a primeira escrita, sem backfill (D-0107); criar ou remover Link incrementa as duas pontas. `target_versions`, `read_versions` e `display_hash` usam isso. O `op_hash` inclui o hash da declaração da Operation (e do handler); catálogo mudado cancela. O C2a confere que AP005/AP010 não olham `version` (se olharem, só a exceção da coluna, com os dois revisores). Formato persistido: dois revisores no marco.
  - **Por quê:** desenho §4.1 ("presa ao hash da Operation e às versões dos alvos"), B1 (nenhuma varredura na migração), R10, R11.
- **RV2-6. A recusa estrutural fica no executor** (D-0135).
  - **Escolha:** não é `forbid` Cedar (revê o terceiro ponto da RV-3). Entrada própria `propose`/`confirm`; `execute` continua recusando o agente com o mesmo erro; `an_agent_never_creates_structural_links` intacto. `confirmed_by` é reservado como `via`: o `context:` do app não o declara (macro e `catalog!`, trybuild) e o executor o grava por último.
  - **Por quê:** R1, parada 5 (testes antigos), R13, desenho §12.1.
- **RV2-7. Confirmações em tabela** (D-0136).
  - **Escolha:** tabela, não Objects (precedente D-0096), com as colunas da D3. Gatilho AP012 (padrão AP010): `op`, `input`, `self_ref`, `op_hash`, `agent`, `on_behalf_of`, `authority_snapshot` (e tipo, linha do outbox, versões, `created_at`, `expires_at`) imutáveis; estado só de `pending` para um final; a regra vale para todo papel menos o dono do banco (testes envelhecem por ele, R27). `SELECT ... FOR UPDATE` e troca de estado na transação da Operation; chave de idempotência do efeito derivada do id. Retenção `CONFIRMATION_RETENTION` (30 d); o `input` guarda dado de titular, então entra no `SHRED_INVENTORY` (linha no plano 0.6). Lista: read model `aprumo.confirmations_pending`, decidido pela base; grupo explícito `aprumo.confirmations_own` num `define_role!` (R13; o `catalog!` exige quando há `agents: confirm` ou handler com `deliver` e Operation com agentes; passo de migração no CHANGELOG); por cargo, membros atuais conferidos na hora; agentes: 403 na lista e no GET. Lista e GET concordam (R21).
  - **Por quê:** R11, R13, R21, regra do roteiro (`SHRED_INVENTORY`), desenho §4.1. O C2a completa o desenho (§5.1 passa a aceitar dois nomes `aprumo.*` num cargo; B1 com AP012).
- **RV2-8. Destinatários mostrados e travados** (D-0137).
  - **Escolha:** são os **pedidos** pelo handler, nunca os filtrados. O filtro continua na entrega.
  - **Por quê:** mostrar os filtrados reabriria o oráculo da D-0093 (quem confirma aprenderia o que um terceiro lê); R7, desenho §5.1.
- **RV2-9. Quem confirma lê tudo o que a computação leu** (D-0137).
  - **Escolha:** `uses` com `read` do handler e da Operation, aninhadas e Objects atravessados por caminhos, além de alvos e destinatários; senão, 404 idêntico.
  - **Por quê:** desenho §4.1 ("conteúdo inteiro"), §12 (caminho lê o que atravessa), R2.
- **RV2-10. Event e `granted_by`** (D-0138).
  - **Escolha:** o Event da Operation confirmada ganha os campos `aprumo.confirmation` e `aprumo.confirmed_by`, sem mudar o formato da cadeia. O `granted_by` de um grant confirmado é quem confirma; o agente fica entre os autores e no Event.
  - **Por quê:** R6 (Events não mentem sobre quem fez), R10, desenho §3.2 (`granted_by`), §4.1.
- **RV2-11. Hashes** (D-0134).
  - **Escolha:** JCS mínimo próprio (sem dependência nova; só inteiros, recusa ponto flutuante), domínios `aprumo/confirmation/v1` (`op_hash`) e `aprumo/confirmation/display/v1` (`display_hash`); o `display_hash` cobre o input canônico inteiro.
  - **Por quê:** R24, R27 (domínio versionado), R12.
- **RV2-12. `agents: confirm` explícito** (D-0139).
  - **Escolha:** numa Operation cuja cadeia síncrona (ela e aninhadas) pede confirmação, `agents: allow` deixa de compilar e passa a exigir `agents: confirm`; o `confirm: human` do rascunho vira essa mesma chave. Erro do `catalog!` com culpado (Link, atributo `access`, aninhada) e conserto; trybuild; CHANGELOG antes/depois (bank `open`, `appoint`, `dismiss`; `freeze`, ver C4).
  - **Por quê:** R13, R16, regra do roteiro (CHANGELOG de sintaxe). Muda API (0.x, caminho no CHANGELOG).
- **RV2-13. API Rust e HTTP fixadas** (D-0140).
  - **Rust (C2a):**
    - `#[non_exhaustive] pub enum Outcome { Done { event: u64, created: Option<u128> }, Pending { confirmation: ConfirmationId, expires_at: SystemTime } }`; `ExecError` passa a `#[non_exhaustive]`, com variantes `ConfirmationStale`, `TooManyConfirmations(ConfirmationLimit)`.
    - `Executor::propose(client, root, caller, self, &input) -> Result<Outcome, ExecError>` (devolve `Done` quando nada pede confirmação); `confirm(client, root, caller, id, display_hash) -> Result<Outcome, ExecError>` (`Done`; no tipo `worker`, `event` é o do `aprumo.confirmation.confirmed`); `reject(client, root, caller, id) -> Result<u64, ExecError>`; `confirmation(client, root, caller, id) -> Result<ConfirmationView, ExecError>` (com `display_hash`; grava `shown_at`); `pending_confirmations(client, root, caller, cursor) -> Result<Page<ConfirmationRow>, ExecError>`; `confirmation_state(client, root, caller, id) -> Result<ConfirmationState, ExecError>`.
  - **HTTP (C2b):** ids como UUID texto, `expires_at` RFC 3339, `seq` como string (R12).

    | Rota | Quem | Corpo | Sucesso | Recusas, nesta ordem |
    |---|---|---|---|---|
    | `POST /r/{raiz}<rota>` (a da Operation `agents: confirm`) | agente | input; `Idempotency-Key` | `202 {"confirmation","expires_at"}` | as da Operation (nunca 202) → 429 dos tetos |
    | `GET /r/{raiz}/views/aprumo.confirmations_pending` | pessoa, cliente de UI, `aprumo.confirmations_own` | `cursor` | 200 página | 401 → 403 → 400 |
    | `GET /r/{raiz}/confirmations/{id}` | quem pode confirmar, cliente de UI | — | 200 conteúdo + `display_hash` | 401 → 403 → 404 |
    | `POST /r/{raiz}/confirmations/{id}/confirm` | quem pode confirmar, cliente de UI, step-up | `{"display_hash"}`; `Idempotency-Key` | `200 {"event","created"}` | 401 → 403 → 400 → 401 step-up recente (antes de olhar o id) → 404 → 401 step-up preso (RV2-3) → 409 genérico (alvo, leitura, catálogo, destinatário revogado) → 409 `confirmation_stale` → status da reexecução |
    | `POST /r/{raiz}/confirmations/{id}/reject` | quem pode confirmar, cliente de UI | — ; `Idempotency-Key` | `200 {"event"}` | 401 → 403 → 404 |
    | `GET /r/{raiz}/confirmations/{id}/state` | o agente que propôs | — | `200 {"state": "pending"\|"closed", "event"?}` | 401 → 404 |

  - **Estados da reexecução no confirm:** sucesso → `confirmed`; 403/409/422 da reexecução → `failed`, com o mesmo status; 429 do outbox ou falha transitória → segue `pending` (429 ou 503), sem mudar estado. `confirmation_stale` só fala do que já foi mostrado a quem confirma (R7).
  - **Corpos fixos dos 429 novos:** `too_many_pending_confirmations`, `too_many_confirmations`, `too_many_role_confirmations`.
  - **Events:** `aprumo.confirmation.requested`, `.confirmed`, `.rejected`, `.cancelled`, `.expired` (este só do tipo `worker`). Expiração calculada na consulta (404 idêntico, sem Event); cancelamento com Event nos atos explícitos.
  - **OpenAPI:** 202 só nas Operations `agents: confirm`; o schema do input por Operation no GET (`oneOf` por `op`); os tetos.
  - **Por quê:** R2, R12, R13, R16, R17, desenho §12 e §13. Muda API pública: dois revisores no C2a e no C2b.
- **RV2-14. Tetos** (D-0141).
  - **Escolha:** `MAX_PENDING_CONFIRMATIONS` (50, por agente e por pessoa representada), `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR` (60, criadas, por pessoa representada; os agentes dela somam nela; contador em transação curta separada), `MAX_PENDING_CONFIRMATIONS_PER_ROLE` (200), `MAX_AWAITING_CONFIRMATION` (50), `CONFIRM_TTL` (24 h; o app **não** baixa na 0.4), `CONFIRMATION_RETENTION` (30 d), `CONFIRMATION_WAIT_CEILING` (1 h). O bucket `write` vira pendência da 0.7. Valores no README "Known limits" e no OpenAPI.
  - **Por quê:** R14, desenho §0 (nenhum limite invisível), §4.1 (TTL 24 h), regra do roteiro (contadores em transação separada).

### Importantes

- **RV2-15. RV-9 não entra na 0.4** (D-0142).
  - **Escolha:** handler `system` com estrutural em `ops` relaxa o §5 e remove casos de trybuild sob CODEOWNERS: parada 5 não prevista. Vira pergunta "Para o dono"; `sensitive` em `system` continua proibido.
  - **Por quê:** parada 5, R1.
- **RV2-16. `HandlerRun` escrito à mão** (D-0143).
  - **Escolha:** não selar (quebraria testes de ataque que montam `HandlerRun` à mão); o `base check` dá **erro** (R16b) para `RUN` que não veio do `define_handler!`. No C2c.
  - **Por quê:** R16b, parada 5 (não mexer em teste de ataque), R1.
- **RV2-17. `Tainted` por `by_agent`** (D-0144). A regra da D5 (origem `by_agent`, autor `Agent`, `many`/desconhecido: falhar fechado; alvo por `unique(lookup)` sobre atributo de agente). Forma da API no C3 com dois revisores; testes do atacante no C3.
  - **Por quê:** R1, desenho §5 (`Tainted`), §4.1.
- **RV2-18. PR da R1** (D-0144). O plano descreve a substituição do texto (D5); é parada 5, fica aberto para o dono; não é feito neste PR.
  - **Por quê:** parada 5 (o Claude Code não muda as próprias regras).
- **RV2-19. Revogação** (D-0145). A D7: biblioteca (`revocation_effects`, não CLI, R18); 409 para dar algo a revogado; restaurar não devolve nada e a identidade seguinte pede outro humano (a forma mais restritiva das duas sugeridas); cancela confirmações e o worker confere na hora (`principal_revoked`) sem varrer o outbox; lotes de `MAX_REVOKE_LINKS`; estado `revoked` com dois revisores; equipes na 0.5; só biblioteca (rota futura com prefixo novo).
  - **Por quê:** R1, R6, R8, R14, B1 (lotes ≤ 5 s), desenho §7, §12.1.
- **RV2-20. Linhas `deliver_by_agent` da 0.3** (D-0146).
  - **Escolha:** o código passa a tratá-las como finais (`retry_handler` recusa, como as `BORN_DEAD`), sem migração que leia o outbox (D-0107); o CHANGELOG traz a consulta para o operador listá-las antes de atualizar.
  - **Por quê:** uma linha antiga que voltasse geraria uma confirmação de algo velho; R1, B1.
- **RV2-21. `owner` para si em Object criado pela mesma Operation** (D-0142).
  - **Escolha:** por agente, pede confirmação a cada pedido (é estrutural; ex.: bank `open`). Relaxar é parada 5: pergunta "Para o dono". O plano documenta que é esperado e o `base explain` avisa na Operation.
  - **Por quê:** desenho §12.1 (nenhum agente cria Link estrutural), parada 5.
- **RV2-22. `confirm-access`** (D-0147). Passo no `ci.yml` com `--features confirm-access`; desligada, `agents: allow`/`confirm` em Operation que escreve `access` é erro de compilação; `explain` e OpenAPI nos dois estados (D6).
  - **Por quê:** R16b, R13, parada 5 (decisão do dono atrás de feature).
- **RV2-23. `display` com efeito** (D-0148). Hoje aceito e ignorado; passa a valer. Operation `agents: confirm` com alvo `reference` de tipo sem atributo `display`: erro do `catalog!`. Principal mostrado pelo id (a UI resolve; a doc diz).
  - **Por quê:** RV-4, R13, R16.
- **RV2-24. Agente por cargo pela HTTP: não na 0.4** (D-0149). Só biblioteca; token de agente por cargo é 0.9/0.10. **Por quê:** R1, R29.
- **RV2-25. Unicode e rejeitar** (D-0149). A visão marca `Text` com bidi ou largura zero (teste). `confirmation.reject`: só quem poderia confirmar; registra quem rejeitou. **Por quê:** R1, R6.
- **RV2-26. C1 como testes; "Pronto quando" em todo marco; exemplos; testes de e-mail** (D-0150). O C1 vira marco de testes (proptest, R21) e registro. Tabela "Pronto quando" em todos. O C2 exige o roteiro de ponta a ponta no `examples/bank` (`tests/execution.rs`, `tests/http.rs`) e `curl` no README. Os testes da RV-1/RV-8 com `deliver(email)` (só 0.8) são reescritos com a caixa e o estrutural; e-mail na 0.8. O C2 foi dividido em C2a/C2b/C2c (marco grande demais, `docs/autonomia.md`).
  - **Por quê:** `docs/autonomia.md` (ciclo, dividir marco), R19, R21, R29.
- **RV2-27. CHANGELOG da 0.4** (D-0150): a lista obrigatória do C6. **Por quê:** regra do roteiro, parada 6 (caminho de migração).
- **RV2-28. Itens da D-0100 sem marco** (D-0151). `HOLIDAY_WARN_DAYS` = 90 no C6 (aviso barato, já há `last_holiday` no `explain`); `<Link>.created` só com o seu Link vai para a 0.5 (E4, Operations sobre Link), com linha no plano dela. **Por quê:** R14, R16b, R29.

### Menores

- **RV2-29. Menores** (D-0151).
  - "Duas confirmações na mesma requisição": um status só, 404 (`POST /r/{raiz}/confirmations` não existe); corpo que não é objeto: 400, em teste separado.
  - `aprumo.confirmation.confirm` não aparece em `ops` nem em `op!` (não compila), e `via == "handler"` a recusa.
  - Confirmação vencida por `expires_at` (envelhecida pelo papel dono, R27): 404. Id de outra raiz: 404.
  - `retry_handler` de linha que virou confirmação nunca executa o efeito direto.
  - Renovação de delegação com os mesmos grupos não cancela pendências (D3).
  - Objetivo sem "cliente MCP": na 0.4, agente externo usa HTTP com token `act`; MCP é 0.9.
  - `base explain` separa "202 na chamada" e "confirmação no worker".
  - 202 guardado pela idempotência relê o `expires_at` da linha.
  - Resíduo do Event `aprumo.confirmation.requested` no `seq` da raiz documentado como o do B1 da 0.3 (o número depende só do que o agente pediu).
  - A `provenance` do input é sempre de quem chamou: a visão mostra a dos alvos lidos.
- **RV2-30. Nomes `aprumo.*` × estruturais atuais** (D-0151). As Operations novas usam `aprumo.*` (regra do roteiro); as estruturais da 0.1/0.2 (`role.give`, `role.take`, `grant.renounce`, `identity.add`, `identity.remove`, `delegation.give`, `delegation.take`) ficam como estão na 0.4 (renomear muda nomes de Event já gravados e API publicada); inconsistência registrada, renome na 1.0 (API estável) com caminho de migração. **Por quê:** R10, parada 6, regra de decisão 3.4 (muda menos o que já está publicado).

### Para o dono (no `docs/diario.md`)
- RV-9 (RV2-15).
- `owner` para si em Object criado pela mesma Operation, por agente, sem confirmação (RV2-21).
- PR da R1 (D5), quando o C3 o abrir.
- Feature `confirm-access` (D6).
- Tag `v0.3.0` (parada 1): nenhum merge de código da 0.4 antes dela.
- R27 (D-0066), que segue aberta.
