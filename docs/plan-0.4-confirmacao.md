# aprumo — 0.4: confirmação humana e agentes externos

**Objetivo:** um agente externo (LLM do app ou script, chamando a API HTTP com token de agente, `act`, RFC 8693) delegado por uma pessoa faz tudo o que a delegação permite. O servidor MCP é da 0.9.
- O que é estrutural, e o que sai para fora (`deliver`, inclusive para a caixa interna e para a própria pessoa delegante; `call` a partir da 0.8), passa por **confirmação humana**.
- O resto fica marcado `by_agent` e chega `Tainted` a quem ler.

**Desenho:** §4.1 (confirmação, precisões finais), §5 (proveniência), §5.1 (caixa), §7 (revogação), §12.1 (agente nunca estrutural sem humano; step-up).

**Fora da 0.4:** o agente executado pela própria base (`define_agent!`, etiquetas de leitores e autores, `processor: llm`, `classify`, `agent_confirm: off`) fica para a 0.9, porque depende de `call` (0.8). Token HTTP de agente **por cargo** também (0.9/0.10): na 0.4 o agente por cargo existe só pela biblioteca.

**Pré-requisito:** 0.3 publicada. Nenhum merge de código da 0.4 antes da tag `v0.3.0` (parada 1); até lá, só branches empilhados.

Vale o `docs/autonomia.md`. O prefixo de branch é `c<N>-<nome>`.

> **Como ler:** o corpo (D1..D7, marcos, pendências) já está coerente com as seções **"Decisões da revisão (rodada 1, passo 2 do roteiro)"** (RV2-1 a RV2-30, D-0130 a D-0151) e **"(rodada 2, passo 2 do roteiro)"** (RV3-1 a RV3-19, D-0152 a D-0161) e **"(rodada 3, final)"** (RV4-1 a RV4-16, D-0162 a D-0171), no fim. As seções "Decisões da revisão do rascunho" (RV-1 a RV-9) são o histórico do rascunho. Se algo divergir, vale a mais recente: **RV4 > RV3 > RV2**.

---

## Decisões já tomadas

### D1. Delegação completa (fecha a pendência do plano do núcleo)
- **Estado (RV2-26):** a interseção do §12.1 já está implementada na `main` (6c145a9): duas avaliações, grupos da delegação ∩ grupos da pessoa no momento, `forbid` do agente como `Agent`. O C1 vira marco de **testes e registro**: se um teste achar comportamento diferente do desenho, corrige com teste antes e uma linha no CHANGELOG.
- **Regra (§7 e §12.1):** `allow(agente como Agent, só os forbid da base) ∧ allow(pessoa com grupos = delegação ∩ grupos dela no momento, por cargo ou grant no Object) ∧ Operation em agents: allow | confirm ∧ tipo da pessoa em callers`.
- Valem também nas Operations aninhadas e na leitura (GET, listas, owner e aggregate seguem a 0.2).

### D2. Quando há confirmação (RV2-1, RV2-2, RV2-12)
Quem chama é agente (delegado ou, só pela biblioteca, por cargo) e algum efeito é de um destes tipos:
- **estrutural:** cria ou remove `grant`, `member_of` ou `cedar_attr`, ou, **para agentes**, é Operation que declara `writes_access: [campo, ...]` (RV3-1, RV4-1; só ela ganha o setter do campo `access`; em execução, `access_writes` não vazio sem `writes_access` que cubra o campo recusa **qualquer** ator); a de `access` só com a feature `confirm-access`, D6. Handler `system` mantém o critério de hoje (escreve tipo com atributo `access` = estrutural);
- **`deliver`, inclusive para a caixa interna:** toda entrega posta em marcha por agente vira confirmação, **inclusive** quando o único destinatário pedido é a própria pessoa delegante (RV2-1, D-0172: a exceção relaxaria a letra do §4.1, "`deliver` sempre pede confirmação" para agente externo; é pergunta ao dono, e até a resposta vale esta regra). A partir da 0.8, e-mail pela mesma regra;
- **`call`:** a partir da 0.8;
- **`agents: confirm` declarado:** o app pode marcar qualquer Operation assim (substitui o `confirm: human` do rascunho).

**Dois momentos, sempre separados (RV2-2):**
- **Na chamada (202):** a Operation e as **aninhadas**. Se alguma pede confirmação, a Operation precisa declarar `agents: confirm` (com `agents: allow` não compila, RV2-12), e a chamada do agente responde 202 sem efeito.
- **No worker:** todo efeito de handler (`as: causer` ou `system`) que pede confirmação vira, no worker, uma **confirmação própria** (RV-8 estendida ao `causer`). A Operation que acordou o handler já executou normalmente.
- O `base explain` mostra os dois separados: "202 na chamada" (Operation e aninhadas) e "confirmação no worker" (por handler e efeito).

### D3. A confirmação (RV2-4 a RV2-11, RV2-13, RV2-14)
- **Tabela `aprumo.confirmations`** (não Objects; precedente D-0096), colunas completas na RV2-7: tipo `sync | worker`, linha do outbox (no tipo `worker`), `op`, `input`, `self_ref`, `op_hash`, `target_versions`, `read_versions`, `recipients` (os pedidos), `effects` (o conjunto do worker), `agent`, `on_behalf_of`, `delegation` (id do Link de delegação), `owner_role`, `authority_snapshot`, `display_hash`, `confirmed_by`, `confirmed_at`, `rejected_by`, `created_at`, `expires_at`, `state` (`pending | confirmed | rejected | cancelled | expired | failed`). Imutável pelo gatilho AP012 (RV2-7).
- **Versão do Object (RV2-5, RV3-5):** coluna `objects.version`, gatilho `NEW.version := coalesce(OLD.version, 0) + 1` em todo UPDATE (ignora a versão que vier do app), nula até a primeira escrita (Object de antes da 0.4), sem backfill; criar ou remover Link incrementa só a ponta `from`, nunca pelos Links da base `aprumo.Message*`, e nunca em linhas de Principal, Role ou Message. Comparações com `IS NOT DISTINCT FROM`. `target_versions` e `read_versions` usam essa coluna. Formato: conferir com os dois revisores no PR do C2a.
- **Hashes (RV2-11):** `op_hash` = SHA-256 de `aprumo/confirmation/v1` ‖ JCS de `{op, self, input, decl}`, onde `decl` é o hash da declaração da Operation (e das aninhadas; no tipo `worker`, do handler). `display_hash` = SHA-256 de `aprumo/confirmation/display/v1` ‖ JCS de tudo o que o GET mostrou, com o input canônico inteiro. JCS mínimo próprio (sem dependência nova, R24).
- **A proposta (RV2-4):** a chamada do agente roda a **Operation inteira** com a autoridade dele numa transação que é desfeita no fim, ignorando só a recusa "agente não faz estrutural" e o step-up exigido por escrever `access` que libera Operation `sensitive` (RV3-7; esse step-up passa a valer para quem confirma), e só para os efeitos que a confirmação cobre. Toda proposta que passa do 403 de `confirmations_own` conta em `MAX_PROPOSALS_PER_PERSON_PER_HOUR` (por pessoa, todos os agentes dela somados), numa transação curta separada **antes** da execução desfeita: o 429 vem antes dos erros da Operation (RV4-3); `allocate` é desfeito junto (conferir no C2a). Numa Operation `agents: confirm`, se P (ou o cargo `owner`) não tem `aprumo.confirmations_own`, `propose` dá 403 antes de ler qualquer Object (RV3-8, RV4-13). O que seria 403/404/409/422/429 dá o mesmo status de sempre, nunca 202. Se passa, grava a confirmação numa transação nova (versões lidas na proposta, conferidas de novo na gravação; mudou no meio = 409 genérico) e responde `202 {"confirmation": "<id>", "expires_at": "<RFC 3339>"}`, com o Event `aprumo.confirmation.requested` (ids e `op`, sem input).
  - A `Idempotency-Key` do agente vale: repetir devolve o mesmo 202, com o `expires_at` relido da linha.
- **Quem confirma:**
  - agente delegado: só a pessoa que delegou;
  - agente por cargo (só biblioteca): qualquer membro **humano atual** do cargo dono, conferido na hora;
  - handler `system`: qualquer membro humano atual do `owner` declarado.
  - Em todos: tem o grupo `aprumo.confirmations_own` por cargo (RV2-7) e lê tudo o que a computação leu (RV2-9).
- **Confirmar** (`aprumo.confirmation.confirm`, `POST /r/{raiz}/confirmations/{id}/confirm`, corpo `{"display_hash": "<hex>"}`):
  - só pessoa, com step-up **preso a esta confirmação** (RV2-3); pela HTTP, só de um cliente da lista de UI humana;
  - step-up (RV3-9): `auth_time` (segundos inteiros) > `floor(shown_at)` da **primeira** vista desta confirmação com este `display_hash` por esta pessoa, e esta confirmação é a última que a pessoa viu antes de `auth_time`; consumo atômico do `auth_time` em `aprumo.confirmation_step_ups` (`UPDATE ... WHERE last_step_up IS NULL OR last_step_up < auth_time RETURNING`; nada devolvido = 401);
  - `SELECT ... FOR UPDATE` da confirmação; recalcula `op_hash` (catálogo mudou = cancela) e confere `target_versions`/`read_versions` (mudou = cancela, 409 genérico) e o `display_hash` (divergiu = cancela, 409 `confirmation_stale`); recalcula o **conjunto inteiro de efeitos resolvidos** (escritas, Links, aninhadas, ids de destino e argumentos) e compara com o da proposta; diferente = cancela, 409 genérico (RV4-2: cobre o filho novo que não mexe no pai). Só a reexecução no worker compara apenas os efeitos que pediram confirmação (RV3-5);
  - **reexecuta e reautoriza** a Operation inteira, na mesma transação que troca o estado: ator = o agente (`on_behalf_of` P), autoridade = a do agente agora (D1) ∩ a de quem confirma (RV-3), `by_agent` em toda linha gravada; quem confirma conta para "si mesmo", "não escalar" e `granted_by` (RV2-10);
  - a chave de idempotência do efeito deriva do id da confirmação;
  - o Event da Operation leva `aprumo.confirmation` e `aprumo.confirmed_by` (RV2-10).
- **Sem lote:** uma confirmação por requisição; `POST /r/{raiz}/confirmations` não existe (404).
- **Tetos (RV2-14, R14):** `MAX_PENDING_CONFIRMATIONS` = 50 (por agente e por pessoa representada), `MAX_PROPOSALS_PER_PERSON_PER_HOUR` = 120 (toda proposta que passa do 403 de `confirmations_own`, por pessoa; RV4-3), `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR` = 60 (criadas, por pessoa representada; os agentes dela somam nela), `MAX_PENDING_CONFIRMATIONS_PER_ROLE` = 200 (pendentes que um cargo confirma), `MAX_AWAITING_CONFIRMATION` = 50 (linhas do outbox esperando, por quem causou), `MAX_AWAITING_CONFIRMATION_PER_ROOT` = 500 (linhas `awaiting_confirmation` por raiz; essas linhas não contam em `MAX_PENDING_PER_ROOT`, RV3-6), `CONFIRM_TTL` = 24 h (o app não muda na 0.4; CHECK `expires_at = created_at + CONFIRM_TTL`; `created_at <= now()` no gatilho do INSERT, RV3-2, RV4-8), `CONFIRMATION_RETENTION` = 30 d, `CONFIRMATION_WAIT_CEILING` = 24 h de espera **total** de uma linha do worker por vaga, com recuo dobrando a partir de `RETRY_BASE` até `CONFIRMATION_WAIT_STEP_MAX` = 1 h por passo (RV3-6). Os tetos de pendentes contam só `state = 'pending' AND expires_at > now()`.
- **Cancelamento com Event** (`aprumo.confirmation.cancelled`) nos atos explícitos: delegação removida, ou renovada com grupos diferentes; agente sem o cargo; pessoa ou agente revogado (C5); P sem identidade ligada; alvo, leitura ou catálogo mudou (conferido no confirm). A renovação com **os mesmos grupos** (o mesmo Link, `ON CONFLICT ... DO UPDATE`) não cancela; remover e delegar de novo cria outro Link e não ressuscita nada (a confirmação fica presa ao id do Link de delegação).
- **Expiração:** calculada na consulta (`expires_at <= statement_timestamp()`): 404 idêntico ao de inexistente, sem Event. Só a confirmação do tipo `worker` ganha estado `expired` e Event `aprumo.confirmation.expired`, gravados pelo worker quando arrenda a linha no `expires_at` (a linha morre `confirmation_expired`).
- **Rejeitar** (`aprumo.confirmation.reject`): só quem poderia confirmar, sem step-up, grava `rejected_by` e o Event `aprumo.confirmation.rejected`.
- **Encerrada (confirmada, rejeitada, cancelada, `failed`), expirada, de outra raiz ou que quem chama não pode confirmar:** 404 idêntico ao de inexistente (repetir um confirm com a mesma `Idempotency-Key` devolve a resposta guardada).

### D4. O que a confirmação mostra (RV2-8, RV2-9, RV2-24, RV2-25)
- `GET /r/{raiz}/confirmations/{id}` devolve, para quem pode confirmar, o **conteúdo inteiro** do efeito:
  - `op`, o input completo e canônico;
  - os alvos com os atributos que quem confirma lê, pelo modo declarado (RV-4: alvo `reference` mostra só os atributos `display`; principal pelo id, com `iss` e rótulo do app; `sub` de terceiros só com `role_admin` (RV4-10); alvo Person é a exceção escrita do `display`, RV3-12);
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
- **Feature desligada (RV2-22, RV3-1):** `agents: allow` ou `agents: confirm` numa Operation que declara `writes_access` (ela ou uma aninhada) é **erro de compilação** do `catalog!`, com culpado e conserto ("use `agents: never`, ou ligue `confirm-access`"); o `base explain` mostra "agentes: nunca (escreve `access`; `confirm-access` desligada)" e o OpenAPI não tem 202 nela. **Ligada:** exige `agents: confirm`; o `explain` mostra "202 na chamada (escreve `access`)" e o OpenAPI, o 202.
- O `ci.yml` ganha um passo com `--features confirm-access` (só acrescentar).

### D7. Revogação de um principal (§7, RV-6, RV2-19)
Revogar uma pessoa ou um agente (`aprumo.principal.revoke`, `sensitive`, `role_admin`, só pela biblioteca na 0.4):
- põe o `aprumo.Principal` no estado `revoked` (formato persistido, dois revisores; sem mexer em `objects.version`, RV4-14) numa transação curta: a partir dela, nenhuma requisição do principal nem dos agentes dele passa (R8);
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
- `agents: confirm` no `define_operation!` e no `catalog!` (RV2-12), `confirmed_by` reservado como `via` (RV2-6), `display` com efeito e a exceção escrita para alvo Person (RV2-23, RV3-12);
- `writes_access: [campo, ...]` na Operation (RV3-1, RV4-1): só ela ganha o setter do campo `access`; decide o que é estrutural **só para agentes** (handler `system` mantém o critério de hoje; §5 e os trybuild `handler_access_*` sob CODEOWNERS não mudam); em execução, `access_writes` não vazio sem `writes_access` que cubra o campo recusa qualquer ator (num handler, `dead` `call_structural`); `creates: true` com atributo `access` no input exige `writes_access` dele (o `init` segue do app); action sobre atributo `access` não compila; conferir com os dois revisores no PR;
- `catalog!` exige `aprumo.confirmations_own` no cargo `owner` de todo handler `system` que pode gerar confirmação, e recusa `agents: confirm` em Operation com `reveals` ou `unique` sobre campo `personal` do input, com o porquê e o conserto (RV3-8, RV3-10, RV4-12; atributos de tipo na 0.6);
- CHECK `expires_at = created_at + CONFIRM_TTL`; no gatilho do INSERT (AP012): `created_at <= now()`, e pelos papéis do app e do worker `state = 'pending'` com `confirmed_by`, `confirmed_at` e `rejected_by` nulos; AP012 com as colunas da RV3-13, para todo papel, inclusive o dono; DELETE só pelo papel de limpeza, nunca de linha `pending` ou mais nova que `CONFIRMATION_RETENTION`; vistas e step-ups em cascata (RV3-2, RV4-8); `objects.version` com o gatilho que ignora tipos `aprumo.*` (RV4-14);
- JCS mínimo e os dois hashes (RV2-11);
- `Executor::propose/confirm/reject/confirmation/pending_confirmations/confirmation_state`; `execute` segue com o `struct Outcome` de hoje, `propose` devolve `#[non_exhaustive] pub enum Proposal { Done(Outcome), Pending { .. } }` e `confirm` devolve `Outcome` (RV4-11); `ExecError` `#[non_exhaustive]` (RV2-13, RV3-3; conferir com os dois revisores no PR);
- a recusa estrutural continua no executor para `execute`; a entrada própria `propose`/`confirm` a ignora só para o que a confirmação cobre (RV2-6);
- tetos da RV2-14;
- identidades na vista (`Executor::confirmation`): `iss`; `sub` de terceiros só para quem tem `role_admin` (RV4-10; entrega e teste no C2a, onde a vista é montada). O rótulo do app é função pura do `iss` (já no hash) e vem da configuração dos emissores: entrega e teste no C2b (D-0203, leitura L9 da `docs/c2a-proposta.md`);
- `base explain` com "202 na chamada";
- desenho (pendência de desenho do C2a, R30): §4.1 (tabela, proposta, versões, hashes, autoridade, Events), §3.1 (`display` com efeito e exceção de Person; `writes_access` no marcador `access`), §5: nada (RV4-1), §12.1 (recusa no executor, entrada própria), B1 (`objects.version`, AP012).

**Testes de ataque (antes):**
- Agente propõe grant: `Proposal::Pending`, nada muda; a pessoa confirma: aplica, com `by_agent`, `granted_by` = quem confirma e o agente nos autores e no Event.
- Proposta do que seria recusado (403, 404, 409, 422, 429): o mesmo erro de sempre, nunca `Pending`. `allocate` na proposta não gasta número (desfeito junto, RV3-10): `allocate` ainda não existe, o teste é pendência (D-0194, D-0209).
- Alvo muda entre a proposta e a confirmação (inclusive só um Link de saída novo): 409 e cancelada. Filho novo sob o alvo, sem mexer no pai, que muda os efeitos: 409 e cancelada (recalculo dos efeitos, RV3-5). Outro `op!` comum diferente não cancela.
- `objects.version`: Object de antes da 0.4 (versão nula) é comparado com `IS NOT DISTINCT FROM`; versão escrita pelo app é ignorada; Link novo não muda a ponta `to`, nem Principal, Role ou Message.
- Object lido pela computação (não alvo) muda: 409 e cancelada.
- Catálogo muda (hash da declaração): cancelada.
- Delegação removida antes da confirmação: 404; removida e dada de novo: continua 404 (não ressuscita); renovada com os mesmos grupos: segue pendente.
- Pessoa B confirmando a confirmação de A: 404 idêntico (bytes). Id de outra raiz: 404 idêntico.
- Agente confirmando, rejeitando, listando ou lendo: 403.
- Quem confirma sem ler um Object que a computação leu: 404 idêntico.
- Input com campo que quem confirma não lê: 404 idêntico, nunca exibido.
- `display_hash` divergente: 409 `confirmation_stale` e cancelada.
- Confirmação vencida: o teste insere, pelo papel do app em `begin_root`, uma confirmação com `created_at` no passado (precedente D-0056/D-0066; a R27 segue no item aberto em "Para o dono"): 404. `created_at` no futuro: o gatilho do INSERT recusa; `expires_at` diferente de `created_at + CONFIRM_TTL`: o CHECK recusa (RV3-2, RV4-8).
- Gatilho AP012: `aprumo_app` e `aprumo_worker_<n>` não mudam colunas imutáveis (inclusive `delegation`, `owner_role`, `recipients`, efeitos, `read_versions`) nem voltam um estado final a `pending`; `confirmation_views` só aceita INSERT; `confirmation_step_ups` só cresce (RV3-13).
- `execute` de agente em Operation `agents: confirm`: o mesmo erro de hoje; `an_agent_never_creates_structural_links` com as asserções intactas (só o `share` do fixture passa a `agents: confirm`, e o PR diz isso, RV3-16).
- `propose` quando P (ou o cargo `owner`) não tem `aprumo.confirmations_own`: 403, sem ler Object (RV3-8).
- (O teste da RV3-7, `propose` de Operation que escreve `access`, foi para o C4: contradição D6 × C2a, leitura L4 da `docs/c2a-proposta.md`, D-0190, D-0209.)
- Proposta N+1 na hora dá 429 `too_many_proposals` mesmo depois de N propostas que deram 409 (RV4-3).
- Filho novo de `T` depois do GET: 409 no confirm; o controle sem o filho confirma (RV4-2).
- `HandlerRun` escrito à mão que escreve `access` sem `writes_access`: `dead` `call_structural`; Operation direta idem, para qualquer ator; prova por mutação (RV4-1).
- `creates: true` com `access` no input sem `writes_access`, e action sobre `access`: não compilam (trybuild, RV4-1).
- AP012: INSERT já confirmado é recusado; `created_at` no futuro é recusado pelo gatilho; DELETE de `pending` ou recente é recusado, inclusive pelo dono (RV4-8).
- `objects.version` não muda em tipos `aprumo.*` (RV4-14).
- Contagens (C2a1, D-0224): INSERT só da hora corrente em UTC (com a sessão em `Asia/Kolkata` também) ou de janela anterior à retenção; a hora passada dentro da retenção, recusada no INSERT e no UPDATE; só a janela corrente cresce; contador que desce, chave trocada, DELETE fora do shredder ou de janela dentro da retenção: AP012; um teste de borda cobre as três regras com o limite de `aprumo.confirmation_retained_since()`; mutantes de fuso da sessão e de janela passada caem sempre.
- Criação (C2a1, D-0225): `agent` que não é agente, `behalf` de tipo diferente de `behalf_kind`, vista de quem não é pessoa: AP012. Confirmar ou rejeitar como `integration` ou `system`: AP012.
- Worker de outra partição com o `app.root` de uma raiz semeada nas quatro tabelas: SELECT 0, INSERT recusado, UPDATE 0 linhas (C2a1).
- `writes_access` (RV4-1, só acréscimo): Operation que escreve `access` sem declarar não compila; Operation que declara é estrutural para agente (trybuild novo). Os trybuild `handler_access_*` não mudam e o handler `system` mantém o critério de hoje.
- 51ª pendente do agente; 61ª criada na hora pela pessoa (dois agentes dela somando); 201ª do cargo: 429 com o corpo fixo de cada uma.
- `confirmed_by` no `context:` do app: não compila (trybuild); o executor grava por último.
- `agents: allow` em Operation estrutural por Link (ou com aninhada estrutural): não compila, com culpado e conserto (trybuild). `agents: allow` com `writes_access` só passa a não compilar no C4.
- Alvo `reference` de tipo sem `display` numa Operation `agents: confirm`: não compila; alvo Person compila (exceção escrita, trybuild, RV3-12).
- `agents: confirm` com `reveals` ou `unique` sobre campo `personal`: não compila (RV3-10).
- A vista mostra, do principal destinatário ou alvo, `iss`; `sub` de terceiros só com `role_admin` (RV4-10). O rótulo do app: teste no C2b (D-0203).
- `aprumo.confirmation.confirm` em `ops` de handler ou num `op!`: não compila; com `via == "handler"`: recusada.
- `Text` com bidi ou largura zero: marcado na visão.
- Lista × GET: proptest (R21).

| Pronto quando | Como verificar |
|---|---|
| migração 0018 e AP012 | `schema.rs`, `no_migration_after_0_2_scans_a_table_of_0_2` estendido, dois revisores no PR |
| API da RV2-13 com a RV3-3 (`Proposal`) e `writes_access` | doc pública, trybuild, testes acima, dois revisores no PR |
| `objects.version` medida | job `perf`, número no CHANGELOG (RV3-5) |
| fixtures e `.stderr` sob CODEOWNERS editados | listados no PR, um a um, com o motivo (RV4-16) |
| `explain` com "202 na chamada" | snapshot do `explain` do bank |
| prova por mutação de cada guarda nova | lista no PR |
| verificação padrão | duas vezes seguidas |
| exemplo | `examples/bank`: `deposit` segue `agents: allow`; `freeze` declara `writes_access: [frozen]` e **fica `agents: allow`**, com a recusa de execução de hoje para agentes, até o C4 (feature `confirm-access`); não vira `agents: confirm` antes disso (a conferência "`agents: allow` em estrutural não compila" do C2a cobre Links estruturais; a de `writes_access` entra no C4); `examples/sales`: `place` vira `agents: confirm` (RV3-18); `examples/bank/tests/execution.rs`: agente chama `appoint` → `Pending` sem mudança; `confirmation` mostra o conteúdo e o `display_hash`; a pessoa confirma; rejeitar; alvo mudado |

### C2b — Confirmação pela HTTP

**Entrega:**
- rotas da RV2-13 (tabela), com `confirmations` em `RESERVED_PREFIXES` e caso no trybuild;
- step-up preso à confirmação e lista de clientes de UI humana no `HttpSettings` (RV2-3);
- OpenAPI: 202 só nas Operations `agents: confirm`; schema do input por Operation no GET; valores dos tetos; snapshot atualizado;
- `HttpSettings::step_up_clients` e, por `Issuer`, `client_claim: ClientId | Azp`, explícito e sem `Default`; claim ausente = fora da lista; step-up de cliente fora da lista dá `step_up_at = None` para toda Operation `sensitive` (RV3-9, RV4-4; conferir com os dois revisores no PR);
- rótulo do app para o `iss` de cada identidade na vista, acrescentado pelo `aprumo-axum` a partir dos emissores configurados (função pura do `iss`, que já está no `display_hash`; RV4-10, D-0203);
- vistas com primeira (`shown_at`) e última (`last_shown_at`) por pessoa; linha inicial de `confirmation_step_ups` por `INSERT ... ON CONFLICT DO NOTHING` antes do `UPDATE`; `shown_at` exposto em `ConfirmationView` (RV4-7);
- corpo fixo do 503 do confirm e a entrada no OpenAPI (RV3-18);
- README: rotas, trecho `curl` de ponta a ponta, receita OIDC do step-up (`client_id`, `auth_time`, `acr`), "Known limits" com os tetos, `CONFIRM_TTL`, um step-up por confirmação, a comparação em segundos inteiros sem tolerância de relógio, e os resíduos da RV3-19;
- nenhuma camada do `aprumo-axum` chama `Authorizer::authorize_entry` (nem as outras `*_entry`) com uma `authz::Entry` vinda de fora: as rotas só chegam à entrada pelos métodos do executor (`execute*`, `propose*`, `confirm*`), que a escolhem (D-0210); teste de que nenhum dado do pedido muda a `Entry`;
- README: "Known limits" com o rótulo do `iss`, que pode mudar entre o GET e o confirm sem mudar o `display_hash` (é função do `iss`, D-0217); e que emoji composto (ZWJ, VS16) aparece marcado na vista, com os code points (D-0216);
- desenho: §12.1 (step-up preso à confirmação, clientes de UI), §13 (rotas e status).

**Testes de ataque (antes):**
- Agente chama `appoint` pela HTTP: 202 `{confirmation, expires_at}`, nada muda; repetir com a mesma `Idempotency-Key`: o mesmo 202.
- Confirmação sem step-up recente: 401 `insufficient_user_authentication`, antes de olhar o id (o mesmo para id inexistente).
- Step-up anterior ao `created_at`, ou não posterior a `floor(shown_at)` da primeira vista: 401.
- O mesmo `(pessoa, auth_time)` confirmando duas: a segunda dá 401. Dez confirms concorrentes com o mesmo `auth_time`: um passa (RV3-9).
- Step-up depois de ver A e depois B: vale só para B, a última vista antes de `auth_time` (A-N7).
- A vista pela HTTP mostra o rótulo do app de cada `iss`; trocar o rótulo na configuração não muda o `display_hash` (o rótulo é função do `iss`), e um `iss` sem rótulo configurado aparece só pelo `iss` (D-0203).
- "GET, step-up, GET, confirm" passa (a segunda vista com o mesmo `display_hash` não muda `shown_at`).
- "vê C1, vê C2, vê C1, step-up, confirma C1" passa; "vê A, vê B, step-up, confirma A" dá 401 (RV4-7).
- Dez confirms concorrentes na **primeira** vez da pessoa (sem linha em `confirmation_step_ups`): um passa (RV4-7).
- Operation `sensitive` com step-up de cliente fora de `step_up_clients`: 401 (RV4-4).
- Token de pessoa de cliente fora da lista de UI, ou sem a claim configurada no `Issuer` (RV4-4): 403 em lista, GET, confirm e reject; e o step-up dele não vale para Operation `sensitive` nenhuma.
- `POST /r/{raiz}/confirmations` com uma lista: 404 (rota inexistente). Corpo de confirm que não é objeto com `display_hash`: 400.
- Rota de estado: o agente que propôs vê só `pending | confirmed | rejected | closed` (vencida, cancelada ou `failed` = `closed`; confirmada cujo efeito depois ficou `skipped` = `confirmed`) e o `seq` quando confirmada; confirmações de worker não aparecem para ele; quem não é o agente: 404 idêntico (RV3-11).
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
- estado `awaiting_confirmation` do outbox e retrato v2 (agente de origem, `on_behalf_of`, id do Link de delegação, grupos reduzidos; RV3-4) (formato: conferir com os dois revisores no PR), GRANTs e policy de partição do worker nas tabelas novas;
- o parse aceita retrato v1 e v2; linha v1 posta em marcha por agente (`by_agent` ou ator agente): `dead` `snapshot_outdated`, com Event, não retentável com o retrato v1; v1 de pessoa ou `System` segue normal; `after` antigo vale; processos 0.3 e 0.4 misturados não são suportados (RV3-4, RV4-5);
- confirmação de worker sem ninguém que possa confirmar: a linha vai logo a `dead` `no_confirmer`, retentável (RV4-6);
- `work_index` ganha `awaiting` e `next_due` = o menor `expires_at` em espera, sem varredura (D-0107); confirm de tipo `worker` com a fila cheia: 429 `too_many_pending`, a confirmação segue `pending` (RV4-9);
- autoridade da confirmação de handler `system` = grupos do `owner` ∩ delegação de origem ∩ quem confirma (RV3-4);
- espera por vaga: recuo sem gastar tentativa; passado `CONFIRMATION_WAIT_CEILING` (total), `dead` `confirmation_wait_exceeded`, com Event, retentável; `awaiting_confirmation` fora de `MAX_PENDING_PER_ROOT`, limitado por `MAX_AWAITING_CONFIRMATION_PER_ROOT` (RV3-6);
- proveniência da mensagem na caixa (RV3-15);
- `BORN_DEAD` passa a `&'static [&'static str]` (RV3-17);
- todo efeito de handler que pede confirmação (estrutural de `causer`, `deliver` que exige confirmação) vira confirmação própria (RV2-2); a recusa `deliver_by_agent` sai;
- caixa por agente (RV2-1, D-0172): toda entrega posta em marcha por agente vira confirmação, inclusive para a própria delegante;
- `deliver_by_agent` das linhas da 0.3 fica final (RV2-20);
- `base check` dá erro para `RUN` que não veio do `define_handler!` (RV2-16);
- `base explain` com "confirmação no worker";
- desenho: §4.1 (sai o parágrafo "Até a confirmação existir"; entra a confirmação no worker), §5 (`awaiting_confirmation`, `principal_revoked` fica para o C5), §5.1 (caixa por agente).

**Testes de ataque (antes):**
- `a_deliver_of_a_system_handler_an_agent_woke_dies` e `a_deliver_an_agent_set_off_as_its_causer_dies` mantêm o **nome**; a asserção passa a ser "nada entregue **e** existe uma confirmação para X" (mais forte). `a_row_that_does_not_say_by_agent_still_knows_its_agent` idem.
- Agente cria Object; o `deliver` do handler `system` não sai, e surge uma confirmação para o `owner`; um membro confirma: entrega exatamente aos destinatários pedidos que leem.
- Entrega posta em marcha por agente só para a própria pessoa delegante: também vira confirmação, nada entregue antes dela (D-0172).
- Confirmada, o `do` roda de novo e pede outro conjunto de efeitos que pediram confirmação (ou com outros argumentos): `skipped` `confirmation_changed`, nada sai; um `op!` comum diferente não muda o veredito (RV3-5).
- Linha v1 `by_agent` (ou de ator agente) da 0.3: `dead` `snapshot_outdated`; `retry_handler` não a volta com retrato v1; v1 de pessoa segue normal. `a_row_that_does_not_say_by_agent_still_knows_its_agent` mantém o nome, sobre linha v2 (RV4-5).
- Ninguém pode confirmar: `dead` `no_confirmer`; `retry_handler` a volta (RV4-6).
- Fila cheia no confirm de tipo `worker`: 429 `too_many_pending`, confirmação `pending` (RV4-9).
- Handler `system` acordado por agente da pessoa P: autoridade = `owner` ∩ delegação de P ∩ quem confirma; um grupo do `owner` fora da delegação não passa.
- Delegação de origem removida: a confirmação do worker é cancelada (pelo id do Link no retrato v2).
- Confirmação do worker vencida: a linha morre `confirmation_expired`, com Event.
- `retry_handler` numa linha que virou confirmação: nunca executa o efeito direto (recusa em `awaiting_confirmation`; a `dead` `confirmation_expired` volta e gera confirmação nova).
- Linha `dead` `deliver_by_agent` da 0.3: `retry_handler` recusa.
- Teto `MAX_AWAITING_CONFIRMATION` (ou o do cargo) cheio: a linha espera com recuo, sem gastar tentativa, e a confirmação conta no balde de quem causou, nunca no de quem confirma; passado `CONFIRMATION_WAIT_CEILING`: `dead` `confirmation_wait_exceeded`, com Event; `retry_handler` a volta. Confirmação vencida não ocupa vaga.
- `MAX_PENDING_PER_ROOT` cheio de linhas `awaiting_confirmation` não bloqueia Operations da raiz; `MAX_AWAITING_CONFIRMATION_PER_ROOT` cheio: a linha espera como acima.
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
- Teste vindo do C2a (contradição D6 × C2a: no C2a a feature não existe e `agents: confirm` com `writes_access` não compila, D-0190, D-0209): com a feature ligada, `propose` de Operation que escreve `access` liberando `sensitive`, sem step-up do agente: passa à confirmação; o confirm sem step-up de quem confirma: 401 (RV3-7).
- `examples/bank`: `freeze` declara `writes_access: [frozen]` e, com a feature desligada, passa a `agents: never` (CHANGELOG mostra o `agents: confirm` com a feature); `deposit` segue `agents: allow` (só `freeze` é estrutural por `access`, RV3-1).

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
- **CHANGELOG, seção "Upgrading from 0.3, in order" (RV4-15):**
  1. drenar o outbox e listar (as consultas: linhas que vão morrer `snapshot_outdated`, linhas `dead` `deliver_by_agent`);
  2. parar **todos** os workers 0.3 (processos 0.3 e 0.4 misturados não são suportados);
  3. fixar `=0.4.0`;
  4. corrigir o código, cada correção com o erro de compilação que aparece: `agents: confirm`; `writes_access`; `display`; `aprumo.confirmations_own` nos cargos (inclusive de quem delega, e o `seller` do sales); `Proposal`;
  5. `migrate()`;
  6. `HttpSettings::step_up_clients` e `client_claim` por `Issuer`: liste todo cliente cujos usuários fazem step-up (RV4-4);
  7. subir.
- O resto vai em "What is new". **Lista obrigatória (RV2-27, completada pela RV3 e RV4):**
  - migração 0018 e o que ela lê (nada de tabela antiga dentro da transação);
  - varredura das confirmações (`CONFIRMATION_RETENTION`) e a linha de `aprumo.confirmations.input` no `SHRED_INVENTORY` da 0.6;
  - grupo `aprumo.confirmations_own` num `define_role!` (passo de migração);
  - `agents: confirm`, antes/depois de `open`, `appoint`, `dismiss` (bank) e `freeze` (`agents: never`, ou `agents: confirm` com `confirm-access`);
  - `display` com efeito;
  - `Proposal` nova (`propose`; `confirm` devolve `Outcome`, RV4-11), `Outcome` de `execute` sem mudança, `ExecError` `#[non_exhaustive]`, com o caminho de migração (RV3-3);
  - `writes_access: [campo, ...]`: passo de upgrade para quem escreve atributo `access` (declarar, senão não compila) (RV3-1);
  - drenar o outbox antes do upgrade: linha v1 `by_agent` vira `dead` `snapshot_outdated` (RV3-4);
  - `catalog!` exige `aprumo.confirmations_own` no cargo `owner` de handler `system` que pode gerar confirmação, e recusa `agents: confirm` com `reveals`/`unique` sobre campo pessoal (RV3-8, RV3-10);
  - custo medido de `objects.version` (RV3-5);
  - códigos novos `snapshot_outdated`, `confirmation_wait_exceeded`, `confirmation_changed`, `confirmation_expired`; `BORN_DEAD` como `&'static [&'static str]` (RV3-17);
  - `examples/sales` `place` como `agents: confirm`; corpo do 503 do confirm (RV3-18);
  - claim `client_id` e step-up de cliente fora da lista sem efeito em `sensitive` (RV3-9);
  - Known limits: um step-up por confirmação; segundos inteiros; pessoa com dois principais conta como dois humanos; LLM do app com o token de sessão da UI conta como a pessoa (RV3-19);
  - `deliver_by_agent` saindo, e a consulta para o operador listar as linhas `dead` `deliver_by_agent` antes de atualizar;
  - `HandlerRun` conferido pelo `base check`;
  - 409 de principal revogado;
  - feature `confirm-access`;
  - `confirmed_by` reservado e os campos novos do Event;
  - prefixo `confirmations` em `RESERVED_PREFIXES`;
  - `HttpSettings` com a lista de clientes de UI;
  - snapshot do OpenAPI;
  - README que prometia `define_agent!` na 0.4: passa para 0.9;
  - `MAX_PROPOSALS_PER_PERSON_PER_HOUR` e o 429 `too_many_proposals` (corpo fixo, OpenAPI, Known limits) (RV4-3);
  - códigos `no_confirmer`, `call_structural` para `access` sem `writes_access` (RV4-1, RV4-6);
  - README: pessoa só com grant (sem cargo) recebe 403 ao usar agente em `agents: confirm` (RV4-6); receita do step-up com "GET do detalhe só da que vai confirmar; a lista não conta" e o padrão de teste com `shown_at` (RV4-7);
  - Known limits: script hostil na própria UI (fecha só com RAR), relógio do IdP adiantado, sem tolerância de relógio (RV4-7); um grupo pequeno pode encher o teto da raiz e atrasar efeitos de outros por até 24 h, com `retry_handler` (RV4-9);
  - restore pela B4 traz confirmações finais (resíduo, como no AP010) (RV4-8).

| Pronto quando | Como verificar |
|---|---|
| quatro revisores sem bloqueador | PR |
| CHANGELOG com a lista acima | revisão de DX |
| verificação padrão e exemplos | duas vezes |

---

## Pendências
- Etiquetas de leitores e autores, `define_agent!`, `processor: llm`, `classify`, `agent_confirm: off`, e "grant que amplia audiência de algo escrito por agente pede confirmação": 0.9.
- `deliver` por e-mail e `call` pedem confirmação quando existirem (0.8), pela mesma D2. Os testes do rascunho com `deliver(email)` (RV-1, RV-8) foram reescritos com efeitos que existem na 0.4 (caixa e estrutural); o caso de e-mail é da 0.8.
- Da 0.3 (D-0096), revista pela RV2-1: a caixa decide o envelope fora do Cedar (dono + `aprumo.inbox_own`). Isso **bloqueia a chegada de agentes à caixa**: na 0.4 o agente **autenticado** (com delegação válida) continua com 403 na própria caixa e nas rotas da caixa, e `aprumo.message.read`/`archive` não aceitam agentes; agente sem delegação válida recebe 401, antes (D-0175, §12.1). Modelar `aprumo.Message` no Cedar antes de liberar (plano 0.9).
- Da 0.3 (D-0100): handler de `<Link>.created` que alcance só o Link do seu Event: vai para a 0.5 (E4, Operations sobre Link), com uma linha no plano dela (RV2-28).
- Da 0.3 (D-0105): resolvida pela RV2-1/RV2-2 (confirmação no lugar de `deliver_by_agent`, C2c).
- Da 0.3 (D-0108): resolvida pela RV2-16 (erro do `base check`, C2c).
- Bucket `write` contando as propostas (RV-5): 0.7, com o mecanismo único de limite.
- RAR (RFC 9396, `authorization_details` com o id da confirmação) no step-up: depois da 1.0, opcional (linha no "Depois da 1.0" do plano 1.0); fecha o resíduo do script hostil na própria UI (RV4-7).
- Participações em equipe removidas na revogação (RV-6): 0.5, com as equipes.
- `CONFIRM_TTL` menor pedido pelo app: não na 0.4 (desenho fixa 24 h).
- **Pendências de desenho (R30, sem mudar o `docs/design.md` neste PR):** C2a: ~~`writes_access` no marcador `access` do §3.1, exceção de Person no `display`, a isenção de `agents: confirm` como da base e por entrada, invisível à raiz, no §4, §7 e §12.1 (D-0195)~~ feito no C2a2 (desenho v42); C2b: `step_up_clients`, `client_claim` e step-up de cliente fora da lista no §12.1; C2c: retrato v2 e os códigos novos no §5; C5: como antes.
- Possível parada futura (RV4-8): uma migração que precise desligar o AP012 pede entrada sancionada na lint, que é do dono.
- Da RV4-12: o erro da RV3-10 estendido aos atributos `personal` de tipo vai para a 0.6.
- Leitura L10 da `docs/c2a-proposta.md` (D-0215): a auditoria e o rate limit de violação de `unique` em `personal` (desenho §3.1) chegam na 0.6 com o `personal` de tipo. Regra escrita para lá: a violação na execução desfeita de uma proposta é auditada numa transação própria, depois do `ROLLBACK`; teste "a auditoria sobrevive ao `ROLLBACK`". Na 0.4 a barreira é a recusa de compilação (a)–(e) do C2a.
- `allocate`/`sequence(...)` (D-0194, D-0209): quando existir, tem de ser transacional, numa linha de tabela e nunca num `SEQUENCE` do Postgres (que não volta no `ROLLBACK`), para que a proposta desfeita não gaste número; o número entra nos efeitos comparados no confirm.
- `link_bumps_from` fora do executor (D-0178, D-0209): todo caminho que cria ou remove Link do app sem passar pelo executor (revogação de principal no C5, destruição de dados na 0.6) trava o `from` com `FOR NO KEY UPDATE` em ordem canônica antes, como o executor, para não entrar em deadlock com o gatilho.
- Known limits (C6, S-M12 da rodada 1 da proposta do C2a): `confirmation_step_ups` é por raiz, então o mesmo `auth_time` pode confirmar uma confirmação em cada raiz onde a pessoa existe; e a lista de pendentes lê no máximo `MAX_CONFIRMATIONS_SCAN` candidatas por página (D-0205).
- Resíduos para o Known limits (RV3-19): uma pessoa com dois principais conta como "dois humanos" (restaurar, D7); um LLM do app que usa o token de sessão da UI conta como a pessoa.
- Renomear as Operations estruturais antigas (`role.give`, `role.take`, `grant.renounce`, `identity.add`, `identity.remove`, `delegation.give`, `delegation.take`) para `aprumo.*`: 1.0 (API estável), com caminho de migração (RV2-30).
- RV-9 e `owner` para si em Object criado pela mesma Operation: perguntas ao dono (RV2-15, RV2-21).
- `SUSPICIOUS_CHARS` (D-0221): o teste confere contra as tabelas Unicode do crate `regex` (16.0, iguais ao 15.0 nas duas propriedades); trocar pela conferência contra o arquivo do UCD 15.0 guardado no repositório quando `unicode.org` estiver acessível.
- Montagem da declaração do §4.2 da `docs/c2a-proposta.md` a partir das metas (D-0223): no C2a3, com teste de cada campo vindo da macro.
- O teste `objects_version_null_is_compared_with_is_not_distinct_from` volta no C2a3, onde a comparação de versões existe (D-0226).
- `kind` de `aprumo.Principal` (D-0227): mora em `attrs`, que o papel do app escreve; as checagens do AP012 (quem confirma, quem rejeita, `agent`, `behalf`, vista) confiam nele. No C2a3, antes de `propose`/`confirm` usarem a confirmação: gatilho que torna `kind` imutável num `aprumo.Principal` (AP012 ou código próprio, sem ler tabela antiga na migração), com teste de ataque e prova por mutação.
- C2a2 feito (branch `c2a2-macros`, D-0228 a D-0241). Pendências para o C2a3: a vista recusa montar confirmação de alvo sem `read` e sem `display` cujo tipo só o executor conhece (`input.x => reference` sem Link, D-0230), com teste; S-M6 (`Runnable` à mão com `Confirm` e `writes_access`) nas entradas `Proposal` e `Confirmed`, **bloqueia o `propose`** (D-0232, D-0236); a vista recusa todo alvo sem `read` e sem `display` cujo tipo a macro não conferiu (D-0230, D-0237); os métodos que põem `Proposal`/`Confirmed` no `Scope`. Sem trybuild até o caminho existir: `allow` estrutural por Link de aninhada e o caso (d) de `personal` → `unique` (D-0229).
- O AP012 só deixa apagar uma confirmação 30 dias depois da criação, e o `input` guarda dado de titular: isso atrasa o apagamento da 0.6. Pendência no plano 0.6 (caminho próprio, sem afrouxar o AP012 agora).

---

## Decisões da revisão do rascunho (rodada 1)

Histórico. Cada item tem a nota de onde foi revisto pela RV2.

- **RV-1. A cadeia inclui handlers de qualquer `as`.** *(Substituída pela RV-8 e pela RV2-2; o teste com `deliver(email)` foi reescrito com a caixa, RV2-26.)*
  - Efeito externo (`deliver` não interno, `call`) ou estrutural de um handler `system`, cujo Event causador tenha sido gerado por agente, vira confirmação do `owner` do handler.
  - **Teste:** um agente cria Object; o handler `system` com `deliver(email)` responde 202 e nada sai.
- **RV-2. A confirmação prende o que foi exibido.** *(Mantida; completada pela RV2-3, RV2-8 e RV2-11.)*
  - O `GET` devolve `display_hash` = SHA-256 (JCS) de tudo o que mostrou: ids resolvidos (inclusive por `unique`), endereços reais, versões de alvos **e de destinatários**. *(Revista pela RV4-14: a versão de um Principal nunca muda, então para destinatários vale a identidade e o estado do principal, não a versão.)*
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
  - **Escolha:** o desenho vence. Entrega na caixa posta em marcha por agente vira confirmação, inclusive quando o único destinatário pedido é a própria pessoa delegante (D-0172: a exceção para ela, proposta na primeira versão desta decisão, relaxa a letra do §4.1 e é pergunta ao dono). Os testes `a_deliver_of_a_system_handler_an_agent_woke_dies` e `a_deliver_an_agent_set_off_as_its_causer_dies` mantêm o nome (renomear é parada); a asserção vira "nada entregue e existe uma confirmação para X" (mais forte). Agentes seguem com 403 na própria caixa e nas rotas da caixa (R1); a D-0096 passa a "bloqueia a chegada de agentes à caixa" (pendência posterior); `aprumo.message.read`/`archive` sem agentes. A caixa **não** ganha action de gestor no Cedar.
  - **Por quê:** desenho §4.1 e §5.1 (ordem de autoridade), R1, parada 5 (nome de teste e relaxamento do §4.1).
- **RV2-2. Efeitos de handler viram confirmação no worker** (D-0131). *(Completada pela RV3-4 e RV3-6.)*
  - **Dúvida:** o 202 síncrono cobria a cadeia `causer`, que só roda no worker.
  - **Escolha:** o 202 cobre só a Operation e as aninhadas. Todo efeito de handler (`causer` ou `system`) que pede confirmação (estrutural, `deliver` que exige confirmação, `access`) vira, no worker, uma confirmação própria (RV-8 estendida ao `causer`). A linha fica em `awaiting_confirmation`, com teto escrito (`MAX_AWAITING_CONFIRMATION`), contado no balde de quem **causou**, nunca de quem confirma; no teto a linha espera com recuo (até `CONFIRMATION_WAIT_CEILING`), sem gastar tentativa, e não morre. Confirmada, volta a `pending`; o worker roda o `do` de novo, compara com o conjunto confirmado e age, ou fica `skipped` (`confirmation_changed`). Vencida: `dead` `confirmation_expired`. Execução confirmada: ator = agente (`on_behalf_of` P), autoridade = retrato ∩ estado atual ∩ quem confirma, `by_agent` em toda linha gravada. Revogar o agente ou a delegação, ou P perder o grant, cancela; a confirmação fica presa ao id do Link de delegação. GRANTs e policy de partição do worker nas tabelas novas.
  - **Por quê:** desenho §4.1 (reexecuta e reautoriza; autoridade reduzida propaga), §5 (execução no worker), R1, R8. O C2c atualiza o desenho (R30).
- **RV2-3. Step-up preso à confirmação** (D-0132). *(Completada pela RV3-9: primeira vista, consumo atômico, `client_id`.)*
  - **Dúvida:** um step-up recente qualquer confirmava qualquer coisa dentro da janela.
  - **Escolha:** o `POST confirm` exige `auth_time` posterior ao `created_at` da confirmação **e** ao GET que gerou o `display_hash` (`aprumo.confirmation_views.shown_at`); cada `(principal, auth_time)` confirma uma só (`aprumo.confirmation_step_ups` guarda o último consumido; exige maior). `HttpSettings` ganha a lista explícita (sem `Default`, validada na partida) de clientes de UI humana (`azp`/`client_id`): só eles usam as rotas de quem confirma; token de pessoa de outro cliente nunca confirma (403). RAR (RFC 9396) fica como pendência. GET sem step-up.
  - **Por quê:** desenho §12.1 ("step-up só interativo do humano"), §4.1, R1, R13, R18. Completa o desenho, mais restritivo: o C2b atualiza o §12.1 (R30).
- **RV2-4. A proposta roda a Operation inteira** (D-0133). *(Completada pela RV3-7, RV3-8 e RV3-10.)*
  - **Escolha:** roda com a autoridade do agente numa transação desfeita, ignorando só a recusa "agente não faz estrutural" para os efeitos que a confirmação cobre; o que seria 403/404/409/422/429 dá o mesmo status de sempre, nunca 202.
  - **Por quê:** "nunca 202 para o que é proibido" (D3 do rascunho), R2, R1.
- **RV2-5. Versão do Object** (D-0134). *(Revista pela RV3-5: só a ponta `from`, recálculo dos efeitos.)*
  - **Escolha:** coluna `objects.version` incrementada por gatilho em todo UPDATE, nula até a primeira escrita, sem backfill (D-0107); criar ou remover Link incrementa as duas pontas. `target_versions`, `read_versions` e `display_hash` usam isso. O `op_hash` inclui o hash da declaração da Operation (e do handler); catálogo mudado cancela. O C2a confere que AP005/AP010 não olham `version` (se olharem, só a exceção da coluna, com os dois revisores). Formato persistido: dois revisores no marco.
  - **Por quê:** desenho §4.1 ("presa ao hash da Operation e às versões dos alvos"), B1 (nenhuma varredura na migração), R10, R11.
- **RV2-6. A recusa estrutural fica no executor** (D-0135).
  - **Escolha:** não é `forbid` Cedar (revê o terceiro ponto da RV-3). Entrada própria `propose`/`confirm`; `execute` continua recusando o agente com o mesmo erro; `an_agent_never_creates_structural_links` intacto. `confirmed_by` é reservado como `via`: o `context:` do app não o declara (macro e `catalog!`, trybuild) e o executor o grava por último.
  - **Por quê:** R1, parada 5 (testes antigos), R13, desenho §12.1.
- **RV2-7. Confirmações em tabela** (D-0136). *(Revista pela RV3-2: AP012 vale para todo papel; vencimento testado por inserção com `created_at` no passado; e pela RV3-13: mais colunas imutáveis.)*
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
- **RV2-13. API Rust e HTTP fixadas** (D-0140). *(Revista pela RV3-3: `Proposal` em vez de `Outcome` enum; pela RV3-11: estados da rota do agente.)*
  - **Rust (C2a):**
    - `#[non_exhaustive] pub enum Outcome { Done { event: u64, created: Option<u128> }, Pending { confirmation: ConfirmationId, expires_at: SystemTime } }`; `ExecError` passa a `#[non_exhaustive]`, com variantes `ConfirmationStale`, `TooManyConfirmations(ConfirmationLimit)`.
    - `Executor::propose(client, root, caller, self, &input) -> Result<Outcome, ExecError>` (devolve `Done` quando nada pede confirmação); `confirm(client, root, caller, id, display_hash) -> Result<Outcome, ExecError>` (`Done`; no tipo `worker`, `event` é o do `aprumo.confirmation.confirmed`); `reject(client, root, caller, id) -> Result<u64, ExecError>`; `confirmation(client, root, caller, id) -> Result<ConfirmationView, ExecError>` (com `display_hash`; grava `shown_at`); `pending_confirmations(client, root, caller, cursor) -> Result<Page<ConfirmationRow>, ExecError>`; `confirmation_state(client, root, caller, id) -> Result<ConfirmationState, ExecError>`.
  - **HTTP (C2b):** ids como UUID texto, `expires_at` RFC 3339, `seq` como string (R12).

    | Rota | Quem | Corpo | Sucesso | Recusas, nesta ordem |
    |---|---|---|---|---|
    | `POST /r/{raiz}<rota>` (a da Operation `agents: confirm`) | agente | input; `Idempotency-Key` | `202 {"confirmation","expires_at"}` | 401 → 403 (sem `confirmations_own`) → 429 `too_many_proposals` (RV4-3) → as da Operation (nunca 202) → 429 dos outros tetos |
    | `GET /r/{raiz}/views/aprumo.confirmations_pending` | pessoa, cliente de UI, `aprumo.confirmations_own` | `cursor` | 200 página | 401 → 403 → 400 |
    | `GET /r/{raiz}/confirmations/{id}` | quem pode confirmar, cliente de UI | — | 200 conteúdo + `display_hash` | 401 → 403 → 404 |
    | `POST /r/{raiz}/confirmations/{id}/confirm` | quem pode confirmar, cliente de UI, step-up | `{"display_hash"}`; `Idempotency-Key` | `200 {"event","created"}` | 401 → 403 → 400 → 401 step-up recente (antes de olhar o id) → 404 → 401 step-up preso (RV2-3) → 409 genérico (alvo, leitura, catálogo, destinatário revogado) → 409 `confirmation_stale` → status da reexecução |
    | `POST /r/{raiz}/confirmations/{id}/reject` | quem pode confirmar, cliente de UI | — ; `Idempotency-Key` | `200 {"event"}` | 401 → 403 → 404 |
    | `GET /r/{raiz}/confirmations/{id}/state` | o agente que propôs | — | `200 {"state": "pending"\|"closed", "event"?}` | 401 → 404 |

  - **Estados da reexecução no confirm:** sucesso → `confirmed`; 403/409/422 da reexecução → `failed`, com o mesmo status; 429 do outbox ou falha transitória → segue `pending` (429 ou 503), sem mudar estado. `confirmation_stale` só fala do que já foi mostrado a quem confirma (R7).
  - **Corpos fixos dos 429 novos:** `too_many_pending_confirmations`, `too_many_confirmations`, `too_many_role_confirmations`, `too_many_proposals` (RV4-3), e o `too_many_pending` de hoje no confirm de tipo `worker` (RV4-9).
  - **Events:** `aprumo.confirmation.requested`, `.confirmed`, `.rejected`, `.cancelled`, `.expired` (este só do tipo `worker`). Expiração calculada na consulta (404 idêntico, sem Event); cancelamento com Event nos atos explícitos.
  - **OpenAPI:** 202 só nas Operations `agents: confirm`; o schema do input por Operation no GET (`oneOf` por `op`); os tetos.
  - **Por quê:** R2, R12, R13, R16, R17, desenho §12 e §13. Muda API pública: dois revisores no C2a e no C2b.
- **RV2-14. Tetos** (D-0141). *(Revista pela RV3-6: `CONFIRMATION_WAIT_CEILING` passou de 1 h por passo a 24 h de espera total, com `CONFIRMATION_WAIT_STEP_MAX`; limite por raiz; só pendentes não vencidas.)*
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
- **RV2-22. `confirm-access`** (D-0147). *(O critério de "escreve `access`" é a declaração `writes_access`, RV3-1.)* Passo no `ci.yml` com `--features confirm-access`; desligada, `agents: allow`/`confirm` em Operation que escreve `access` é erro de compilação; `explain` e OpenAPI nos dois estados (D6).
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
  - Confirmação vencida: 404 (o teste segue a RV3-2). Id de outra raiz: 404.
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
- Exceção da caixa interna para a própria delegante, que relaxa a letra do §4.1 (D-0172); até a resposta, toda entrega posta em marcha por agente pede confirmação.
- Tag `v0.3.0` (parada 1): nenhum merge de código da 0.4 antes dela.
- R27 (D-0066), que segue aberta.

---

## Decisões da revisão (rodada 2, passo 2 do roteiro)

Os mesmos três revisores (E = executor, A = atacante, U = usuário do framework) leram o plano com a RV2. Toda escolha de API pública ou formato persistido abaixo fica marcada **conferir com os dois revisores no PR do marco**. Nenhuma parada nova: o N2 do executor entra no item R27 já aberto. Decisões D-0152 a D-0161.

### Bloqueiam o C2a

- **RV3-1. Critério "escreve `access`"** (E-N1, D-0152). *(Revista pela RV4-1: só para agentes; `system` mantém o critério de hoje.)*
  - **Dúvida:** "escreve Object com atributo `access`" tornava estrutural toda Operation sobre o tipo (ex.: `deposit` do bank, que não toca `frozen`).
  - **Escolha:** (b) declaração explícita `writes_access: [campo, ...]` na Operation. Só ela ganha o setter do campo `access` e só ela é estrutural por `access`, conferido na compilação. A recusa em execução (`access_writes`) fica como segunda barreira. Handlers `system` usam o mesmo critério; uma Operation que de fato escreve `access` continua estrutural. Trybuild dos dois casos. Bank: `deposit` segue `agents: allow` (o bank não tem `withdraw`); `freeze` declara `writes_access: [frozen]`. CHANGELOG com o passo de upgrade. Conferir com os dois revisores no PR do C2a.
  - **Por quê:** R13 (explícito), R16, R1 (segunda barreira em execução), desenho §3.1 e §5 (completa; pendência de desenho do C2a).
- **RV3-2. Teste de vencimento contra a R27** (E-N2, D-0153). *(O `created_at <= now()` passa ao gatilho, RV4-8.)*
  - **Dúvida:** envelhecer pelo papel dono do banco contraria a lint (D-0066); o AP012 impede mudar `expires_at`.
  - **Escolha:** (b) o teste insere, pelo papel do app em `begin_root`, uma confirmação com `created_at` no passado (precedente D-0056/D-0066). CHECK `expires_at = created_at + CONFIRM_TTL` e CHECK `created_at <= now()` (sem data futura, para ninguém estender a validade). Junta-se ao item R27 aberto em "Para o dono"; sem exceção nova na lint. Revoga a ressalva "menos o dono do banco" do AP012 (RV2-7): vale para todo papel. Formato: conferir com os dois revisores no PR do C2a.
  - **Por quê:** R27 (pendente com o dono), D-0024 (lint sem o dono), R1.

### Importantes

- **RV3-3. Nome do resultado** (E-I1, U-3, D-0154). *(Revista pela RV4-11: `confirm` devolve `Outcome`.)*
  - **Escolha:** `execute` continua devolvendo o `struct Outcome` de hoje (sem quebra); `propose`/`confirm` devolvem `#[non_exhaustive] pub enum Proposal { Done(Outcome), Pending { confirmation: ConfirmationId, expires_at: SystemTime } }`. Conferir com os dois revisores no PR do C2a.
  - **Por quê:** regra de decisão (muda menos o publicado), parada 6, R13.
- **RV3-4. Retrato v2 do outbox** (E-I2, A-N9, A-N11, D-0155). *(Completada pela RV4-5.)*
  - **Escolha:** o retrato v2 guarda agente de origem, `on_behalf_of`, id do Link de delegação e grupos reduzidos; alimenta o cancelamento por delegação e a autoridade da confirmação (a exceção da delegante saiu, D-0172). Linha v1 com `by_agent = true`: `dead` `snapshot_outdated`, com Event, não retentável com o retrato v1; o CHANGELOG manda drenar o outbox antes do upgrade. Autoridade da confirmação de handler `system` = grupos do `owner` ∩ delegação de origem ∩ quem confirma. Formato: conferir com os dois revisores no PR do C2c.
  - **Por quê:** R1 (a mais restritiva), R10 (formato com versão), desenho §4.1 (a autoridade reduzida propaga).
- **RV3-5. `objects.version`** (E-I3, A-N3, A-N4, U-5, D-0156).
  - **Escolha:** Link novo incrementa só a ponta `from`, nunca pelos Links da base `aprumo.Message*` e nunca em linhas de Principal, Role ou Message (evita disputa e oráculo de quem recebe Links). Gatilho `NEW.version := coalesce(OLD.version, 0) + 1`, ignora a versão vinda do app; comparações com `IS NOT DISTINCT FROM`; testes com versão nula. O teste vira "um Link de saída novo". No confirm, recalcular os efeitos e comparar com o conjunto confirmado (cobre filho novo sem mexer no pai), só os efeitos que pediram confirmação e seus argumentos (E-M6): outro `op!` comum diferente não vira `confirmation_changed`. Medir no `perf` e anotar no CHANGELOG. Formato: conferir com os dois revisores no PR do C2a.
  - **Por quê:** R1, R7, R10, R22, desenho §4.1 (presa às versões dos alvos).
- **RV3-6. Teto de espera e limites** (E-I4, A-N5, D-0157).
  - **Escolha:** `CONFIRMATION_WAIT_CEILING` (24 h) é tempo **total**; passado, a linha vai a `dead` `confirmation_wait_exceeded`, com Event, retentável por `retry_handler`. Enquanto espera, recua (dobrando a partir de `RETRY_BASE`, até `CONFIRMATION_WAIT_STEP_MAX` = 1 h por passo) sem gastar tentativa. Linha `awaiting_confirmation` não conta em `MAX_PENDING_PER_ROOT`; limite próprio `MAX_AWAITING_CONFIRMATION_PER_ROOT` (500). Os limites de pendentes contam só `pending AND expires_at > now()`. Limite do cargo cheio: a linha espera com recuo, até o teto.
  - **Por quê:** R14, R1 (nada espera para sempre), B1 (uma raiz não trava as outras).
- **RV3-7. O que a proposta desfeita ignora** (E-I5, D-0158).
  - **Escolha:** além da recusa estrutural, o step-up exigido por escrever `access` que libera Operation `sensitive`; esse step-up passa a valer para quem confirma.
  - **Por quê:** decisão do dono do §3.1 (step-up de quem confirma, D6), R1.
- **RV3-8. Proposta que ninguém confirma** (E-I6, U-2, D-0159).
  - **Escolha:** o `catalog!` exige `aprumo.confirmations_own` no cargo `owner` de todo handler `system` que pode gerar confirmação; `propose` dá 403 quando P não tem o grupo (recusa que não depende de Object, R2). Rejeitada a alternativa de a delegante confirmar sem o grupo (menos restritiva). CHANGELOG cita a exigência (U-11).
  - **Por quê:** R1, R2, R13.
- **RV3-9. Step-up** (U-1, A-N1, A-N2, A-N7, E-M2, E-M3, U-7, D-0160). *(Revista pela RV4-4 e RV4-7: `client_claim` por `Issuer`, última vista por `last_shown_at`.)*
  - **Escolha:**
    - vista em `aprumo.confirmation_views` com `INSERT ... ON CONFLICT (confirmação, pessoa, display_hash) DO NOTHING`: só o primeiro `shown_at` conta; append-only e sem crescer sem teto;
    - comparação em segundos inteiros, `auth_time > floor(shown_at)`, sem tolerância de relógio (documentado);
    - consumo atômico na transação do confirm: `UPDATE ... SET last_step_up = auth_time WHERE last_step_up IS NULL OR last_step_up < auth_time RETURNING`; nada devolvido = 401; gatilho monotônico; teste com 10 confirms concorrentes, um passa;
    - o step-up vale só para a confirmação vista por último pela pessoa antes de `auth_time` (A-N7);
    - claim de cliente: só `client_id` (RFC 9068), sem `azp`; ausente = fora da lista; confirm sem a claim: 403;
    - step-up de cliente fora da lista dá `step_up_at = None` para toda Operation `sensitive`, não só para a confirmação;
    - teste "GET, step-up, GET, confirm" passa;
    - receita OIDC no README; Known limits: um step-up por confirmação (U-8).
  - Formato e `HttpSettings`: conferir com os dois revisores no PR do C2b.
  - **Por quê:** desenho §12.1 (step-up só interativo do humano), R1, R2, R7, R13.
- **RV3-10. Proposta como sonda grátis** (A-N6, D-0158). *(Revista pela RV4-3: a taxa é por pessoa, `MAX_PROPOSALS_PER_PERSON_PER_HOUR`.)*
  - **Escolha:** erro de compilação para `agents: confirm` em Operation com `reveals` ou `unique` sobre campo `personal`; toda proposta conta no orçamento de taxa do agente; o C2a confere que `allocate` é transacional (desfeito junto).
  - **Por quê:** R7 (oráculo limitado), R1, desenho §3.1 (`reveals`, `unique` em `personal`).

### Menores (D-0161)

- **RV3-11. Estado para o agente** (U-6, E-M1, E-M7): `pending | confirmed | rejected | closed`. Vencida (ou cancelada, `failed`) → `closed`; confirmada cujo efeito depois fica `skipped` → `confirmed` (a linha fica `skipped`). Confirmações de worker não aparecem para o agente (documentado). 404 idêntico só para quem não é o agente. Conferir com os dois revisores no PR do C2b (API).
- **RV3-12. `display`:** exceção escrita para alvo Person (mostrado pelo id e identidades), com caso trybuild (U-4).
- **RV3-13. AP012** torna imutáveis também `delegation`, `owner_role`, `recipients`, os efeitos e `read_versions`; `confirmation_views` append-only; `confirmation_step_ups` só cresce (A-N8). Formato: dois revisores no C2a.
- **RV3-14.** A vista mostra as identidades `(iss, sub)` do principal (A-N10). *(Revista pela RV4-10: `iss` e rótulo do app; `sub` de terceiros só com `role_admin`.)*
- **RV3-15.** Proveniência da mensagem na caixa (A-N12), no C2c.
- **RV3-16.** O `share` do fixture de `grants.rs` passa a `agents: confirm`; as asserções de `an_agent_never_creates_structural_links` ficam intactas, e o PR do C2a diz isso (E-M4).
- **RV3-17.** `BORN_DEAD` passa a `&'static [&'static str]` nesta versão, para acréscimos futuros não quebrarem o tipo; vai no CHANGELOG (E-M5).
- **RV3-18.** `examples/sales`: `place` vira `agents: confirm` (U-9). Corpo fixo do 503 do confirm e entrada no OpenAPI (U-10). Acréscimos ao CHANGELOG do C6 (U-12).
- **RV3-19. Resíduos no Known limits:** uma pessoa com dois principais conta como "dois humanos" (restaurar, D7); um LLM do app que usa o token de sessão da UI conta como a pessoa.
- **Por quê (todos):** R1, R7, R13, R16, parada 5 (asserções de teste de ataque intactas), parada 6 (caminho no CHANGELOG).

---

## Decisões da revisão (rodada 3, final)

Terceira e última rodada (`docs/autonomia.md`: no máximo três). Estas decisões são as finais, aplicadas no PR de cada marco. Revisores: E = executor, A = atacante, U = usuário do framework. Nenhuma parada nova. Toda escolha de API pública ou formato persistido fica marcada **conferir com os dois revisores no PR do marco**. Decisões D-0162 a D-0171.

- **RV4-1. Escopo de `writes_access`** (E-B1, A-I1, U-2; D-0162).
  - **Dúvida:** a RV3-1 aplicava `writes_access` também a handlers `system`, o que muda o §5 e casos de trybuild sob CODEOWNERS (parada 5).
  - **Escolha:** opção (a) do E, mais as barreiras do A. Na 0.4, `writes_access` só decide o que é estrutural **para agentes**; handler `system` mantém o critério de hoje (escreve tipo com atributo `access` = estrutural), e o §5 e os trybuild `handler_access_*` não mudam. Em execução, `access_writes` não vazio sem `writes_access` que cubra o campo recusa **qualquer** ator; num handler, a linha vai a `dead` `call_structural` (teste com `HandlerRun` escrito à mão, prova por mutação). `creates: true` com atributo `access` no input exige `writes_access` daquele campo (erro do `define_operation!`/`catalog!` com culpado e conserto, trybuild); o `init` continua do app. Action sobre atributo `access` não compila. Conferir com os dois revisores no PR do C2a.
  - **Por quê:** parada 5 (não relaxar o §5 nem mexer em trybuild sob CODEOWNERS), R1, R13, R16, R20.
- **RV4-2. Confirm síncrono compara o conjunto inteiro de efeitos** (A-I2; D-0163).
  - **Escolha:** escritas, Links, aninhadas, ids de destino e argumentos resolvidos. O relaxamento da E-M6 (RV3-5) vale só para a reexecução no worker. Teste: filho novo de `T` depois do GET dá 409; o controle sem o filho confirma.
  - **Por quê:** desenho §4.1 (presa ao hash e às versões; reexecuta), R1.
- **RV4-3. Taxa de propostas** (A-I3, E-I5, U-10; D-0164).
  - **Escolha:** `MAX_PROPOSALS_PER_PERSON_PER_HOUR` = 120, por pessoa (soma todos os agentes dela). Conta toda proposta que passa do 403 de `confirmations_own`, numa transação curta separada **antes** da execução desfeita; o 429 `too_many_proposals` vem antes dos erros da Operation. `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR` segue contando as criadas. Ordem da tabela da RV2-13 corrigida. Corpo fixo, OpenAPI e Known limits. Teste: a proposta N+1 dá 429 mesmo depois de N 409.
  - **Por quê:** R7 (a proposta não vira sonda), R14, R2 (ordem: teto antes do que depende de Object), regra do roteiro (contador em transação separada).
- **RV4-4. Claim do cliente** (E-I3, U-1; D-0165).
  - **Escolha:** `HttpSettings::step_up_clients` e, por `Issuer`, `client_claim: ClientId | Azp`, explícito e sem `Default`; claim ausente = fora da lista. Passo numerado no CHANGELOG ("liste todo cliente cujos usuários fazem step-up"). Teste: `sensitive` com cliente fora da lista dá 401. Revê o "só `client_id`" da RV3-9. Conferir com os dois revisores no PR do C2b.
  - **Por quê:** R13, R18, R1, desenho §12.1.
- **RV4-5. Retrato v1/v2** (E-I2, U-4; D-0166).
  - **Escolha:** o parse aceita v1 e v2. Linha v1 posta em marcha por agente (`by_agent` **ou** ator agente) vai a `dead` `snapshot_outdated`; v1 de pessoa ou `System` segue normal; `after` antigo vale. Processos 0.3 e 0.4 misturados não são suportados: parar todos os workers 0.3 antes da migração. O CHANGELOG dá a consulta das linhas que vão morrer. `a_row_that_does_not_say_by_agent_still_knows_its_agent` mantém o nome, sobre linha v2. Formato: conferir com os dois revisores no PR do C2c.
  - **Por quê:** R1, R10, parada 5 (nome do teste), parada 6 (caminho no CHANGELOG).
- **RV4-6. Ninguém pode confirmar no worker** (U-3; D-0167).
  - **Escolha:** ao criar a confirmação de worker sem ninguém que possa confirmar, a linha vai logo a `dead` `no_confirmer`, retentável. O README avisa que uma pessoa só com grant (sem cargo) recebe 403 ao usar agente em `agents: confirm`.
  - **Por quê:** R1 (nada espera sem quem decida), R13.
- **RV4-7. Vistas** (U-5, A-M3, A-M4, A-M5, U-8; D-0168).
  - **Escolha:** primeira vista (`shown_at`, piso do `auth_time`) e última (`last_shown_at`) por pessoa, em colunas próprias; "vista por último" = o maior `last_shown_at`. Linha inicial de `confirmation_step_ups` por `INSERT ... ON CONFLICT DO NOTHING` antes do `UPDATE`, com o teste de 10 concorrentes também na primeira vez. Testes: "vê C1, vê C2, vê C1, step-up, confirma C1" passa; "vê A, vê B, step-up, confirma A" dá 401. README: "GET do detalhe só da que vai confirmar; a lista não conta". Known limits: script hostil na própria UI (fecha só com RAR), relógio do IdP adiantado, sem tolerância de relógio. `shown_at` exposto em `ConfirmationView`, com o padrão de teste documentado. Formato e API: conferir com os dois revisores no PR do C2b.
  - **Por quê:** desenho §12.1, R1, R7, R13.
- **RV4-8. AP012 e o ciclo de vida** (A-M1, E-I4, E-M4; D-0169).
  - **Escolha:** vale para todo papel, inclusive o dono (como AP006/AP010); migração que precise desligá-lo exige entrada sancionada na lint, que é do dono (possível parada futura). No INSERT pelos papéis do app e do worker: `state = 'pending'` e `confirmed_by`, `confirmed_at`, `rejected_by` nulos (teste: INSERT já confirmado é recusado). `created_at <= now()` vai para o gatilho do INSERT, não CHECK. DELETE só por papel de limpeza próprio (como a `idempotency`, §11; o marco escolhe entre `aprumo_shredder` e um papel novo, com os dois revisores); o gatilho recusa DELETE de linha `pending` ou mais nova que `CONFIRMATION_RETENTION`; vistas e step-ups em cascata. Na 0.6, apagar dado de titular é apagar a linha inteira (linha no plano 0.6). Restore pela B4 traz linhas finais: resíduo documentado, como no AP010. Formato: conferir com os dois revisores no PR do C2a.
  - **Por quê:** R9, R11, D-0024 (lint do dono), desenho B4.
- **RV4-9. Fila do worker** (E-I6, A-M2; D-0170).
  - **Escolha:** coluna `awaiting` em `work_index` e `next_due` = o menor `expires_at` em espera, sem varredura (D-0107). Confirm de tipo `worker` com a fila cheia dá 429 `too_many_pending`, e a confirmação segue `pending`. Known limits: um grupo pequeno pode encher o teto da raiz e atrasar efeitos de outros (até 24 h, com `retry_handler`). Formato: conferir com os dois revisores no PR do C2c.
  - **Por quê:** B1 (sem varredura, uma raiz não trava as outras), R7 (resíduo documentado), R14.
- **RV4-10. Identidades na vista** (A-M6; D-0171).
  - **Escolha:** o `sub` de terceiros só aparece se quem confirma tem `role_admin`; senão, `iss` e um rótulo do app. Teste. Se o `sub` aparecer, a vista entra no `SHRED_INVENTORY` (linha no plano 0.6).
  - **Por quê:** R1, R5 (escopo não amplia), §12.1 (identidade é de `role_admin`).
- **RV4-11. `confirm` devolve `Outcome`** (U-7; D-0171).
  - **Escolha:** `confirm` sempre produz resultado final: `Outcome { event, created }`, com `event` = o `seq` do Event da Operation (tipo `sync`) ou do `aprumo.confirmation.confirmed` (tipo `worker`, `created = None`). `propose` segue com `Proposal`. Conferir com os dois revisores no PR do C2a.
  - **Por quê:** a menor forma (regra de decisão 3.3), R13.
- **RV4-12. Erro da RV3-10** (U-9, E-M1; D-0171): diz por quê ("a proposta revelaria por tentativa um campo pessoal") e o conserto ("`agents: never`, ou tire o `reveals`/`unique` do caminho"); vale para o `personal` do input já na 0.4; a extensão aos atributos de tipo fica para a 0.6 (pendência). **Por quê:** R16, R29.
- **RV4-13. O 403 da RV3-8 vale só para Operation `agents: confirm`** (E-M2; D-0171). **Por quê:** R1 sem fechar Operations que não pedem confirmação.
- **RV4-14. `objects.version`** (E-M3; D-0171): o gatilho filtra por `type` `aprumo.*` (não incrementa); o C5 grava `revoked` sem mexer na versão. **Por quê:** RV3-5, R7.
- **RV4-15. CHANGELOG do C6** (U-6, U-11; D-0171): seção "Upgrading from 0.3, in order" com os sete passos do C6; o resto em "What is new". **Por quê:** parada 6, regra do roteiro.
- **RV4-16. PR do marco** (E-M5; D-0171): lista cada fixture ou `.stderr` sob CODEOWNERS editado, com o motivo. **Por quê:** parada 5 (transparência sobre arquivos protegidos), `docs/autonomia.md` (PR).
