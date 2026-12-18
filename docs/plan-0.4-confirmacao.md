# aprumo — 0.4: confirmação humana e agentes externos

**Objetivo:** um agente externo (LLM do app, cliente MCP, script) delegado por uma pessoa faz tudo o que a delegação permite.
- O que é estrutural, e o que sai para fora (`deliver` externo, `call`), passa por **confirmação humana**.
- O resto fica marcado `by_agent` e chega `Tainted` a quem ler.

**Desenho:** §4.1 (confirmação, precisões finais), §5 (proveniência), §7 (delegação), §12.1 (agente nunca estrutural sem humano).

**Fora da 0.4:** o agente executado pela própria base (`define_agent!`, etiquetas de leitores e autores, `processor: llm`, `classify`, `agent_confirm: off`) fica para a 0.9, porque depende de `call` (0.8).

**Pré-requisito:** 0.3 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `c<N>-<nome>`.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Delegação completa (fecha a pendência do plano do núcleo)
- **Comece verificando:** a pendência "agentes não usam grants nem os cargos de quem representam" ainda existe no código? Confira com testes, não pela leitura do código.
  - Se o §12.1 já estiver implementado (duas avaliações, interseção), registre em `docs/decisoes.md` e siga.
  - Se não estiver, este é o primeiro marco.
- **Regra (§7 e §12.1):** `allow(agente como Agent, só os forbid da base) ∧ allow(pessoa com grupos = delegação ∩ grupos dela no momento, por cargo ou grant no Object) ∧ Operation em agents: allow ∧ tipo da pessoa em callers`.
- Valem também nas Operations aninhadas e na leitura (GET, listas, owner e aggregate seguem a 0.2).

### D2. Quando há confirmação
Quando quem chama é agente (delegado ou por cargo) e a Operation, **ou qualquer coisa na cadeia dela**, é de um destes tipos:
- **estrutural:** cria ou remove `grant`, `member_of` ou `cedar_attr`, ou escreve atributo `access`;
- **`deliver` externo:** qualquer canal que não seja a caixa interna da 0.3; a partir da 0.8, e-mail;
- **`call`:** a partir da 0.8;
- **`confirm: human` declarado:** o app pode marcar qualquer Operation assim.

A cadeia é a Operation, as Operations aninhadas e os handlers `as: causer` que ela dispara, transitivamente (conferido no `catalog!`).

A cadeia é conhecida na compilação, então:
- o `base explain` mostra "pede confirmação quando chamada por agente" em cada Operation;
- a rota devolve 202 antes de executar qualquer coisa.

### D3. Rascunho de confirmação
- **Tabela:** `aprumo.confirmations (root, id, op, input jsonb, self_ref, op_hash, target_versions jsonb, agent, on_behalf_of, owner_role, created_at, expires_at, state)`.
  - `op_hash`: SHA-256 da forma canônica (JCS, RFC 8785) de `{op, self, input}`.
  - `target_versions`: a versão (seq do último Event) de cada Object que a Operation trava, lida no momento da proposta pelo agente (com a autoridade dele, D1).
  - `expires_at = created_at + CONFIRM_TTL` (24h).
  - `state`: `pending`, `confirmed`, `rejected`, `expired` ou `cancelled`.
- **A chamada do agente:**
  - roda as checagens até o Cedar (`callers`, `agents: allow`, D1) e lê os alvos;
  - se ela seria recusada de qualquer jeito, responde o mesmo erro de sempre (nunca 202 para o que é proibido);
  - senão, grava a confirmação e responde `202 {"confirmation": "<id>", "expires_at": "..."}`.
  - Ela grava um Event `aprumo.confirmation.requested` (ids e `op`, sem input).
  - A `Idempotency-Key` do agente vale: repetir devolve o mesmo 202.
- **Quem confirma:**
  - agente delegado: só a pessoa que delegou;
  - agente por cargo: qualquer membro **humano** do cargo dono;
  - handler `system`: qualquer membro humano do `owner` declarado.
- **A confirmação** é a Operation da base `confirmation.confirm`, por `POST /r/{raiz}/confirmations/{id}/confirm`:
  - **step-up humano sempre** (RFC 9470);
  - recalcula `op_hash` e confere as versões dos alvos. Se algum alvo mudou, responde 409 genérico, cancela e grava o Event;
  - **reexecuta e reautoriza** a Operation inteira com a autoridade **do agente no momento** (D1); a confirmação autoriza o efeito, não amplia a autoridade;
  - exige também que o humano que confirma **leia** todos os alvos e destinatários, sem o que responde 404 idêntico;
  - o Event da Operation registra `agent`, `on_behalf_of` e `confirmed_by`;
  - os valores escritos continuam `by_agent` (§4.1).
- **Sem lote:** uma confirmação por requisição. A rota não aceita lista.
- **Rate limit:** `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR = 60`, com contador como o do agregado da 0.2, e 429 acima disso.
- **Cancelamento automático**, com Event, quando:
  - a delegação é revogada ou vence;
  - o agente perde o cargo;
  - a pessoa perde a identidade ligada;
  - um alvo muda (conferido na confirmação).
- **Rejeitar:** `confirmation.reject` encerra a confirmação, sem step-up.
- **Expirada ou cancelada:** 404 idêntico ao de inexistente.

### D4. O que a confirmação mostra
- `GET /r/{raiz}/confirmations/{id}` devolve, para quem pode confirmar, o **conteúdo inteiro** do efeito:
  - `op` e o input completo;
  - os alvos com os atributos que quem confirma lê;
  - os **destinatários reais** (endereços, quando houver canal externo);
  - a `provenance` de cada valor do input (0.3).
- Campo do input que quem confirma não pode ler faz a confirmação ser **recusada** (409 genérico), nunca exibida pela metade. O humano não confirma o que não vê.
- O read model da base `confirmations_pending` (`scope: owner(aprumo.ConfirmationFor)`) lista as pendentes da pessoa.

### D5. `by_agent` e `Tainted` (fim da exceção de leitura)
- Toda escrita de agente grava `origin = by_agent` e o agente entre os autores (0.3, D11). Isso vale também quando a escrita foi confirmada.
- No `do` de handlers, valor `by_agent` é `Tainted`.
- A exceção da R1 em `docs/regras-de-decisao.md` ("leitura de `by_agent` liberada até `Tainted` na 0.3") perde o sentido. Remover o texto é editar `regras-de-decisao.md`, o que é **parada 5**: abra um PR separado, só com essa remoção, para o dono, e siga sem ele. Até o dono aceitar, vale o texto atual, que não conflita (só libera a leitura).

### D6. `access` escrito por agente
- Hoje o agente é recusado (decisão do dono, marcador `access` do §3.1). Com a 0.4, a escrita de `access` por agente vira confirmação (D2), e a regra do dono de step-up recente na escrita de `access` que libera Operation `sensitive` vale **para quem confirma**.
- Isso **não afrouxa** nada: o efeito só acontece com humano e step-up. Mesmo assim, é mudança em decisão registrada do dono, então **parada 5**:
  - prepare o código atrás da feature `confirm-access`, desligada por padrão;
  - escreva os testes;
  - deixe a pergunta em "Para o dono".
- Com a feature desligada, o comportamento continua o recusado de hoje.

### D7. Revogação de um principal (§7)
Revogar uma pessoa ou um agente (`principal.revoke`, `sensitive`, `role_admin`):
- remove as identidades, as delegações dadas e recebidas, e os cargos;
- cancela as confirmações pendentes;
- desativa os handlers agendados que agem como ele;
- revoga os Agents que só ele delegava;
- grava os Events.

O **desfazer** (Events estruturais causados por ele, mudanças em `access`) fica como lista no `base explain revoke <id>`, com cada efeito para um humano reverter. A base não desfaz sozinha.

---

## Marcos

### C1 — Delegação completa (se faltar)

**Entrega:**
- D1, com equivalência (proptest) contra o modelo da interseção.

**Testes de ataque:**
- Agente da pessoa P sem um grupo que P tem por grant: recusado.
- P perde o grant: o agente perde junto.
- Delegação com grupo que P não tem: a criação é recusada (não escalar).
- `act` diferente do registrado: 401.

### C2 — Confirmações

**Entrega:**
- D2, D3 e D4;
- rotas, read model e Events;
- `base explain` marca as Operations com confirmação.

**Testes de ataque:**
- Agente propõe grant: 202, nada muda; a pessoa confirma com step-up: aplica.
- Proposta do que seria recusado: mesmo status de sempre, nunca 202.
- Alvo muda entre a proposta e a confirmação: 409 e cancelada.
- Delegação revogada antes da confirmação: 404.
- Pessoa B confirmando a confirmação de A: 404 idêntico.
- Agente confirmando: 403.
- Confirmação sem step-up: 401 com `insufficient_user_authentication`.
- Input que quem confirma não lê: 409 e nunca exibido.
- Duas confirmações na mesma requisição: rota inexistente (405 ou 404).
- 61ª confirmação na hora: 429.
- A cadeia (aninhada e handler `causer`) com estrutural pede confirmação mesmo que a Operation de cima não seja estrutural.
- Os testes antigos de "agente recusado em estrutural" continuam valendo para quem **não** passa pela confirmação. Mudar asserções antigas é parada 5.

### C3 — `by_agent` como `Tainted`
- D5, com testes;
- PR separado para o dono.

### C4 — `access` por agente atrás de feature
- D6, com testes nos dois estados da feature.

### C5 — Revogação de principal
- D7.

**Testes de ataque:**
- Depois de revogar, nenhuma requisição do principal ou dos agentes dele passa.
- Confirmações pendentes viram 404.
- Handlers agendados dele não disparam.

### C6 — Revisão final e preparo da 0.4
Formato do L5:
- quatro revisores;
- CHANGELOG (202 para agente em Operation com confirmação; rotas novas);
- versão 0.4.0;
- parada da tag.

---

## Pendências
- Etiquetas de leitores e autores, `define_agent!`, `processor: llm`, `classify`, `agent_confirm: off`, e "grant que amplia audiência de algo escrito por agente pede confirmação": 0.9.
- `deliver` externo e `call` passam a pedir confirmação quando existirem (0.8), pela mesma D2.
- Da 0.3 (D-0096, **bloqueia a 0.4**): a caixa de entrada decide o envelope fora do Cedar (dono + grupo `aprumo.inbox_own`); antes de agentes chegarem à caixa, modelar `aprumo.Message` no Cedar (`scope: owner(aprumo.MessageTo)`), como a D9 pede.
- Da 0.3 (D-0100): aviso do `base check` quando a última data de feriado de um calendário está a menos de N dias (escolher o N; aviso, não brecha).
- Da 0.3 (D-0100): handler de `<Link>.created` que alcance só o Link do seu Event (o `id` do Link no Event, um `uses` que o aponte); a receita escuta a Operation enquanto isso.
- Da 0.3 (D-0105, **bloqueia a 0.4**): a execução de handler que um agente pôs em marcha (causer agente, ou Operation de agente que acordou um `system`, por toda a cadeia; `by_agent` no retrato do outbox) e pede `deliver` morre `deliver_by_agent` antes de qualquer efeito. A confirmação (C2) substitui essa recusa pelo rascunho; o teste `a_deliver_of_a_system_handler_an_agent_woke_dies` muda para "vira rascunho", nunca para "entrega".
- Da 0.3 (D-0108, revisão do PR #34): o `HandlerRun` escrito à mão fica fora da garantia (D-0099). Selar `HandlerRun` (só a macro o implementa) ou fazer o `base check` avisar de handler cujo `RUN` não veio do `define_handler!`; escolher na 0.4, antes de agentes executarem handlers.

---

## Decisões da revisão (rodada 1)

- **RV-1. A cadeia inclui handlers de qualquer `as`.**
  - Efeito externo (`deliver` não interno, `call`) ou estrutural de um handler `system`, cujo Event causador tenha sido gerado por agente, vira confirmação do `owner` do handler.
  - **Teste:** um agente cria Object; o handler `system` com `deliver(email)` responde 202 e nada sai.
- **RV-2. A confirmação prende o que foi exibido.**
  - O `GET` devolve `display_hash` = SHA-256 (JCS) de tudo o que mostrou: ids resolvidos (inclusive por `unique`), endereços reais, versões de alvos **e de destinatários**.
  - O `POST confirm` exige esse `display_hash`; divergiu, 409 e cancela.
  - Os efeitos assíncronos da cadeia (handlers no worker) carregam o conjunto confirmado e conferem de novo antes de agir; se divergiu, não agem (`skipped`).
- **RV-3. Autoridade na confirmação:** exige as duas ao mesmo tempo.
  - **A do agente no momento** (D1, o teto que ele tinha).
  - **A de quem confirma**, que é quem conta para "si mesmo", "não escalar" e step-up.
  - O `forbid` da base "agente não faz estrutural" passa a ler `context.confirmed_by`, e só é satisfeito com humano presente.
  - Isso substitui as duas formulações da D3 e da 0.9 D4.
- **RV-4. Modo exigido de quem confirma:** o mesmo modo que a Operation declara para cada alvo.
  - Alvo `reference` mostra só os campos `display`.
  - Alvo `read` exige `read`.
  - Continua valendo: nada do input fica oculto de quem confirma.
- **RV-5. Teto de propostas:**
  - `MAX_PENDING_CONFIRMATIONS = 50` por agente e por pessoa; acima disso, 429;
  - cada proposta conta no bucket `write`.
- **RV-6. Revogação de verdade.**
  - `principal.revoke` põe o principal no estado `revoked`, que bloqueia `identity.add` (409); só `aprumo.principal.restore` (`sensitive`, step-up) desfaz.
  - O revoke também remove os grants recebidos, as participações em equipe (0.5) e os Links `cedar_attr` que apontam para ele.
  - O revoke segue "não escalar" e a trava do último admin.
- **RV-7. Nomes da base:** `aprumo.confirmation.confirm`, `aprumo.confirmation.reject`, `aprumo.principal.revoke`. Rotas sob `/r/{raiz}/confirmations`, com `confirmations` entrando nos prefixos reservados (R17) e caso no trybuild.

## Decisões da revisão (rodada 2)

- **RV-8. Handler `system` reagindo a Event de agente** (substitui o teste da RV-1):
  - a Operation do agente executa normalmente;
  - no worker, o efeito externo ou estrutural do handler vira uma confirmação do `owner` do handler;
  - autoridade na confirmação = retrato reduzido do agente (gravado em `authority_snapshot`) ∩ quem confirma;
  - o 202 síncrono vale só para a cadeia `causer`, conhecida na chamada.
  - **Teste:** agente cria Object; o `deliver(email)` do handler `system` não sai, e surge uma confirmação para o `owner`.
- **RV-9. Handler `system` com Operation estrutural em `ops`** (promessa da 0.3 RV-8): passa a compilar, e todo efeito estrutural dele vira confirmação de um membro humano do `owner`, com step-up, qualquer que seja o causador.
