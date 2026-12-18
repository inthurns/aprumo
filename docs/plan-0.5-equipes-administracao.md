# aprumo — 0.5: equipes e administração da raiz

**Objetivo:** o admin de uma raiz administra quem acessa o quê **sem deploy**:
- cria equipes e dá grant para a equipe inteira;
- cria cargos novos a partir dos grupos existentes;
- ajusta as policies da raiz.

Junto vêm as pendências estruturais do núcleo que ficaram abertas.

**Desenho:** §3 (grant, não escalar, `parent` imutável), §4 (`sensitive`, Operation aninhada, Operations sobre Link), §7 (cargos, policies, não escalar), B2 (epochs).

**Pré-requisito:** 0.4 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `e<N>-<nome>`.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Equipe é um tipo da base
- **Tipos da base:**
  - o tipo `aprumo.Team`, um Object filho da raiz, com o atributo `name` (Text, `unique` na raiz, `COLLATE "C"`);
  - o Link estrutural `aprumo.TeamMember: Team -> Person`, só Person.
- **Não existe:**
  - Contact, Agent, Integration e System como membro (não compila nem roda);
  - equipe dentro de equipe.
- **Tetos:**
  - `MAX_TEAMS_PER_ROOT = 1000`;
  - `MAX_TEAMS_PER_PERSON = 50`;
  - `MAX_GRANTS_TO_TEAM = 200`;
  - acima de qualquer um, 409 genérico na criação.
- **Operations da base:**
  - `team.create` e `team.rename`: grupo `teams` (da base), que o `define_role!` pode incluir em qualquer cargo;
  - `team.add_member`, `team.remove_member` e `team.delete` (só sem membros e sem grants);
  - `team.leave`, sempre permitido ao próprio membro, só humano.
- Todas são estruturais: Event, epoch do principal e da equipe (B2), e `sensitive` quando algum grant da equipe libera Operation `sensitive` (conferido no momento, não só na compilação).

### D2. Grant para equipe
- O `to` de um `grant` pode ser `Person`, `Contact` ou `aprumo.Team`.
- O `define_link!` declara isso em `to: [Person, Team]`. `Team` sem o resto da lista não compila se o grupo tiver Operation sem Person em `callers`.
- **Efeito:** os grupos de uma pessoa num Object X são a união de:
  - os cargos dela;
  - os grants para ela que cobrem X;
  - os grants **para cada equipe de que ela é membro** que cobrem X.
- **Execução:** o executor lê na mesma transação as participações da pessoa, com a equipe travada `FOR SHARE` em ordem canônica `(root, id)` antes dos ancestrais. Remover alguém da equipe vale na próxima Operation.
- **Não escalar** para dar grant à equipe: é a mesma regra do grant à pessoa (quem dá tem os grupos em `from`).
- **Não escalar** para pôr alguém na equipe: quem adiciona precisa ter, **em cada `from` de cada grant da equipe**, todos os grupos daquele grant. Sem isso, 403 (a recusa não depende de Object que quem chama não lê: os grants da equipe são visíveis a quem tem `teams`).
- Tirar alguém da equipe segue a mesma regra. O membro sempre pode sair (`team.leave`).
- **`reshare`:** quem recebeu por equipe repassa nas mesmas condições de quem recebeu direto, com `reshare: false` respeitado.
- **`grant.renounce`:** não alcança grant de equipe (404 idêntico). Para isso, o membro sai da equipe.
- **Delegação para agente:** a interseção usa os grupos da pessoa **incluindo** os que vêm por equipe (0.4, D1).
- **Leitura (0.2):**
  - visibilidade de lista, owner e aggregate considera grant para equipe igual a grant para a pessoa;
  - os escopos de aggregate continuam disjuntos: um grant para equipe é um escopo como qualquer outro, e o mesmo `from` vindo de dois caminhos conta uma vez.
- **`base explain`** mostra "grupo X em Y por grant à equipe Z".

### D3. Cargos criados em runtime
- Os cargos do `define_role!` continuam os padrão de toda raiz nova, e a lista de grupos deles **não muda em runtime** (vem do código; R13).
- **`role.create`** (`sensitive`, grupo `role_admin`, step-up) cria um `aprumo.Role` com `origin = runtime`:
  - `name`: único na raiz, sem colidir com cargo padrão;
  - `groups`: lista fechada de grupos declarados no `catalog!`.
  - Não escalar: quem cria tem todos esses grupos por cargo (na raiz inteira).
  - Teto: `MAX_ROLES_PER_ROOT = 100`.
- **`role.set_groups`:** `sensitive`; acrescentar exige ter o grupo, e remover não.
- **`role.delete`:** só sem membros.
- Mudanças de cargo incrementam o epoch da raiz (B2).
- As policies da raiz que citam `role` por nome passam a aceitar nome de cargo runtime existente. Apagar um cargo citado por policy é 409 genérico.

### D4. Policies da raiz editáveis
- **`policy.set`** (`sensitive`, `role_admin`, step-up) troca o conjunto inteiro de policies da raiz por um novo texto Cedar.
- **Validação** (mesma do `base check`, agora em runtime):
  - só atributos `access`, `cedar_attr` e `context`;
  - toda policy nomeia suas actions;
  - recusa `permit` de raiz em read model owner ou aggregate;
  - recusa `forbid` condicionado em aggregate;
  - schema gerado;
  - tamanho até `MAX_POLICY_BYTES = 65536` e `MAX_POLICIES = 200`.
  - Falhou: 400 com a lista de erros (é texto do próprio admin).
- **Não escalar:**
  - para cada action num `permit` novo (ou em `permit` cujo texto mudou), e para cada action num `forbid` removido ou alterado, quem edita precisa ter o grupo dela por cargo;
  - acrescentar `forbid` é sempre permitido.
- **Versão:** `policy_version` incrementa, o Event guarda o texto inteiro (policy não é dado pessoal) e os caches por `policy_version` caem (B2).
- **Atribuições suspensas (§4, B5):** depois de trocar as policies, a base recalcula quais atributos `access` e Links `cedar_attr` existentes passaram a liberar Operation `sensitive` para alguém que antes não tinha:
  - cada uma vira linha em `aprumo.suspended_assignments`, e o executor trata a atribuição suspensa como ausente;
  - `assignment.reconfirm` (`sensitive`, step-up, não escalar) tira a suspensão;
  - o `base explain` lista as suspensas.

### D5. Pendências estruturais do núcleo (todas desta release)
1. **Operations sobre Link:** `define_operation! { x on <Link> }`, com as origens `link`, `from` e `to` nos caminhos de `uses` e o passo `.from`.
   - Mesmas regras de leitura por passo (§12): cada travessia exige `read`.
   - `self` é o Link. Recusa ou ausência dá 404.
2. **Operation aninhada com `uses` próprio:**
   - profundidade máxima `MAX_NESTING = 2` (o padrão do §4; ver RV-4);
   - grafo acíclico conferido no `catalog!`;
   - as travas são todas calculadas antes de travar (união dos `uses` resolvidos em ordem canônica). Se um `uses` aninhado depende de valor lido, a leitura é feita **sem trava** primeiro, e o executor trava tudo e confere que nada mudou (versões); mudou, 409 de concorrência repetível.
   - Herança: `sensitive`, `agents: allow` (precisa estar nas duas), step-up, confirmação (0.4) e `triggers`.
3. **Listas no input** (`input.items[].product`), com teto `MAX_INPUT_ITEMS = 100`, cada item resolvido e autorizado como um caminho próprio.
4. **`cedar_attr` lido com trava:** os Links de `cedar_attr` do alvo passam a ser lidos sob a trava do Object `from`. Criar ou remover Link `cedar_attr` passa a travar o `from` `FOR UPDATE`. Teste de concorrência com duas transações.
5. **Criar raiz como Operation do sistema:** `root.create` (System, chamada pelo app com credencial de sistema configurada no `HttpConfig`) cria a raiz, os cargos padrão e a primeira identidade, com Event. O `INSERT` direto do papel do app em `roots` passa a ser recusado por RLS e GRANT (migração).
6. **Pendências menores de segurança da 0.1:**
   - `grant.renounce` com `Idempotency-Key`;
   - referenciar principal inexistente responde igual a principal sem `reference` (409 genérico);
   - as checagens de efeito releem o `LinkMeta` do catálogo, não o do efeito.
7. **`Money` com moeda conferida em compilação** quando o valor vem de literal ou do mesmo tipo. Valor dinâmico continua `BadSet` em execução, documentado.

---

## Marcos

### E1 — Equipes e grant para equipe

**Entrega:**
- D1 e D2, com migração;
- receita no `examples/sales`: a equipe "regional sul" recebe `sales_view` na loja.

**Testes de ataque:**
- Membro removido perde o acesso na próxima Operation.
- Quem adiciona membro sem os grupos dos grants da equipe: 403.
- Agent como membro: não roda.
- Grant de equipe não aparece no `grant.renounce`: 404 idêntico.
- Agregado com a mesma loja vinda de grant direto e de equipe conta um escopo.
- Equivalência (proptest): os grupos efetivos batem com o modelo puro (cargos ∪ grants ∪ grants das equipes, por subárvore).
- Delegação com grupo vindo de equipe: vale; sair da equipe tira do agente.

### E2 — Cargos em runtime

**Entrega:**
- D3.

**Testes de ataque:**
- Criar cargo com grupo que quem cria não tem: 403.
- Cargo padrão com grupos alterados: 403.
- Apagar cargo com membros: 409.
- Mudança de cargo invalida cache (epoch): na próxima requisição, nenhuma decisão antiga.

### E3 — Policies editáveis

**Entrega:**
- D4.

**Testes de ataque:**
- `permit` novo para action que quem edita não tem: 403.
- Remover `forbid` de action que ele não tem: 403.
- Acrescentar `forbid`: sempre passa.
- Policy que lê atributo fora de `access`/`cedar_attr`/`context`: 400.
- `permit` de raiz em read model owner: 400.
- Atribuição que passa a liberar `sensitive` fica suspensa e só volta com `reconfirm` e step-up.
- `policy.set` sem step-up: 401.

### E4 — Operations sobre Link e aninhadas com `uses`

**Entrega:**
- D5 itens 1, 2 e 3.

**Testes de ataque:**
- Travessia `link → from` sem `read` no `from`: 409 idêntico ao de inexistente.
- Aninhada com `sensitive` herda o step-up.
- Ciclo: não compila.
- Profundidade 3: não compila.
- Valor lido muda entre a leitura sem trava e a trava: 409 repetível, sem efeito parcial.
- Lista com 101 itens: 400.

### E5 — Travas e raiz

**Entrega:**
- D5 itens 4, 5, 6 e 7.

**Testes de ataque:**
- Concorrência de `cedar_attr`: a decisão nunca usa um Link removido por transação já commitada antes da trava.
- `INSERT INTO roots` pelo papel do app: recusado.
- `root.create` sem credencial de sistema: 401.

### E6 — Revisão final e preparo da 0.5
Formato do L5:
- quatro revisores;
- CHANGELOG (o `root.create` substitui o insert direto: migração documentada com passo a passo);
- versão 0.5.0;
- parada da tag.

---

## Pendências
- Exclusão definitiva: 0.6, junto com o shredding.
- Grupos `scim_managed` e equipes vindas de SCIM: 0.10.
- Da 0.4 (RV2-28, D-0151; antes D-0100): handler de `<Link>.created` que alcance só o Link do seu Event (o `id` do Link no Event, um `uses` que o aponte), junto do E4.
- Da 0.4 (RV2-19, D-0145): a revogação de um principal (`aprumo.principal.revoke`) remove também as participações dele em equipes.

---

## Decisões da revisão (rodada 1)

- **RV-1. Sintaxe do grant para equipe:** `Share: Doc -> Person | Team, grant(g)`. O campo `to: [...]` some. Casos no trybuild. O §3.2 do desenho é atualizado (R30): sai "grant para equipe é pendência", e entra a regra.
- **RV-2. `aprumo.TeamMember` é do kind `member_of`.**
  - Todas as Operations de equipe ficam no grupo `aprumo.teams`.
  - Tudo sob `aprumo.` (`aprumo.team.create`, etc.).
- **RV-3. Corrida e oráculo na equipe:**
  - `add_member`, `remove_member` e a criação ou remoção de grant para a equipe travam a equipe `FOR UPDATE`.
  - O 403 de "não escalar" diz só o grupo que falta, nunca o `from`.
  - **Teste** com duas transações (grant `sensitive` concorrente com `add_member`).
- **RV-4. Aninhadas:** `MAX_NESTING = 2`.
  - Um `uses` aninhado que dependa de valor lido **não compila** na 0.5 (fica como pendência), porque o §4 exige que `read` sempre trave. Sai a "leitura sem trava primeiro".
  - `max N` por caminho de lista é declarado e precisa ser ≤ `MAX_INPUT_ITEMS`; acima disso, erro de compilação citando a constante.
- **RV-5. Cargos runtime:**
  - acrescentar grupo exige tê-lo **por cargo** (na raiz inteira), nunca só por grant;
  - `role.set_groups` (removendo `role_admin`) e `role.delete` seguem a trava do último admin, sob o lock de `member_of`, com 409 se a raiz ficar sem admin.
- **RV-6. Policies:**
  - **Concorrência:** `policy.set` exige `if_version` (409 se mudou).
  - **Suspensões na mesma transação:** o recálculo das atribuições suspensas roda **na mesma transação** da troca; a nova `policy_version` só existe já com as suspensões gravadas.
  - **Teto:** acima de `MAX_ASSIGNMENTS_RECALC = 100_000` atribuições, a troca é recusada (422 `{"error": "policy_recalc_too_large"}`).
  - **Teste:** chamada concorrente usando a atribuição recusa.
- **RV-7. 409 com motivo quando não há nada a esconder.** Para tipos administrativos da base cujo espaço inteiro quem chama já lê (equipes e cargos para quem tem `aprumo.teams` / `role_admin`):
  - `409 {"error": "limit", "limit": "MAX_TEAMS_PER_ROOT"}`;
  - `409 {"error": "unique", "attr": "name"}`.
  
  O `unique` do app continua genérico (§12).
- **RV-8. Pendências do núcleo:** primeiro confira o que a 0.2 (L3/L5) já resolveu. O que faltar de segurança entra no D5.6:
  - `LIMIT MAX_READS+1`;
  - segundo `owner` a si desligando `forbid`;
  - `Principal` sem raiz;
  - `begin_root` × `aprumo_owner`;
  - `ops` do tipo não conferido.
  
  O de supply chain vai para a 1.0 D7.
