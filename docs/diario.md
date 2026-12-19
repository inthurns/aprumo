# aprumo — diário

## Para o dono
- [ ] Ruleset da `main` (Settings → Rules → Rulesets → `main`): desligar *Require extra approval for unattributed changes* (em *Require a pull request before merging* → *Additional settings*), para o merge autônomo não travar.
- [ ] No mesmo ruleset, em *Require status checks to pass*, adicionar `perf` e `tests-guard`.
- [ ] Ruleset da `main`: exigir revisão de CODEOWNERS (*Require review from Code Owners*), se ainda não estiver ligado. Sem isso um PR pode editar o próprio workflow do `tests-guard` (D-0011), e a isenção da D-0024 fica sem o dono no meio.
- [ ] No crates.io, a 0.1.0 dos cinco crates está yanked e a 0.0.1 não, o contrário do que `docs/release.md` previa. Conferir se foi de propósito (yank é seu, parada 1).
- [x] ~~**PR #27 (D-0030) espera você:**~~ feito: você autorizou e o renome foi declarado no corpo do PR. o `tests-guard` acusa dois testes removidos, `a_row_whose_seller_left_counts_for_nobody_during_the_grace` e `residue_sealing_a_row_or_editing_a_sum_counts_at_once`. Os dois fixavam o resíduo que a sua D-0030 manda fechar, e os testes novos afirmam a regra mais restritiva no mesmo cenário (lista no PR). Declarar o renome no corpo do PR é decisão sua (remover teste de ataque é parada): se concordar, acrescente ao corpo do #27 as duas linhas `tests-guard: rename aprumo-postgres::aggregates::a_row_whose_seller_left_counts_for_nobody_during_the_grace -> aprumo-postgres::aggregates::a_row_whose_seller_left_counts_for_her_during_the_grace` e `tests-guard: rename aprumo-postgres::aggregates::residue_sealing_a_row_or_editing_a_sum_counts_at_once -> aprumo-postgres::aggregates::sealing_a_row_hides_its_groups_during_the_grace`. O PR também explica como "carência ao selar" foi lida (escopo oculto, não `forbid` atrasado).
- [ ] **R2 (D-0066): decidir a R27 do plano 0.3.** Ela pede envelhecer `due_at`/`next_at` "pelo papel dono do banco nos testes, nunca pelo papel do app"; para não abrir exceção na lint sem você (regra da D-0024), os testes do R2 envelhecem pelo papel do app com `begin_root`, como o R1b. **Até você decidir, a R27 não está sendo seguida.** **A 0.4 também depende disso (D-0153):** o teste de confirmação vencida insere, pelo papel do app em `begin_root`, uma confirmação com `created_at` no passado (com o CHECK de `expires_at` e o gatilho do INSERT que impedem estender a validade), em vez de envelhecer pelo papel dono; a mesma decisão sua vale para ele. Arquivos: `crates/aprumo-postgres/tests/schedule.rs` (0.3) e o teste de vencimento da confirmação, `crates/aprumo-postgres/tests/confirmations.rs` (a criar no C2a). Duas saídas, suas: uma exceção nomeada (como a D-0039) para `crates/aprumo-postgres/tests/schedule.rs`, ou rever a R27 para aceitar o app com `begin_root`.
- [ ] **0.4, RV-9 (D-0142, parada 5):** a 0.3 RV-8 prometeu que um handler `system` com Operation estrutural em `ops` passaria a compilar na 0.4, com cada efeito virando confirmação de um membro humano do `owner`. Isso relaxa o §5 ("nenhuma estrutural" em `system`) e remove casos de trybuild sob CODEOWNERS. Não entra na 0.4 sem você; até decidir, `system` segue sem estrutural (e sem `sensitive`, que continua proibido em qualquer caso). Decidir: liberar (com confirmação por membro do `owner`, step-up) ou manter a proibição.
- [ ] **0.4, `owner` para si por agente (D-0142, parada 5):** o §12.1 manda confirmar todo Link estrutural de agente, inclusive o `cedar_attr: owner(...)` para a própria pessoa num Object criado pela mesma Operation (ex.: `open` do bank). Por agente, isso pede uma confirmação a cada pedido (o `base explain` avisa). Dispensar a confirmação nesse caso relaxa o §12.1: decisão sua.
- [ ] **0.4, caixa interna para a própria delegante (D-0172, parada 5):** aceita a exceção da caixa interna para a própria delegante (relaxa a letra do §4.1)? Isto é: uma entrega na caixa posta em marcha pelo agente de P, cujo único destinatário é P, entraria sem confirmação. Até a sua resposta, toda entrega posta em marcha por agente pede confirmação, inclusive para a própria P.
- [ ] **0.4, previstas (aparecem quando o marco chegar):** o PR que substitui a exceção de leitura `by_agent` da R1 (C3, D5, D-0144) e ligar a feature `confirm-access` (C4, D6, D-0147).
- [ ] **Tag da 0.3.0 (parada):** depois do merge do PR `r5-release-0.3`, no commit de merge: `git tag -a v0.3.0 <commit de merge> -m "aprumo 0.3.0" && git push origin v0.3.0`; aprovar o deployment `release` no Actions e me avisar. Nenhum merge de código da 0.4 entra antes dela (a revisão do plano é só docs). Eu faço o PR pós-0.3.0 (data no CHANGELOG, D-0118; conferência da release; versão seguinte na `main`).
- [ ] **Informativo (D-0052):** as entradas da `SANCTIONED` da lint para a 0012 (papéis `aprumo_worker_<n>`) espelham as de `aprumo_app`/`aprumo_shredder` e só restringem (limites de 5 s por papel). Nenhuma entrada nova entrou no preparo da 0.3; se quiser, confira as que já estão.
- [ ] Release 0.2.0: daqui não deu para rodar `gh attestation verify` (a rede da sessão não alcança `tuf-repo-cdn.sigstore.dev`). Se quiser a conferência completa: `gh attestation verify <nome>-0.2.0.crate --repo inthurns/aprumo` nos cinco `.crate`. (O docs.rs já foi conferido: a doc da 0.2.0 dos cinco crates compilou, `doc_status: true`.)

---

## Próximo passo (para uma sessão nova, que só vê o GitHub)
Estado em 2026-12-17: a `v0.2.0` saiu (tag do dono, workflow `release` verde). Ordem de trabalho (D-0038):
1. ~~PR `post-0.2.0`~~ (#24, feito): verificação da release, data do CHANGELOG, exceção da 0009 no B1 (desenho v24).
2. ~~PR `d0024-grace-window`~~ (#25, feito): isenção nomeada da lint para `tests/aggregates.rs`, sob CODEOWNERS, e prova por mutação da janela da carência.
3. ~~PR #27 `d0030-grace`~~ (feito): carência também para selar linha, editar valor somado e remover titular; renome dos dois testes autorizado pelo dono.
4. 0.3 (`docs/plan-0.3-reacoes.md`): marcos R1a → R1b → R2 → R4 → R3 → R5 feitos (#28, #30 a #35). Preparo da 0.3.0 no branch `r5-release-0.3` (D-0118 a D-0128): versão, CHANGELOG, README, exemplo com `after`/calendário/`Tick`, menores da revisão do PR #35. Falta: PR, revisão independente (dois focos), merge, **tag `v0.3.0` (parada, do dono)** e, depois da publicação, o PR pós-0.3.0 (data do CHANGELOG, conferência, versão seguinte na `main`).
5. Pendências da 0.2 que seguem: as de "rodada 3" e "PR #23" no `docs/plan-leitura-execucao.md`.
6. 0.4 (`docs/plan-0.4-confirmacao.md`): revisão do plano feita (#37, D-0130 a D-0172). **C1** (delegação: testes e registro, D-0173 a D-0175) no PR #38, branch `c1-delegacao`: revisão independente em curso; o merge espera a tag `v0.3.0`, como todo marco de código da 0.4. Depois: C2a.

## 2026-12-19 — C2a2: macros, catálogo e as duas bases (branch `c2a2-macros`, empilhado sobre `c2a1-esquema`)
- **Entrou:** `agents: allow | confirm | never` e `catalog::Agents`; `agent_structural`; transitividade de `agents:` nas aninhadas; `confirm` + `sensitive` e `confirm` + `writes_access` recusados; `writes_access` (setter com bound no `where`, E0277 com `on_unimplemented`, action sobre `access` recusada, criação com `access` no input, barreira de execução para qualquer ator, `call_structural` no worker); `display` com efeito (alvo, `self`, pai de `create`, exceção de principal); `confirmed_by` reservado; `aprumo.confirmations_own` e as recusas do `catalog!` (ninguém confirma; dono de handler que entrega); `personal` → `unique` (a, b, c, e); `authz::Entry` e as duas bases no executor (`Scope.entry`, `callable` exaustivo, `via` não é mais inserido); `base explain`; exemplos e fixtures; desenho v42 (§3.1, §4, §7, §12.1).
- **Decisões:** D-0228 a D-0233.
- **Pendências novas:** para o C2a3, a vista recusa alvo sem `display` de tipo só conhecido em execução (D-0230) e S-M6 nas entradas `Proposal`/`Confirmed` (D-0232).
- **Dono precisa:** nada novo.
- **Revisão, rodada 2:** barreira `structural_allowed` provada de novo com catálogo editado (D-0234); trybuild novo do handler com tipo `access` (D-0235); S-M6 em `Direct` vira controle e o S-M6 de verdade bloqueia o `propose` do C2a3 (D-0236); `display` em `parent`/`self.parent` (D-0237, desenho v43); `confirmations_own` para todo handler que entrega posto em marcha por agente (D-0238); E0277 com o nome do atributo e do tipo (D-0239); aninhada validada pelo catálogo (D-0240); menores (D-0241).

## 2026-12-19 — C2a1: esquema, versão e hashes (branch `c2a1-esquema`, empilhado sobre `c2a-confirmacao`)
- **Entrou:** migração 0018 (`objects.version` com gatilhos, as quatro tabelas da confirmação com RLS, partição, uma raiz por transação, GRANTs e AP012, a coluna `idempotency.confirmation`); `BASE_GRANTS`, `LATE_CHECKS`; `sweep_confirmations` e as constantes `CONFIRM_TTL`, `CONFIRMATION_RETENTION`, `CONFIRMATION_SWEEP_BATCH`; `aprumo::confirmation` (`ConfirmationId`, `DisplayHash`, JCS privado, os três domínios e hashes, `SUSPICIOUS_CHARS`); `wire::encode_input`. Testes de ataque antes, em commits próprios (`tests/confirmation_schema.rs`, `tests/link_lock.rs`, acréscimo em `tests/isolation.rs`, extensão do teste de varredura em `tests/schema.rs`). Prova por mutação de cada regra do AP012, dos contadores, do filtro `aprumo.*` e da trava do `self`; um mutante equivalente (a cláusula "viva" do DELETE, inalcançável com o CHECK de 24 h). Custo de `objects.version` medido (CHANGELOG). Desenho v41 (B1, §4.1). O teste de confirmação vencida insere pelo papel do app em `begin_root`, com `created_at` no passado, como a D-0153 já previa (item R27 em "Para o dono"). Verificação padrão inteira duas vezes seguidas, verde (629 testes no nextest em cada).
- **Decisões:** D-0218 a D-0223.
- **Pendências novas:** conferir `SUSPICIOUS_CHARS` contra o arquivo do UCD 15.0 quando `unicode.org` estiver acessível (D-0221); a montagem da declaração a partir das metas vai ao C2a3 (D-0223).
- **Dono precisa:** nada novo.
- **Revisão, rodada 1 (sem bloqueador):** janela das contagens refeita (D-0224, revê a D-0219): INSERT só da hora corrente em UTC ou de janela já fora da retenção, só a corrente cresce, limite numa função só (`aprumo.confirmation_retained_since()`), índice `(root, window_start)`; principais conferidos na criação (D-0225); `ConfirmationSweep`, mensagens com o culpado, teste da versão nula para o C2a3, `SUSPICIOUS_CHARS` ao lado do módulo, ordem de chaves no texto da declaração (D-0226, nota na D-0223). Testes do CHECK isolados (só AP012, linha `worker` também), worker de outra partição, shredder de outra raiz, `integration` e `system` não confirmam, `UPDATE OF type` em Link. Mutação: 71 mutantes, 70 caem; o que passa troca `>=` por `>` na retenção das confirmações e só difere no mesmo microssegundo do relógio do `DELETE`, que o teste não fixa sem `SET ROLE` (proibido pela lint). Custo de `objects.version` contra uma base só até a 0017 (CHANGELOG): `UPDATE` do app −52 a +41 µs, Link do app +39 a +190 µs, cinco execuções. Pendência nova na 0.6: o AP012 atrasa em até 30 dias o apagamento do `input` de uma confirmação.

## 2026-12-19 — C2a, passo 3: proposta de formato e API (branch `c2a-confirmacao`)
- **Entrou:** `docs/c2a-proposta.md`, com a migração 0018, a API pública, a sintaxe das macros, os hashes, as constantes e a divisão em C2a1, C2a2 e C2a3. Aprovada pelos dois revisores (segurança e correção/DX) em três rodadas, com as decisões D-0176 a D-0217. A rodada 1 trocou o `via = "confirmation"` (bloqueador: deixaria de aplicar um `forbid` da raiz por `via == "direct"`) por uma isenção da base por entrada tipada (`authz::Entry`). A rodada 2 levou essa entrada a todo ponto de decisão sobre agentes. A rodada 3 trouxe só menores. Sem parada. Próximo: C2a1 (branch `c2a1-esquema`, empilhado).

## 2026-12-19 — C1, delegação completa (testes e registro) (PR #38)
- **Entrou:** os quatro testes de ataque do C1: `an_agent_without_a_group_its_person_holds_by_grant_is_refused`, `an_agent_loses_a_grant_its_person_loses_at_the_next_call_reads_included`, `a_delegation_with_a_group_its_person_lacks_is_refused_whole` (em `tests/grants.rs`) e `an_act_other_than_the_registered_one_is_401` (HTTP), citando os que já cobriam; proptest do agente contra o modelo puro da interseção, com status do §12 por igualdade, aninhada e `forbid` que nomeia a pessoa (`tests/delegation.rs`, dois casos fixos e 80 aleatórios no nextest, 2000 no `perf`). Rodada 1 da revisão: a caixa interna e o `renounce` davam 403 a um `act` não registrado (agora 401, D-0175); `act` dentro de `act` agora é token inválido (D-0174); regra estrita da delegação com `permit` sem grupo escrita no §12.1 (desenho v40). Rodada 2: o 401 da caixa e do `renounce` vale para todo `Caller` não autenticado como agente (`sub` do agente sem `act`, agente de cargo sem o cargo, pessoa com `on_behalf_of`), com teste no executor e no HTTP, e o agente com delegação válida segue com 403 (controle); D-0175 ampliada.
- **Ressalva corrigida:** a rodada 1 registrou "verificação padrão inteira duas vezes seguidas, verde", e as duas passaram, mas o proptest era instável: a revisão o viu falhar em 3 de 4 execuções, porque a geração quase nunca deixava o `relay` do agente chegar ao permitido e a conferência de cobertura falhava. Agora a geração pende para o permitido, dois casos fixos garantem a cobertura, a contagem é por status e a persistência de falha é explícita (D-0173). Resultado: dez execuções seguidas do teste curto, todas verdes (76 a 96 s em debug, 42 a 51 chamadas conferidas por caso, todos os status possíveis vistos); a de 2000 casos em release (com `overflow-checks` e `debug-assertions`, como o job `perf`), verde em 1299 s (2002 casos, 89 480 chamadas conferidas, 44 por caso, todos os status possíveis vistos). Depois disso, verificação padrão inteira duas vezes seguidas, verde. Rodada 3 (menores finais): cobertura dos casos aleatórios contada à parte e exigida só no longo, com prova por mutação; banco apagado também na falha de um caso fixo; CHANGELOG e `ci.yml` ajustados.
- **Decisões:** D-0173, D-0174, D-0175.
- **Pendências novas:** nenhuma.
- **Dono precisa:** nada. O PR #38 espera a tag `v0.3.0` para o merge (nenhum código da 0.4 entra antes dela).

## 2026-12-18 — Revisão de coerência do PR #37 (branch `plan-0.4-revisao`, só docs)
- **Entrou:** atribuição falsa ao dono corrigida (D-0130 e D-0131 diziam "escolhida pelo dono"; ele não escreveu nada sobre a 0.4); a exceção da caixa interna para a própria delegante saiu (relaxa o §4.1) e virou pergunta; notas "Revista pela" nas decisões revistas; ajustes de coerência no plano (identidades na vista no C2a, `created_at` no gatilho, `CONFIRMATION_WAIT_STEP_MAX`, `freeze` até o C4, contagem de propostas depois do 403, lista de renome com sete Operations, RAR no "Depois da 1.0").
- **Decisões:** D-0172.
- **Pendências novas:** nenhuma.
- **Dono precisa:** responder a pergunta da caixa interna para a própria delegante (D-0172).

## 2026-12-18 — Revisão do plano 0.4, rodada 3, final (branch `plan-0.4-revisao`, só docs)
- **Entrou:** seção "Decisões da revisão (rodada 3, final)" (RV4-1 a RV4-16); o topo do plano diz RV4 > RV3 > RV2. `writes_access` só para agentes (o §5 e os trybuild `handler_access_*` não mudam) com barreira em execução para todo ator; confirm síncrono compara todos os efeitos; `MAX_PROPOSALS_PER_PERSON_PER_HOUR` antes da execução; `step_up_clients` e `client_claim` por `Issuer`; retrato v1/v2 com workers 0.3 parados; `no_confirmer`; primeira e última vista; AP012 para todo papel e ciclo de vida; `awaiting` em `work_index`; `confirm` devolve `Outcome`; CHANGELOG com "Upgrading from 0.3, in order". Linha nova no plano 0.6.
- **Decisões:** D-0162 a D-0171. Terceira rodada: a revisão do plano termina aqui (no máximo três).
- **Pendências novas:** possível parada futura se uma migração precisar desligar o AP012 (entrada sancionada na lint, do dono); erro da RV3-10 para atributos `personal` de tipo (0.6).
- **Dono precisa:** nada novo.

## 2026-12-18 — Revisão do plano 0.4, rodada 2 (branch `plan-0.4-revisao`, só docs)
- **Entrou:** seção "Decisões da revisão (rodada 2, passo 2 do roteiro)" (RV3-1 a RV3-19) e o corpo ajustado: `writes_access` explícito; vencimento testado por inserção (junto da R27); `Proposal` para `propose`/`confirm` sem mudar o `Outcome` de `execute`; retrato v2 do outbox (`snapshot_outdated` para v1); `objects.version` só na ponta `from` e recálculo dos efeitos; teto de espera total e limite por raiz; step-up com primeira vista, consumo atômico e `client_id`; proposta sem sonda grátis; 403 quando ninguém pode confirmar; menores (estado do agente, `display` de Person, AP012, `BORN_DEAD`, sales `place`, Known limits).
- **Decisões:** D-0152 a D-0161.
- **Pendências novas:** pendências de desenho por marco (R30) listadas no plano; resíduos no Known limits.
- **Dono precisa:** nada novo; o teste de vencimento entrou no item R27 já aberto.

## 2026-12-18 — Revisão do plano 0.4, rodada 1 (branch `plan-0.4-revisao`, só docs)
- **Entrou:** três revisores (executor, atacante, usuário do framework) leram o `plan-0.4-confirmacao.md`; a seção "Decisões da revisão (rodada 1, passo 2 do roteiro)" (RV2-1 a RV2-30) e o corpo reescrito: caixa por agente vira confirmação (a exceção para a própria delegante, escrita aqui, saiu pela D-0172); efeitos de handler confirmados no worker (`awaiting_confirmation`); step-up preso à confirmação e clientes de UI humana; proposta que roda a Operation desfeita; `objects.version` e hashes JCS; confirmações em tabela imutável; `agents: confirm`; API Rust e rotas HTTP fixadas; tetos; revogação com restaurar de dois humanos. C2 dividido em C2a/C2b/C2c; "Pronto quando" em todos os marcos. Linhas novas nas pendências dos planos 0.5 a 1.0.
- **Decisões:** D-0130 a D-0151.
- **Pendências novas:** RAR no step-up; bucket `write` das propostas (0.7); `SHRED_INVENTORY` das confirmações (0.6); equipes na revogação e `<Link>.created` (0.5); caixa para agentes e token de agente por cargo (0.9); renome das estruturais antigas para `aprumo.*` (1.0).
- **Dono precisa:** RV-9 e `owner` para si por agente (perguntas novas em "Para o dono"); a tag `v0.3.0`; segue a R27. Nada de `docs/design.md`, `docs/autonomia.md` ou `docs/regras-de-decisao.md` mudou.

## 2026-12-18 — PR #36, rodada 1 de correções
- **Rodada 1:** segurança aprovou; DX não (a lista de quebras do CHANGELOG comparava com a `main` intermediária, não com a 0.2.0). Corrigido, com os menores das duas (D-0129): quebras conferidas contra `v0.2.0` e API nova em "What is new"; `provenance` nas listas; âncoras restantes da rustdoc; desfecho da linha gravado antes do erro do `settle`; resíduo do cancelamento atrasado; o `to` do `aprumo.message.delivered`; exceção de pessoa no `reference`; `base fix` lê o `do` como expressão (teste antes).
- **Dono precisa:** nada novo (a tag; segue a R27).

## 2026-12-18 — 0.3 R5, preparo da 0.3.0 (branch `r5-release-0.3`)
- **Feito:** versão 0.3.0 (workspace, dependências internas fixadas, exemplos, snapshots); CHANGELOG `## 0.3.0` reescrito para quem conhece só a 0.2.0 (passos de atualização em ordem: fixar `=0.3.0`, `base fix`, `migrate` 0012–0017, senhas dos workers, `backfill_provenance` e `schedule` por raiz antes do worker, como listar as raízes, `aprumo.inbox_own`, um `worker::run` por partição com um `Executor` só) e lista de quebras conferida no código, sem diário de marcos (sem data até a publicação, D-0118); README da 0.3 com exemplo de handler, rotas da caixa, passos de operação e links absolutos para `v0.3.0`; README do `aprumo-postgres` com os papéis de worker; exemplo `examples/sales` com `after: 2 business_days`, calendário BR e `Tick` (D-0127); docs das macros (`uses` com `ref` chega `Tainted`, saídas do `Tainted`, `.trust` e o formato do `trust.lock`, campo-chave, `ROW_DEADLINE`, tabela de códigos); rustdoc sem referências ao plano (D-0126); `Executor::new` diz "um por processo".
- **Menores da revisão do PR #35:** cancelamento conferido na partida (D-0119), cancelamento em curso esperado e absorvido (D-0120), `max_attempts:<código>` (D-0121), reexecução que arquiva sob o Event gravado (D-0122), `#[non_exhaustive]` nos erros menos `ExecError` (D-0123), RV-35 substituída por `dead_handler_rows` com o feed na 0.7 (D-0124), `BORN_DEAD` público (D-0125). Achado: o `base fix` recusava handler com `deliver` (corrigido, teste antes).
- **Testes (antes):** commit próprio `958315b`; mutações na D-0128 (6, todas derrubam).
- **Desenho:** v39 (§5 `uses` com `ref`, transitórios e `max_attempts:<código>`, B1 cancelamento).
- **Dono precisa:** a tag (item em "Para o dono"); segue a R27.

## 2026-12-18 — PR #35, rodada 2 de correções
- **Rodada 2:** DX aprovou; isolamento não. Corrigido: as esperas de trava de uma linha, cada uma abaixo do `lock_timeout`, somavam além do `transaction_timeout` e fechavam a sessão; agora a transação da linha tem prazo do lado do cliente (`ROW_DEADLINE`, 3 s) e o worker cancela o comando em curso (`QueryCancel` em `WorkerSettings`, quebra) (D-0114); a raiz cuja linha perdeu a conexão vai para o fim da volta seguinte (`work_index.busy_until`, migração 0017) (D-0115); menores de DX: código de falha pelo nome da variante, leituras do catálogo de `migrate()` nomeadas, README com o callback, CHANGELOG (D-0116). O resíduo errado do B1 ("não pelas travas de outrem") foi corrigido e a D-0110 ganhou linha de revisão.
- **Testes (antes):** commit próprio `d43bf97`; mutações e testes achados por elas na D-0117.
- **Desenho:** v38 (B1).
- **Pendências novas:** a da 0.7 ganhou as tentativas gastas sob disputa (cerca de 2,8 h até `dead`).
- **Dono precisa:** nada novo (segue a R27).

## 2026-12-18 — PR #35, rodada 1 de correções
- **Rodada 1:** segurança aprovou; isolamento e DX não. Corrigido: a transação de uma linha e a devolução esperam trava só até `ROW_LOCK_TIMEOUT`/`WORK_INDEX_LOCK_TIMEOUT` e uma raiz não fecha mais a sessão (D-0110); a volta encerra nos erros do próprio worker, com o erro, e `Report::failed` diz quais raízes falharam e por quê; `run` entrega cada `Report` a um callback (D-0111); `migrate()` nomeia o índice ou o `CHECK` que falhou depois do commit, um Event de entrega por execução mesmo quando ela volta, e menores (D-0112).
- **Testes (antes):** commit próprio `f556abe`; mutações e testes achados por elas na D-0113.
- **Desenho:** v37 (B1, §5.1).
- **Pendências novas:** na 0.7, a raiz muito disputada que perde toda volta pelo `lock_timeout`.
- **Dono precisa:** nada novo (segue a R27).

## 2026-12-18 — 0.3 R5, correções da revisão final (branch `review-reacoes`)
- **Achados corrigidos:** o `seq` da raiz contava quantas pessoas liam o Object (um Event de entrega por mensagem; agora um por execução, D-0104); agente entregava sem a confirmação da 0.4 (agora `deliver_by_agent`, por toda a cadeia, D-0105); uma raiz travada parava a volta da partição (agora `failed_roots` e `WORK_INDEX_LOCK_TIMEOUT`), login de worker que troca de papel (recusado no `begin_root`) e resíduo de tempo da partição no desenho (D-0106); a 0015/0016 liam tabelas da 0.2 dentro da transação das migrações (agora `CONCURRENTLY`/`NOT VALID` depois do commit, D-0107); causer sem identidade, `reference` em todo alvo tomado, `reveals` pelo tipo da linha, docs, CODEOWNERS (D-0108).
- **Testes (antes):** commit próprio `3479ba7`; mutações na D-0109.
- **Desenho:** v36 (§4.1, §5, §5.1, §12.1, §14, B1).
- **Pendências novas:** na 0.4, a confirmação no lugar de `deliver_by_agent` e selar `HandlerRun` (ou aviso do `base check`).
- **Dono precisa:** nada novo (segue a R27).

## 2026-12-18 — 0.3 R5, revisão 1 do endurecimento (PR #34)
- **Rodada 1:** segurança não aprovou (uma Operation escrita à mão, com `Runnable` e `Write` públicos, recebia `self` e alvos sem `read` inteiros e gravava o que leu com menos autores); DX aprovou com menores.
- **Corrigido (D-0102):** o executor entrega ao `check`/`apply` só o que a declaração deixa ler, e o derivado leva os autores de tudo o que foi entregue (o atributo de um `reveals` inclusive); a alegação `Input` nomeia o campo; o backfill devolve cada linha uma vez só (coluna nova na 0017, ainda não publicada) e o Event lista as linhas; sem `Authored<MoneyDelta>`/`<QtyDelta>`; `Claim` não exaustivo; textos de `.trust`, `Backfill.done`, resíduo do `Input` no desenho §4; uma linha por pendência remarcada nos planos 0.4, 0.6, 0.7 e 1.0.
- **Testes (antes):** commit próprio `b00650e`; o de `reveals` veio com a correção (D-0103).
- **Dono precisa:** nada novo (segue a R27).

## 2026-12-18 — 0.3 R5, endurecimento (branch `r5-final`, PR #34)
- **Feito (bloqueia a tag):** autoria que o app não forja (D-0098): `WriteArg` selado por argumento (o `define_operation!` não gera mais `impl`), `Source` opaca, `Authored::__aprumo_read` removido, e o executor confere cada alegação (`Input`, `Read`) contra o valor que ele mesmo carregou; o que não confere vira `derived`, e os autores de um `Read` vêm do banco.
- **Feito (pendências do R5, D-0099):** `.trust` por chamada; o backfill devolve as linhas `provenance_unknown` dentro do teto; linhas `dead` por página com cursor, `malformed_row` nascida morta, trava compartilhada e índice (migração 0017); `.id()` num `Tainted` com erro que diz as saídas; erro do `deliver` no argumento; teste HTTP do 429 `too_many_waiting`. `STUCK` fica por processo (nota no teste).
- **Adiadas com motivo no plano (D-0100):** teto e retenção das nascidas mortas, recuo do `Tick` no teto, trava de `work_index`, revisita no reinício e filtro da caixa (0.7); aviso do calendário e handler de `<Link>.created` (0.4); agenda órfã (0.6); exemplo com `after`/`Tick` (preparo da 0.3); teto de desempenho em release (1.0).
- **Testes (antes):** commit próprio `42db11f`; implementação em `bfbd35d` (os testes que vieram com ela estão na D-0101).
- **Prova por mutação:** 15 mutações, todas derrubam (D-0101).
- **Dono precisa:** nada novo (segue a R27).

## 2026-12-18 — 0.3 R3, revisão (PR #33)
- **Rodada 1:** segurança e DX não aprovaram (tudo ou nada da entrega era oráculo das permissões de terceiros, provado no banco; teste de raiz que passava por acaso; docs das macros; receita com N² mensagens; paginação sem teste). Corrigido em `814d610..e996ede` (D-0093 a D-0097).
- **Rodada 2:** as duas aprovaram. Ajustes de texto aqui: o resíduo do Event `aprumo.message.delivered` (nomeia o destinatário) no desenho §5.1, D-0093 e CHANGELOG; pendência de o feed da 0.7 nunca mostrar o `to` a terceiros.
- **Desempenho local:** os ~39 min do `perf` em release vinham de 295 bancos de teste deixados por mutações interrompidas; sem eles, ~30 min (D-0097).
- **Pendências novas:** as da rodada 2, no plano.
- **Dono precisa:** nada novo (segue a R27 do R2).

## 2026-12-18 — 0.3 R3, revisão 1 (PR #33)
- **Rodada 1:** segurança e DX não aprovaram. O principal: o "tudo ou nada" por execução era oráculo sobre a permissão de terceiros (a caixa do causer e os `op!` dependiam de um co-destinatário ler). Corrigido: entrega por destinatário, sem sinal (D-0093).
- **Também:** portão 403 antes de 400/404, paginação com 51 mensagens, cursores de outro read model ou chamador, raiz com SQLSTATE exato (D-0094); um teto só para `op!` e `deliver`, forma e imutabilidade da mensagem no banco, índice `message_to`, `shown()` com `StoredValue`, receita em `comment.post` (sem N²), docs das macros, CLI com `TrustCall` e `:` (D-0095); caixa fora do Cedar registrada como divergência que bloqueia a 0.4, RV-33 marcada como revista (D-0096).
- **Testes (antes):** commit próprio `814d610`; implementação em `fcf4d82`; teste de `op!` e `deliver` no mesmo teto depois.
- **Prova por mutação e desempenho:** D-0097.

## 2026-12-18 — 0.3 R3, `deliver` e caixa de entrada (branch `r3-deliver`, sem PR)
- **Feito:** `deliver(pessoa, fields: [...], channel: inbox)?` no `do` (destino só handle limpo de `Person`; `Tainted`, `Contact`, e-mail não compilam); o worker confere cada destinatário por si (D-0093): quem lê tudo o que o handler leu recebe, quem não lê fica de fora sem sinal, e nada mais depende disso (a primeira versão, tudo ou nada com `skipped`, era oráculo e saiu na revisão 1); mensagem como Object da base `aprumo.Message` com `aprumo.MessageTo`/`aprumo.MessageAbout`, sem copiar valores; migração 0016 só com gatilhos (AP010/AP011); caixa `aprumo.inbox` e rotas `messages/<id>` (`read`, `archive`) para quem tem `aprumo.inbox_own`; `catalog!` exige o grupo; `trust.lock` com `deliver<i>.to`; receita `notify_mention` sem `#[ignore]`.
- **Decisões:** D-0088 a D-0092 (o gestor `aprumo.inbox` do RV-33 não foi feito: mais restritivo, D-0090).
- **Testes (antes):** commit próprio `52d3ca2` (trybuild, Postgres, CLI).
- **Prova por mutação:** 36 mutações, 32 derrubam testes; 12 sobreviveram na primeira passada e ganharam teste em commits próprios (`338d182`, `95556c8`, `83a9afe`); as que ficam sem prova são defesas redundantes ou inalcançáveis por dado, listadas (D-0092).
- **Próximo:** revisão independente (dois focos), PR do marco.

## 2026-12-18 — 0.3 R4, revisão (PR #32)
- **Rodada 1:** segurança e DX não aprovaram (lavagem de autoria por Link, `.trust` contornável por UFCS, backfill tornando Link desconhecido limpo, execuções perdidas antes do backfill, `trust.lock` só pelo fonte). Corrigido em `edaa2fd..eabe6a9` (D-0080 a D-0087).
- **Rodada 2:** as duas aprovaram. Ajustes de texto aqui: D-0086 corrigida (a forja por função auxiliar existe); a selagem de `WriteArg`/`__aprumo_read` vira pendência que **bloqueia a tag 0.3** (condição da segurança); CHANGELOG manda fazer o backfill de todas as raízes antes de ligar o worker da 0.3.
- **Pendências novas:** as menores da rodada 2, no plano.
- **Dono precisa:** nada novo (segue a R27 do R2).

## 2026-12-18 — 0.3 R4, revisão 1 (branch `r4-tainted`, PR #32)
- **Revisão (dois focos, rodada 1):** os dois NÃO APROVADO. Corrigido, item a item:
  1. Autoria por Link: `to` de Link criado com os autores de quem o escolheu (`many` por caminho); ids de `op!` levam os autores do Link por onde vieram; a base escreve como um autor por `owner`; `if_authored_by_causer` não compila em `system` (D-0080).
  2. `.trust` só pelo `op!` (`TrustKey`), lugares em `HandlerMeta::trusts`, worker recusa `.trust` não declarado e chave sem `.trust` (D-0081).
  3. e 4. Estrutural com `by: null` não é limpo; proveniência não gravada mata a linha `provenance_unknown`, re-tentável após o backfill; Event `untrusted` com `target` (D-0082).
  5. `base check` lê os `.trust` do catálogo (D-0083).
  6. Notas nos erros de compilação e span no valor do campo (D-0084).
  7. `trusted()`/`authored_by_causer()` sem parar; resíduo R7 escrito (D-0085).
  - Menores: D-0086 (inclui o teste de ids que falhava ao acaso).
- **Testes (antes):** commit `edaa2fd`; depois, dois testes para mutações que sobreviveram.
- **Prova por mutação:** 21 mutações, todas derrubam testes (D-0087).
- **Próximo:** rodada 2 da revisão.

## 2026-12-18 — 0.3 R4, proveniência e `Tainted` (branch `r4-tainted`, sem PR)
- **Feito:** migração 0015 (`objects.attr_meta`, `links.provenance`) e `Executor::backfill_provenance` em lotes por raiz (passo de adoção no CHANGELOG); setters com `Input<T>`/`Authored<T>`/derivado; `provenance` na leitura só com origem e contagem; alvos por Link `ref` chegam `Tainted`, com `if_authored_by_causer()?`/`if_trusted()?`; Link estrutural sem proveniência ou de agente: `skipped` (`untrusted`); campos chave de `op!` exigem valor limpo ou `.trust`; worker reconfere (`call_untrusted`); `base check --trust-lock`.
- **Decisões:** D-0073 a D-0079 (o literal também é derivado, mais restritivo que o §4.1, escrito no §4 do desenho v31; `Tick` segue sem leitura na 0.3).
- **Testes (antes):** commit próprio com os testes de ataque do plano; depois, cinco testes a mais para mutações que sobreviveram.
- **Prova por mutação:** 17 mutações, todas derrubam testes (D-0079).
- **Quebras de API:** `apply`/`check` recebem `Input<T>`; setters `impl Given<T>`; `encode_object(&Loaded)`; `Effect` com `source`; `Scope::field` com `KEY` (CHANGELOG).
- **Próximo:** revisão independente (dois focos) e PR; depois o R3.

## 2026-12-18 — 0.3 R2, depois da revisão 3 (branch `r2-tick`, PR #31)
- **Revisão 3:** segurança APROVADO; DX NÃO APROVADO com dois importantes. Rodadas esgotadas: corrigido pela opção mais restritiva (R1), sem nova rodada.
  - **P1:** leitura `worker::skipped_ticks` para o operador (o `run` descartava o `Report`); `run` recusa partir com relógio adiantado (`ClockAhead`).
  - **P2:** a agenda pulada vai para o fim da rodada (`SKIPPED_TICK_BACKOFF`, 10 min), sem prender linhas vencidas da partição.
  - **P3:** a trava do `work_index` a cada arrendamento ficou na pendência de perf do R5. Desenho "Execução (0.3)" sem "que vencem agora".
- **Decisões:** D-0072.
- **Testes (antes):** `a_skipped_schedule_goes_to_the_back_of_the_round`; os testes do cron mudado e do processo antigo leem o pulo por `worker::skipped_ticks`.
- **Prova por mutação:** 4 mutações; 3 derrubam testes; a recusa `ClockAhead` sobrevive (sem como testar, registrada).

## 2026-12-18 — 0.3 R2, revisão 2 (branch `r2-tick`, PR #31; última rodada)
- **Revisão (dois focos, rodada 2):** os dois NÃO APROVADO. Corrigido:
  - **A (segurança):** a linha de `after` não contorna mais o teto da fila: fica em `waiting` até vencer e entra na fila no arrendamento só com vaga (índice travado); a fila nunca passa de `MAX_PENDING_PER_ROOT` (D-0068 revista).
  - **B:** a agenda que o binário lê diferente aparece em `Report::skipped_ticks` a cada visita (o índice continua apontando para ela); início de processo ou `ticks_since` adiantado mais de `MAX_CLOCK_AHEAD` não vale; a regra do deploy que muda um `Tick` está escrita. A ordem declarada ficou pendência (D-0070).
  - **C:** raízes de antes da 0.3 sem linha no índice precisam de `Executor::schedule` (CHANGELOG e doc); o `create_root` escreve a linha mesmo sem `Tick`; binário sem `Tick` não abre transação nem procura raízes para alinhar (D-0071).
  - Menores: D-0066 e "Para o dono" citam a R27 e dizem que ela não está sendo seguida até a decisão; os dois 429 como resíduo R7 nas pendências.
- **Decisões:** D-0066 e D-0068 revistas; D-0070 e D-0071.
- **Testes de ataque (antes):** `rows_of_an_after_enter_the_queue_only_when_it_has_room`, `an_older_process_that_wins_and_exits_leaves_the_skip_visible`, `a_since_ahead_of_the_database_clock_is_ignored`, `a_root_from_before_0_3_is_scheduled_by_executor_schedule_not_by_the_worker`, `create_root_writes_the_index_row_even_without_a_tick`; o teste do cron mudado passa a exigir o pulo visível.
- **Prova por mutação:** 9 mutações, uma a uma; 8 derrubam testes; o lado do próprio processo adiantado sobrevive (sem como testar) e está registrado como não provado (D-0070).
- **Dono precisa:** decidir a R27 (item em "Para o dono").

## 2026-12-18 — 0.3 R2, revisão 1 (branch `r2-tick`, PR #31)
- **Revisão (dois focos, rodada 1):** os dois NÃO APROVADO. Corrigido:
  - **S1 (segurança):** a entrada nova `set_config` sancionada na lint para `tests/schedule.rs` saiu (relaxar a lint pede o dono, D-0024), e o helper que rodava SQL arbitrário como superusuário também; os testes envelhecem pelo app com `begin_root`, como o R1b. A divergência do texto do plano está nas pendências e em "Para o dono".
  - **I1/I2:** identidade de cada agenda (`schedules.spec`) e quem alinhou por último (`work_index.ticks_since`, migração 0014): o worker semeia `Tick` novo e recalcula o mudado (cron ou fuso, inclusive o parado em `infinity`) na primeira visita de um processo que começou depois; a rodada acha essas raízes; o binário que começou antes nem dispara nem reescreve agenda que lê diferente (o último a começar vence; sem vai e volta).
  - **I3:** linhas de `after` contam em `waiting` (`MAX_WAITING_PER_ROOT`, 429 `too_many_waiting`), não na fila.
  - Menores: erros que nomeiam calendário e fuso (`UnknownZone`, `LocalTime`), mensagem do cron sobre `/passo`, `Display` do `Tick` como se escreve, `refresh_index_tick`, `MAX_AFTER_DAYS` derivado, `Executor::new` confere os calendários (e os que os handlers usam), desenho e CHANGELOG dizem que o `explain` de um `Tick` num fuso não mostra o instante, comentário do "estritamente depois". O Event de `Tick` parado e o exemplo de ponta a ponta viraram pendência.
- **Decisões:** D-0066 revista; D-0067 a D-0069.
- **Testes de ataque (antes da implementação):** 7 no Postgres (cron mudado com binário antigo e rollback, fuso mudado, `Tick` novo numa rodada, linhas que esperam com teto próprio, fuso desconhecido no `create_root`, calendário recusado pelo `Executor`).
- **Prova por mutação:** 18 mutações uma a uma, mais 2 em par. 15 derrubam um teste sozinhas; 3 sobrevivem sozinhas por ter outra camada: o filtro de identidade no disparo, no SQL e no `TickSet::find` (desligados juntos, cai), e a pré-conferência do teto de espera em Rust (o SQL cobre; desligados juntos, cai). Detalhe na D-0067 a D-0069.
- **Dono precisa:** o item do R2 em "Para o dono" (só se quiser o texto do plano).

## 2026-12-18 — 0.3 R2: `after`, calendários e `Tick` (branch `r2-tick`)
- **Entrou:** `aprumo::schedule` (datas, calendários, cron de cinco campos); `define_calendar!` e `catalog! { calendars }`; `after: 30m` e `after: N business_days(cal)` (vencimento na gravação, além de 365 dias nasce morto `after_too_far`); `on: Tick("cron"[, tz: cal])` só `system`, sem `self`, causer nem `after`; migração 0013 (`aprumo.schedules`, `work_index.next_tick`, um disparo por linha do outbox); semeadura no `create_root` e `Executor::schedule`; disparo no worker (perdidos viram um, teto de pendentes, handler desconhecido espera, fuso conferido no início); `base explain` do `after`, do próximo disparo e do calendário; `base check`/`fix` com calendário e `Tick`. Fusos pelo Postgres, sem dependência nova.
- **Decisões:** D-0061 a D-0066.
- **Testes de ataque:** 20 casos trybuild novos (segundos, dois dias, nunca dispara, campo fora da faixa, nomes, causer, `self`, `after` num `Tick`, `Tick.x`, fuso e calendário não listados, `after` zero e acima do teto, dias úteis acima do teto, feriado inválido, fora de ordem, fim de semana inteiro, fuso malformado, sem fuso, dia inválido); `tests/schedule.rs` no Postgres (17: semeadura, perdidos, dois workers, partição e raiz, handler desconhecido, teto, descoberta por `next_tick`, linhas e `HandlerRun` malformados, `after` por duração, dias úteis e tetos, fuso desconhecido, cola contra o modelo puro e horário de verão); proptests puros; a receita `escalate_sla` compila (roda no `declarations`).
- **Prova por mutação:** 36 mutações (21 no Postgres e no worker, 15 nas macros e no `Cron`). 34 derrubam um teste (as 15 de macro aplicadas juntas numa rodada do trybuild, que mudou exatamente os 15 casos visados e nenhum outro; as do Postgres uma a uma); o `SKIP LOCKED` (três camadas) e o filtro de handlers conhecidos no SQL (duas) sobrevivem sozinhos e caem com as camadas juntas. Não mutados: a marca `tick` na chave (nenhuma chamada de `Tick` existe no R2) e a constante que força o `META` de um handler fora do catálogo (o `catalog!` também avalia). Detalhe nas decisões.
- **Pendências novas:** "R2, o que ficou" em `plan-0.3-reacoes.md`.

## 2026-12-17 — 0.3 R1b, revisão 1 (branch `r1b-worker`)
- **Entrou:** `TooManyStuck` antes de arrendar e estado atômico das presas; toda falha da linha classificada (transitória volta, definitiva `dead` com código preciso, sem "pega tudo"); linha malformada morre sozinha; teto de `op!` no `Scope::call`; `context.via` (`direct`/`handler`) e campos `aprumo.handler`/`aprumo.cause`; `dead_handler_rows`; alvo só referenciado sem atributos; um `System` só; o exemplo do worker roda também `review_reassigned`.
- **Decisões:** D-0058 a D-0060; D-0053 (divergência do S7) e D-0056 (prova por mutação corrigida).
- **Testes de ataque:** `more_hand_written_runs_die_with_their_precise_reason` (`call_unlisted`, `call_creates`, `call_target`, `call_input`, `too_many_effects`, `target_shape` ×2, `do_panicked`), grant e cargo ganhos depois do Event, delegação mudada (agente), `skipped` (guard, alvo sumido, ilegível), `system` com `owner` sem o grupo, `context.via` (handler e direto), campos de causa, presas sem matar linha alheia, linha malformada, leitura das mortas; RLS forçado no teste de `app.root` alheio; `worker_partition` em toda tabela com `root_isolation`; `via` no `Authorizer` e no `Catalog::check`.
- **Prova por mutação:** 20 guardas novas mutadas; 17 derrubam um teste sozinhas (o `via` padrão do `Authorizer` só pelo teste próprio no `aprumo`, porque no executor o `Scope` sempre diz); três sobrevivem sozinhas por serem camadas duplas (presa no meio da linha × antes do arrendamento; teto do `op!` × teto do worker) e caem com as duas desligadas.

## 2026-12-17 — 0.3 R1b, revisão (PR #30)
- **Rodada 1:** segurança e DX não aprovaram (presas matando linhas de outras raízes; testes de ataque da RV-25/RV-26 e do `skipped`; `context.via`; exemplo sem `system`; linhas mortas sem leitura). Corrigido em `fafde4e` (D-0058 a D-0060; D-0053 e D-0056 emendadas).
- **Rodada 2:** as duas aprovaram. Menores feitos aqui: o exemplo confere `large` e diz quem é o causer; nota de um processo por partição em `MAX_STUCK_RUNS`; CHANGELOG avisa da mudança no schema Cedar gerado. O resto como pendência no plano.
- **Pendências novas:** as menores da rodada 2, em `plan-0.3-reacoes.md`.
- **Dono precisa:** nada.

## 2026-12-17 — 0.3 R1b, parte 2: retry, exemplo do worker e policy por consulta (branch `r1b-worker`)
- **Entrou:** `Executor::retry_handler` (`aprumo.handler.retry`), `examples/sales/examples/worker.rs` no job `test` da CI, passo "rodar o worker" no README; a policy de partição passa a conferir o `app.root` uma vez por consulta (a rodada de justiça caiu de ~10 s para ~2 s em debug).
- **Decisões:** D-0057.
- **Testes:** `an_admin_retries_a_dead_row_and_only_one_that_can_change`; mutações do `retry` (linha nascida morta, admin) e da policy nova derrubam seus testes.

## 2026-12-17 — 0.3 R1b, parte 1: handlers executados (branch `r1b-worker`)
- **Entrou:** migração 0012 (outbox, `work_index`, `partition_of`, papéis `aprumo_worker*`, policy de partição em toda tabela de raiz); passo 10 do executor (linhas do outbox, retrato, tetos de profundidade e de pendentes); `aprumo_postgres::worker` (arrendamento, uma transação por linha, autoridade `causer`/`system` na hora, `do` com limite de tempo, reconferência de cada `Call`, chaves da base, retenção); `catalog!` recusa `system` que acorda `causer`; HTTP recusa chave `aprumo/` (400) e responde 429 fixo no teto.
- **Decisões:** D-0052 a D-0056.
- **Testes de ataque** (`tests/worker.rs`, Postgres 17): perda de cargo ⇒ `dead`; repetição sem duplicar; raiz A nunca sob `app.root` de B; worker de outra partição com `app.root` lê zero e não escreve; sem `app.root` só a própria partição do índice; linha envenenada morre no teto sem atrasar as outras; falha transitória volta com espera; dois workers sem a mesma tentativa; `HandlerRun` à mão (fora de `calls`, trocada, `sensitive`, estrutural, fora de `ops`) ⇒ `dead` sem efeito; laço com três `op!`; vinte Links ⇒ vinte linhas; teto de profundidade; teto de pendentes (e 429 byte a byte no HTTP); causer `System` ⇒ `dead`; `do` sem fim ⇒ `dead` por tempo; chaves `aprumo/` recusadas; retenção; justiça (`#[ignore]`, release, teto 10 s). Mais um `compile_fail` (`handler_system_wakes_causer`).
- **Prova por mutação:** 19 mutações; 17 derrubam um teste; duas sobrevivem sozinhas por serem camadas duplas (restritiva da `work_index` × `worker_discovery`; recusa de `aprumo/` no HTTP × no executor), e caem quando as duas camadas são desligadas juntas. O limite de tempo do `do` não foi mutado (o teste ficaria preso).

## 2026-12-17 — `perf` em release (PR `perf-forbid-evals`)
- **Entrou:** o job `perf` compila em release. O teste das 5 000 avaliações Cedar passava do teto às vezes no `dev` (falhou na `main` depois do #26 e no #27 antes de repetir).
- **Decisões:** D-0051.
- **Pendências novas:** teto de desempenho próprio para release (R5, D-0051), em `plan-0.3-reacoes.md`.
- **Dono precisa:** nada.

## 2026-12-17 — 0.3 R1a: handlers declarados (branch `r1a-handlers`)
- **Entrou:** `define_handler!` (tipos de Event, `as: causer | system(owner, ops)`, `uses` só `self` e Links estruturais, `do` só com `guard!`/`op!`), `catalog! { handlers }` com as conferências de compilação (tipo gerado por alguma Operation, com sugestão; `op!` listado; dono listado; ciclo com caminho; nomes da base), `triggers` exato e transitivo, `base fix` e o binário `base-fix` (só fonte), `base explain` com tipos gerados e handlers, e um handler `causer` e um `system` no `examples/sales`. Nada roda handlers ainda (R1b).
- **Decisões:** D-0042 a D-0050.
- **Testes de ataque:** 24 casos `compile_fail` novos (`handler_*`, `triggers_*`, `catalog_name_*`, `catalog_group_aprumo`), `pass/handlers.rs`, receitas do §5/§14 (as de releases futuras `#[ignore]` com a release) e 8 testes do `base fix`.
- **Prova por mutação:** cada conferência desligada derruba ao menos um caso (24 mutações). A exceção é a recursão nas aninhadas, mutante equivalente (D-0043).
- **Desenho:** v25 (§4 `handlers` no `catalog!`; §5 tipos, `triggers`, `uses`, `do`, teto do `system`; §14 receitas na sintaxe real).
- **Revisão 1 (dois revisores, "não aprovado"):** o `do` alcançava o registro de chamadas com identificador cru, e alvos e `Id` podiam ser inventados. Agora handles e ids são da `aprumo`, com marca por execução, traits selados e locais higiênicos (D-0048); `guard!`/`op!` sem `?` não compilam; `owner` precisa dos grupos de `ops`; `base fix` falha em arquivo ilegível; testes que rodam o `do` gerado, snapshot do `explain` dos handlers do sales, e o `base fix` conferido contra o código que compila. Pendências do R1b no plano (reconferir `Call` no worker, chave por iteração e alvo, `do` com limite de tempo, causer `System`).
- **Revisão 2:** testes escritos antes de cada correção (todos falhavam antes). Tipo do `op!` amarrado ao do módulo (um `use` no `do` não troca o tipo), locais gerados todos higiênicos, atributos recusados no `do`, `op!` sem `?` só fechando bloco, chamadas descartadas quando o `do` erra, alvos conferidos contra o `uses`, mensagens que nomeiam o Link ou o atributo estrutural, e `base fix` que não escreve nada quando não lê algo (D-0049). Testes novos do caminho legítimo do `Id` e de handlers em `Link.created/removed`, `Type.updated` e escrita nomeada, conferidos pelo `catalog!` e pelo `base fix`.
- **Revisão 3 (última):** testes antes de cada correção. Um `op!` dentro dos argumentos de outro pegava o índice dele (com `use .. as ..`, rodava uma Operation sensível): agora não compila, e o índice é a posição na lista. A falha de `guard!`/`op!` gruda no `Scope` e derruba a execução mesmo com o `Result` descartado (bloco rotulado, closure, `if` como valor); `async` no `do` não compila; `one`/`all` conferem o modo, e `WrongTarget` diz o declarado e o pedido. `base fix`: `catalog!` sem `handlers` não acorda nenhum, catálogo ilegível ou duplo e `triggers` que não é lista não escrevem nada, motivos explícitos, sem listas impressas quando falha (D-0050).
- **Dono precisa:** nada.

## 2026-12-17 — 0.3: revisão do plano, rodada 3 (PR `plan03-r3`)
- **Entrou:** RV-19 a RV-36 no plano da 0.3 (worker como função de biblioteca, uma transação por linha do outbox, `aprumo.work_index` sem payload para o worker achar raízes, grafo de handlers sem ciclo, `Tainted` estático, `Authored<T>` sem `From<T>`, `deliver` que não vira oráculo, R1 dividido em R1a/R1b e a ordem R1a → R1b → R2 → R4 → R3).
- **Decisões:** D-0041. Última rodada (o roadmap limita a três).
- **Pendências novas:** `on: <Tipo>.updated(attr)`.
- **Dono precisa:** nada.

## 2026-12-17 — D-0030: carência ao selar, à soma e ao titular removido (PR `d0030-grace`)
- **Entrou:** o registro de mudanças passa a ter valores somados, atributos `access` e Links `cedar_attr`; na consulta, soma e titular valem como eram `grace` atrás; o `forbid` vê a linha agora e antes; uma linha selada na carência nunca conta e deixa o escopo inteiro sem grupo, em todo combo, até a carência passar (revisão de segurança: ocultar só os grupos dela vazava a tupla cruzando combos); teto `MAX_AGG_LINK_CHANGES`. Desenho §10, doc da macro, `explain`, CHANGELOG (`Unreleased`).
- **Decisões:** D-0040 (com dois revisores da escolha).
- **Pendências novas:** a pessoa × o próprio agente no agregado; `dimension_changes` com mais dados no shredding (0.6).
- **Dono precisa:** saber que "carência ao selar" virou "escopo oculto durante a carência", não "`forbid` atrasado" (atrasar seria parada 5). Está no PR.

## 2026-12-17 — D-0024: a janela da carência com prova por mutação (PR `d0024-grace-window`)
- **Entrou:** `age_changes` (o superusuário data as mudanças para trás, com `app.root` da transação e as checagens de raiz ligadas); `the_grace_ends_exactly_at_its_bound` (uma hora antes do fim da carência valem os valores antigos, uma hora depois os novos); o `set_config` sancionado na lint só nesse arquivo, uma vez; `tests/aggregates.rs` e `tests/lint.rs` sob CODEOWNERS.
- **Decisões:** D-0039.
- **Pendências novas:** nenhuma.
- **Dono precisa:** a revisão de CODEOWNERS no ruleset (já em "Para o dono") é o que faz a exceção ter o dono no meio.

## 2026-12-17 — Release 0.2.0 e decisões do dono (PR `post-0.2.0`)
- **Release verificada:** a tag `v0.2.0` aponta para `1e3ade7` (merge do #23); o run `release` 50098135318 terminou verde (`package` e `publish`). O `cksum` da 0.2.0 no índice dos cinco crates é igual ao `SHA256SUMS` impresso pelo run, e igual ao SHA-256 dos `.crate` baixados de `static.crates.io`. Cada `.crate` tem atestação de proveniência no GitHub (`/attestations/sha256:<digest>`) feita pelo workflow em `refs/tags/v0.2.0`. A verificação criptográfica (`gh attestation verify`) e o docs.rs ficaram fora: a rede da sessão não alcança esses hosts (item em "Para o dono").
- **CHANGELOG:** `## 0.2.0 — 2026-12-17`.
- **Desenho v24:** o B1 registra a exceção nomeada da migração 0009 (decisão do dono sobre D-0001).
- **Decisões:** D-0038 (as três decisões do dono: D-0001, D-0024, D-0030).
- **Dono precisa:** nada novo além de "Para o dono".

## 2026-12-17 — L5: preparo da 0.2.0 (PR `l5-release-0.2`)
- **D-0037 decidida pelo dono:** o agente de uma pessoa passa por todo `forbid` da raiz em todo caminho (`allows()`), como já era em `forbids()`. O desenho v23 atualiza o §12.1. Teste de ataque antes (falhava: o agente criava a pasta), com prova por mutação.
- **Versão 0.2.0:** o CHANGELOG tem um "Moving from 0.1" em ordem (policies antes do upgrade, migrações 9 a 11 com janela, Links de dono duplicados, login `aprumo_app`, `cursor_key` com rotação, código, grupos de dono e de agregado, agentes).
- **README:** status 0.2, `=0.2.0`, os três escopos de leitura, um "Getting started" com GET, lista e relatório, limites novos, links para a tag `v0.2.0` (só resolvem depois da tag).
- **Pacotes:** `LICENSE` em cada crate (link para o da raiz), `tests/` e `testdata/` fora (a chave TLS de teste não vai ao crates.io), `aprumo-macros = "=0.2.0"`. `cargo package` dos cinco verifica limpo.
- **OpenAPI:** snapshot do documento inteiro do `examples/sales` (GET, listas, relatório).
- **`docs/release.md`:** sem o bootstrap das 0.0.1; com a armadilha do cache local do `cargo package` numa versão já empacotada (aconteceu hoje: verificava contra cópias velhas).
- **Revisão (dois focos, rodada 1):** um importante de segurança: com os `forbid` da raiz, um overflow provocado pelo `context` fazia o `forbid` falhar ao avaliar, e o agente passava. Corrigido com `Authorizer::forbidden_for_agent` (falha fechado; D-0021 revista), com teste de ataque antes (inclui GET e controle positivo) e prova por mutação. Também: o agente, como ele mesmo, não herda os grants da pessoa; `base explain` e comentários atualizados; rotação da `cursor_key` em três deploys; tag assinada (`git tag -s`). O resto virou pendência no plano.
- **Pedido do dono antes da tag:** os grants da pessoa saíram da avaliação do agente também na lista `owner` e no agregado. O teste de ataque não tinha como falhar antes: a policy que o exploraria (`principal in Aprumo::Group::"x"`) é recusada por `root_policies`, e isso ficou fixado num teste (`a_root_policy_never_names_a_group`). Os três testes pendentes entraram (lista `read`, lista `owner`, Operation aninhada), cada um com o caso sem policy, o `forbid` simples e o `forbid` que dá erro de avaliação. Prova por mutação: tirar o `forbid` da raiz de `allows()` derruba a lista `read`, a aninhada e as duas Operations; tirá-lo de `forbids()` derruba a lista `owner`; fazer o erro valer "não proibido" derruba os quatro casos de erro.
- **Rodada 3 (última):** sem bloqueador. O agregado ganhou o teste por caminho (controle positivo; `forbid` simples e com erro, na ação do relatório e em `order.read`), com prova por mutação no alcance e na verificação por linha. Uma regra só para o agente nos três lugares (`forbidden_for_agent`), e essa função pública responde "proibido" para quem não é agente.
- **Decisões:** D-0037 (decisão do dono e revisão), D-0021 revista.
- **Dono precisa:** a tag `v0.2.0` (em "Para o dono").

## 2026-12-17 — L5: revisão final da leitura (PR `review-leitura`)
- **Revisores:** quatro, independentes, sobre a `main` depois do PR #21: segurança, isolamento entre raízes, DX e cadeia de suprimentos. Nenhum bloqueador de código.
- **Corrigido, com teste antes e prova por mutação onde dá:**
  - os filtros da lista rodavam antes do Cedar, e um `next` contava linhas ocultas com o valor filtrado; agora rodam depois da decisão, como o plano manda;
  - numa lista `owner`, um filtro fora de `fields` revelava o atributo: erro de compilação;
  - `resource in` nas policies da raiz nunca valia abaixo da entidade: recusado (rodada 2: também `is ... in` e dentro de expressões); uma policy já gravada que deixou de passar é relatada (`StoredPolicies`), não um 403 mudo;
  - `Executor::list` devolvia todos os atributos, e só o HTTP recortava: agora devolve só os `fields`;
  - o filtro do agregado não tinha teto e ia para a cadeia, num formato ambíguo: agora tem teto, e o campo do Event é JSON;
  - as consultas do agregado e de `list_candidates` dependiam só do RLS: agora filtram pela raiz, com teste de raiz espelhada;
  - o OpenAPI da lista `owner` descrevia a autorização errada;
  - o `tests-guard` não via um `default-filter`;
  - a release atestava o artefato inteiro, não só o que reproduziu;
  - as docs de crate e das macros ainda descreviam a 0.1;
  - dois 500 não eram relatados.
- **Rodada 2 (PR #22):** dois importantes. O `resource in` escapava em `is ... in` na condição: corrigido com teste e mutação. A recusa de `Agent` partia de uma premissa falsa para o agente de cargo: desfeita (D-0037), e a diferença que sobra vai para o dono.
- **Rodada 3 (última):** sem bloqueador. Corrigidos:
  - as guardas de raiz ganharam prova por mutação, com o RLS aberto só no banco do teste;
  - o recurso à direita de um `in` também é recusado;
  - o OpenAPI diz que uma página curta ou vazia pode ter `next`;
  - o desenho v22 tem as duas regras novas;
  - o CHANGELOG diz como achar as raízes afetadas antes do upgrade;
  - o teste do Event voltou a ter resposta com grupo.

  O `forbid` da raiz que nomeia `Agent` contra o agente de pessoa segue com o dono, agora com a opção do revisor escrita na D-0037.
- **Decisões:** D-0037.
- **Pendências novas:** as menores da revisão final, no plano.
- **Dono precisa:** os bloqueadores da cadeia de suprimentos são os itens de ruleset e CODEOWNERS já em "Para o dono": `tests-guard` e `perf` como checks obrigatórios, e revisão de code owner. Sem isso, um PR pode editar o próprio guard.

## 2026-12-17 — L5: endurecimento (PR `l5-hardening`)
- **Entrou:**
  - `begin_root` recusa um login que consegue contornar o RLS (papel, privilégio de tabela além do papel base, `CREATE` no schema, app e shredder juntos), mesmo depois de trocar de papel ou de usuário de sessão; o erro diz o login e cada culpado (teste de ataque antes, prova por mutação);
  - o `release.yml` já conferia o checksum antes de publicar; agora o `sales` fica fora do artefato e da atestação;
  - o job `cli` empacota como o release;
  - versão 0.2.0 no workspace (D-0035);
  - duas pendências triviais do L4: o SQLSTATE do registro de mudanças e o `outcome=too_large`.
- **Revisão, rodada 1:** dois importantes de cada lado, corrigidos com teste antes e prova por mutação:
  - um superusuário escapava trocando o usuário da sessão;
  - logins membros de outros papéis que fogem do RLS passavam;
  - o caso do superusuário no teste passava por acaso (sem os prazos);
  - o erro não dizia o motivo.
- **Revisão, rodada 2:** um importante de segurança (privilégios de tabela concedidos ao login passavam: `TRUNCATE` apagava outras raízes, `TRIGGER` vazava as escritas delas) e três de DX (dois nomes sem teste, docs antigas, erro sem culpado), corrigidos com teste antes e prova por mutação.
- **Revisão, rodada 3 (última):** os dois revisores reproduziram que comparar com o papel base deixava passar um papel com `INHERIT FALSE`, grants a `PUBLIC` ou ao próprio app, `REFERENCES` por coluna e sequências. Agora o login é comparado com o mapa escrito dos grants das migrações (`BASE_GRANTS`), lido das ACLs, com teste antes e prova por mutação. Os menores restantes (dono de objetos do schema, `EXECUTE` em funções) viraram pendências.
- **Diferença do plano:** a checagem olha o login autenticado e tudo o que contorna o RLS, não só `aprumo_owner` no `session_user`/`current_user`. É mais estrita (D-0035).
- **Decisões:** D-0035.
- **Dono precisa:** conferir o yank da 0.1.0 (item em "Para o dono").

## 2026-12-17 — L4: escopo `aggregate` (PR #20)
- **Entrou:**
  - `scope: aggregate(...)`: titular, `scope_type`, dimensões e combos, `count`/`sum`, `k`, `dominance`, `grace`, `differencing`, `max_groups`, `max_rows`;
  - o executor num arquivo só (`executor/aggregate.rs`), em ordem: 403, 400, 429, linhas, carência, grupos, supressão, truncamento, Event e commit;
  - a migração 0011 (o registro de mudanças e o contador da hora);
  - a rota HTTP com OpenAPI próprio e o `base explain`;
  - o relatório do `examples/sales` por HTTP;
  - o desenho v21 (§10).
- **Revisão:**
  - Rodada 1: sem bloqueador. Importantes:
    - quem pergunta diluía a dominância com linhas próprias;
    - o "não escalar" do dono ignorava o agregado;
    - linha criada em nome de outro valia na hora;
    - somas de `Qty` acima de 64 bits viravam 0;
    - titular removido na carência ainda contava;
    - leituras sem teto, e o `forbid` por linha sem medida (25 s em 100 000 linhas);
    - OpenAPI de lista;
    - mensagens do `catalog!` sem o culpado.
  - Tudo corrigido com teste antes e prova por mutação (D-0027 a D-0029). Na correção apareceu um plano de consulta que dependia de estatísticas (87 s em 20 000 linhas sem `ANALYZE`), trocado por busca pelo índice.
  - Menores viraram pendências.
- **Revisão, rodada 2:** sem bloqueador.
  - Corrigidos:
    - uma corrida que furava a carência do titular (os Links passaram a ser lidos antes do registro);
    - o teto somado entre escopos (D-0032);
    - o teste da parte "Links" da chave de deduplicação.
  - As mudanças que valem na hora viraram resíduos medidos (D-0030, do dono).
- **Revisão, rodada 3 (última):** sem bloqueador.
  - Corrigidos:
    - dois agregados do tipo podiam mostrar o que o outro esconde (titulares diferentes, ou o total geral com limites diferentes): agora todos os do tipo usam os mesmos limites e o mesmo titular (D-0033);
    - teto de escopos por consulta;
    - dimensão ilegível dá erro;
    - a regra do dono vira Breaking (D-0034).
  - Menores viraram pendências.
- **Decisões:** D-0023 a D-0034.
- **Pendências novas:** a janela da carência sem prova por mutação (D-0024) e a carência de somas e selos (D-0030), as duas do dono; os menores do L4 no plano.
- **Dono precisa:** os itens de D-0024 e D-0030 em "Para o dono".

## 2026-12-16 — L3: escopo `owner` (PR #19)
- **Entrou:** um Link dono por Object (migração 0010, `owner_slot`); `scope: owner(<Link>)` com `own_group` (actions `view_own` e `view`, `forbid` da base do dono, policies da raiz sem `permit` nelas e nomeando as duas); a lista pelo dono ou pelo gestor (cargo = raiz, grant = subárvore), sem os `permit` de `<tipo>.read` e com os `forbid` dele; quem escreve o Link dono (para si só num Object novo; o resto exige o gestor naquele Object); `Caller.root` conferido em toda entrada; `LIMIT MAX_READS + 1` em `children`/`links`; agente de cargo recebe 403 em lista `owner`; `examples/sales` (três personas por HTTP); `base explain` do escopo `owner`; desenho v20.
- **Revisão:** três rodadas.
  - Rodada 1: um bloqueador (lista `owner` vazia em tipo sem `read`); importantes: dois donos antigos desligavam `forbid`, `execute_call` conferia a raiz depois da trava, faltavam testes de ataque e casos de `trybuild`.
  - Rodadas 2 e 3: só menores e o corpo do PR.
  - Tudo fechado com teste que falhava antes e prova por mutação, salvo D-0021.
- **Decisões:** D-0014 a D-0022.
- **Pendências novas:** a passagem do agente com erro de avaliação (D-0021) e um teste de que o pré-filtro do dono corta (L5).
- **Dono precisa:** nada novo.

## 2026-12-16 — L2: listas (PR #16)
- **Entrou:** `define_read_model!` com `scope: read`, `order`, `callers`, `agents` obrigatórios; grupos de views (G3); cursor `aprumo/cursor/v1` amarrado à ordem; `next: null`; tetos de filtro; leitura em REPEATABLE READ; job `tests-guard`; `perf` roda todos os testes ignorados; desenho v19 (§10).
- **Revisão:** dois revisores com os prompts fixos, sem bloqueador. Corrigidos os importantes: guarda contornável (D-0011), equivalência sem agente/`cedar_attr`/filtro (estendida, com 3 provas por mutação), mensagens do G3, resíduo do `next` documentado e testado, CHANGELOG, decisões registradas (D-0004 a D-0011). Segunda rodada: guarda passa a ler os testes do compilador (D-0012). Terceira (última): a lista segue as invocações da CI, sem `--all-features` (D-0013). Menores viraram pendências no plano.
- **Decisões:** D-0004 a D-0013.
- **Pendências novas:** nenhuma.
- **Dono precisa:** os itens de "Para o dono" (ruleset: `perf`, `tests-guard`, CODEOWNERS).

## 2026-12-16 — Plano da leitura (PR #14)
- **Entrou:** nota de precedência no `plan-leitura.md` (vale o `plan-leitura-execucao.md`, salvo as decisões do dono), rota `/r/{raiz}/views/{nome}`, termos alinhados com a execução.
- **Decisões:** D-0001, D-0002, D-0003.
- **Pendências novas:** nenhuma.
- **Dono precisa:** o item de D-0001 em "Para o dono".

## 2026-12-16 — Início do trabalho autônomo
- **Entrou:** `docs/autonomia.md`, `docs/regras-de-decisao.md`, `docs/plan-leitura-execucao.md`, `docs/roadmap.md`, este diário e `docs/decisoes.md`; `CLAUDE.md` aponta para eles.
- **Decisões:** nenhuma ainda.
- **Pendências novas:** nenhuma.
- **Dono precisa:** os itens de "Para o dono" acima.
