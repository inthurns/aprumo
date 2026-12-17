# aprumo — execução da leitura até a 0.2

Este arquivo completa o `docs/plan-leitura.md` com **as decisões já tomadas** para o Claude Code ir do estado atual até a 0.2 pronta para publicar, sem perguntar. As "Decisões do dono" do `docs/plan-leitura.md` vencem este arquivo; este vence o resto do `plan-leitura.md` onde divergirem. O desenho vence os dois.

Leia antes: `docs/autonomia.md` e `docs/regras-de-decisao.md`.

Este arquivo passou por três revisores independentes (executor, atacante, usuário do framework). As respostas estão incorporadas abaixo; as que viraram pendência estão no fim.

---

## Estado de partida (2026-12-16)

- `main` em `0f2f177`: L1 (GET de um Object, opt-in) mergeado.
- PR #14 (`plan-leitura`): plano da leitura com as decisões do dono. Aberto, só docs, CI verde.
- PR #16 (`l2-lists`): L2 implementado, CI verde (inclusive `perf`). **A `define_read_model!` nunca foi publicada** (não existe na 0.1.0), então a API dela ainda pode mudar sem quebrar ninguém.
- Este arquivo, os de autonomia (`autonomia.md`, `regras-de-decisao.md`, `roadmap.md`, `decisoes.md`, `diario.md`) e o `CLAUDE.md` atualizado entraram na `main` pelo PR `autonomia`, preparado a pedido do dono.

## Ordem de trabalho

0. **Documentação**
   1. Os arquivos de autonomia já estão na `main` (adotados pelo dono no PR `autonomia`). Não há nada a copiar.
   2. No PR #14, acrescente no topo do `plan-leitura.md` a nota: *"Onde este arquivo divergir de `docs/plan-leitura-execucao.md`, vale o outro, exceto nas 'Decisões do dono', que vencem."* Corrija a rota `/r/{raiz}/{read_model}` para `/r/{raiz}/views/{nome}`. Rebase sobre a `main` e mergeie o #14 pelo ciclo (PR de docs).
1. **L2:** fechar o PR #16 com as mudanças de API da seção L2.
2. **L3:** escopo `owner` (inclui um Link dono por Object e a raiz conferida no `Caller`).
3. **L4:** escopo `aggregate`.
4. **L5:** endurecimento, revisão final e preparo da 0.2, até a parada da tag.

---

## Decisões gerais da leitura (L2, L3 e L4)

- **G1. Formato da lista:** `{"rows": [{"id": "<uuid>", "attrs": {...}}], "next": "<cursor>" | null}`.
  - Só os `fields` declarados entram em `attrs`.
  - Headers `Cache-Control: no-store` e `Vary: Authorization`.
  - **Chaves reservadas:** a linha e a resposta podem ganhar chaves novas em versões futuras, e o cliente ignora as que não conhece. `provenance` está reservada para a 0.3. A doc pública e o OpenAPI dizem isso (`additionalProperties` permitido na linha).
- **G2. A declaração do read model é toda explícita** (R13). A partir do L2, estes campos são obrigatórios:
  - **`scope:`**, um de:
    - `read`: cada linha passa por `<T>.read`, o comportamento atual do L2. Substitui o nome "default";
    - `owner(<Link>)`: L3;
    - `aggregate(...)`: L4.
  - **`order:`** `id_asc` ou `id_desc` (mais recentes primeiro). O cursor fica amarrado à ordem.
  - **`callers:`** e **`agents:`**, como nas Operations.
- **G3. Grupos de `view`:** um grupo de `view` pode conter vários read models, mas **nenhuma** Operation nem permissão de tipo. O `catalog!` recusa a mistura, com um caso no `trybuild` para cada lado.
- **G4. `personal`:** quando o marcador `personal` existir em atributos de tipo (0.4), ele fica proibido em `fields`, `filters` e `dims`. É pendência, não código agora.
- **G5. Números:** contagens, somas e `Int` vão como string decimal (R12). `Money` vai como `{minor, currency}`.
- **G6. Agentes e Contact:** agentes só leem com os grupos **delegados**, na interseção com os da pessoa (R4). Contact só vê o que está ligado a ele, e nunca consulta `aggregate` (fora dos `callers` permitidos para `aggregate`).
- **G7. Leitura não muda estado**, exceto as escritas do `aggregate` (o Event de auditoria e o contador de uso). Teste: depois de N leituras, nenhuma linha nova em `objects`, `links` ou `idempotency`, e em `events` só as do `aggregate`.
- **G8. Ordem dos status:** 401 → 403 (`view`/`callers`) → 400 (parâmetros) → 429 (teto de uso) → 422 (tamanho), com corpo fixo em cada um (R2).
- **G9. Ordenação de texto:** sempre `COLLATE "C"` (ordem de bytes), e o mesmo no modelo puro dos testes. `Bool` com `false < true`; `Int` numérico.
- **G10. Migrações** são numeradas na ordem de merge: L3 = 0010, L4 = 0011, e assim por diante. Se dois branches colidirem, renumere no branch antes do merge (R10). Códigos SQLSTATE novos, a partir de `AP008`.
- **G11. Testes de desempenho e equivalência longos** ficam em `crates/aprumo-postgres/tests/*.rs` com `#[ignore]`. O job `perf` passa a rodar `cargo nextest run -p aprumo-postgres --run-ignored only --locked`. Se o job passar de 30 minutos, reduza os casos do proptest no `perf` para caber, sem baixar de 1.000, e registre.

---

## L2 — fechar o PR #16

O que vale para este marco:

1. **Mudanças de API, antes do merge** (nada disso foi publicado):
   - `scope: read` obrigatório. É o único escopo aceito no L2; `owner`/`aggregate` dão erro de compilação "chega no L3/L4" até existirem;
   - `order: id_asc | id_desc` obrigatório, com o cursor amarrado à ordem (no AAD);
   - `callers:` e `agents:` obrigatórios;
   - G3, com casos no `trybuild`;
   - domínio do cursor: `aprumo/cursor/v1` (R27), já que nenhum cursor foi emitido em versão publicada;
   - `base new read_model` gera a declaração completa, com todos os campos de G2: o primeiro atributo do tipo em `fields` e o primeiro atributo **filtrável** (`Text`, `Bool`, `Int`, `Qty`) em `filters`, ou `filters: []` se não houver, com um comentário pedindo revisão, para o arquivo gerado compilar;
   - doc da macro (`define_read_model.md`) com uma seção por escopo, mesmo os que ainda não existem, marcados "a partir da 0.2, L3/L4".
2. **Guarda dos testes de ataque (novo job de CI `tests-guard`):** compara os nomes das funções de teste em `crates/*/tests/`, `examples/*/tests/` e nos módulos `#[cfg(test)]` entre a `main` e o PR.
   - O job falha se algum teste sumir ou ganhar `#[ignore]` que não tinha.
   - Conta também os casos `trybuild` (`tests/macros/fail/*.rs` com o `.stderr`) e os snapshots (`*.snap`) de autorização e de OpenAPI.
   - **O script do job é lido da `main`** (`git show origin/main:<caminho do script>`), nunca do PR, para o PR não poder afrouxar a própria guarda. Sem `pull_request_target`.
   - Renomear um teste exige que o PR traga, no corpo, a linha `tests-guard: rename <antigo> -> <novo>`; o job aceita só renomes declarados assim.
   - Remover um teste é a parada 5.

   O job é avisado ao dono em "Para o dono", para virar obrigatório no ruleset.
3. **Revisão independente completa**, refeita do zero com os prompts fixos de `docs/autonomia.md` (a anterior foi em outra sessão e não ficou registrada). Acrescente estas perguntas ao revisor de segurança:
   - o pré-filtro SQL pode **excluir** uma linha que o Cedar permitiria?
   - a ordem `view` → parâmetros → cursor dá o mesmo 403 para qualquer combinação, e o mesmo 400 para parâmetro ruim?
   - o cursor tem tamanho constante e não revela posição entre principais?
   - o backfill da 0009 religa as travas mesmo se falhar?
4. **Desenho v19:** atualize o §10 com o que o L2 fixou:
   - a rota `/views/`;
   - `view` para chamar e `read` por linha;
   - o cursor AEAD;
   - `RESERVED_PREFIXES`;
   - os campos de G2.

   Troque o termo `Scoped<T>` por `scope:` em todo o desenho. Isso só completa o desenho, não relaxa nada.
5. **CI:** obrigatórios e `perf` verdes. **Merge** pelo ciclo.
6. **Para o dono** (no `docs/diario.md`):
   - tornar `perf` e `tests-guard` obrigatórios no ruleset da `main`;
   - desligar *Require extra approval for unattributed changes* no ruleset da `main`, para o merge autônomo não travar.

---

## L3 — Escopo `owner(<Link>)`

### Pré-requisitos (primeiros commits do L3)

- **Um dono por Object.** Um Link com `cedar_attr: owner(...)` tem no máximo um por `(raiz, tipo de Link, from)`. A migração não sabe quais tipos de Link são `owner` (isso está no catálogo Rust), então:
  - a migração 0010 acrescenta a coluna `owner_slot bool not null default false` em `links` e um índice único parcial `(root, type, from_id) WHERE owner_slot`;
  - o executor grava `owner_slot = true` ao criar Link `cedar_attr: owner`, e confere antes, sob a trava de escrita do `from`, que não existe outro;
  - um segundo Link dá o 409 genérico;
  - dados antigos (0.1) com dois donos não quebram a migração: o executor trata Object com mais de um Link `owner` como **sem dono** (nenhum `permit` de dono vale, falha fechado; D-0019 apertou: nada vale no Object), e o CHANGELOG explica como limpar;
  - o atributo Cedar continua um `Principal` único (como hoje).

  Isso fecha também a pendência "um segundo Link `owner` desliga um `forbid`". Teste para os dois casos.
- **Raiz conferida.** Onde ainda faltar, `Principal`/`Caller` passam a carregar a raiz, e o executor confere que ela é a da transação. Se uma struct pública mudar, o CHANGELOG mostra a migração.
- **Teto de leitura antes do trabalho:** `LIMIT MAX_READS + 1` nas consultas de `children`/`links`.
- **Índice** `links (root, type, to_id)`, para o pré-filtro por dono (na 0010).

### Declaração

```rust
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from), reassign(from)] }

define_read_model! { my_sales on Order,
    scope: owner(Seller),   // ident Rust do Link (não o nome "seller" do cedar_attr)
    own_group: selling,     // quem tem este grupo vê as linhas de que é dono
    group: sales_view,      // gestor: vê as linhas onde tem este grupo (cargo = raiz; grant = subárvore)
    order: id_desc,
    callers: [Person],
    agents: allow,
    fields: [total, region, channel],
    filters: [channel],
    max_page: 50,
    max_scan: 500,
}
```

**Duas actions.** O `catalog` liga cada action a um grupo só, então o read model `owner` gera duas:
- `<rm>.view_own`, no grupo `own_group`, com o `permit` da base "o principal é o dono do recurso";
- `<rm>.view`, no grupo `group` (gestor).

Uma linha aparece se **uma** das duas permitir. Toda policy da raiz que nomeie uma das duas tem de nomear as duas (o `root_policies` recusa a policy que nomeie só uma), para um `forbid` sempre valer nos dois caminhos.

Conferências na compilação, cada uma com caso no `trybuild`:
- o Link existe, tem `from` igual ao tipo do read model, `to` igual a `Person` e `cedar_attr: owner(...)`;
- `own_group` e `group` são grupos de `view` (G3), e são **diferentes** um do outro;
- um cargo pode ter os dois grupos (por exemplo, um diretor que também vende), mas aí ele vê a raiz inteira pelo `group`. O `base explain` do cargo mostra isso em uma linha;
- o tipo **não** precisa declarar `read`.

### Quem vê cada linha (decisão do dono 10: o escopo substitui o `read`)

Uma linha `r` aparece para quem chama `p` se valer **uma** destas origens, e **nenhum** `forbid` negar:

1. **Dono:** `p` (a pessoa; para agente, a pessoa que ele representa) é o `to` do Link `Seller` de `r`, **e** `p` tem `own_group` (por cargo). Para agente, `own_group` precisa estar delegado.
2. **Gestor por cargo:** `p` tem `group` por cargo (raiz inteira).
3. **Gestor por grant:** `p` tem `group` por grant num ancestral de `r` (ou em `r`), pelo `path`.

Os `forbid` que valem são:
- os da base;
- os da raiz que nomeiam `<rm>.view`;
- os da raiz que nomeiam `<T>.read`. O escopo substitui só o `permit` do `read`, nunca os `forbid` dele.

`permit` da raiz **não** acrescenta visibilidade num read model `owner`. Pela decisão do dono 10, só o dono e o grupo contam. Um `permit` da raiz que nomeie `<rm>.view` ou `<rm>.view_own` é **recusado em `root_policies`**, que é o que vale na criação da raiz e no `base check` (R16b); uma recusa só no `base check` não protegeria produção. Prova por mutação.

**No Cedar:**
- `<rm>.view_own`: a base gera o `permit` "o principal é o `seller` do recurso", e a regra do grupo `own_group` (por cargo, ou delegado ao agente) vale como em qualquer action;
- `<rm>.view`: a regra do grupo `group` (cargo/grant), como no L2;
- a entidade da linha carrega `seller`, lido do Link na mesma transação;
- cada linha é avaliada por Cedar, como no L2.

**Pré-filtro SQL**, que só pode incluir a mais:
- as linhas com Link `Seller` para a pessoa (se ela tem `own_group`);
- as subárvores dos grants de `group`, pelo `path`;
- o tipo inteiro, se houver cargo com `group`.

### Quem pode chamar

- Quem tem chance de `own_group` ou de `group` (cargo, grant ou delegação) chama. Sem linhas, recebe lista vazia (200).
- Sem chance nenhuma, recebe o 403 do L2, igual para qualquer parâmetro.

### Criar e trocar o dono (fecha o ataque "virar dono de pedido alheio")

Algoritmo para criar ou remover um Link `cedar_attr: owner` (substitui o atalho `(create, Owner, self) => true` de `cedar_attr_allowed`):
1. **Para si mesmo, com o `from` criado na mesma Operation** (`creates: true`): permitido sem mais checagem.
2. **Qualquer outro caso** (para si num Object que já existe, para outra pessoa, remover):
   - quem faz precisa ter, **valendo naquele Object** (por cargo, ou por grant num ancestral pelo `path`), o `group` de gestor de **todos** os read models `owner`/`aggregate` que usam aquele Link;
   - e também os grupos que as policies da raiz destravam por esse atributo (o `gift_groups` atual).
3. `may_give` passa a considerar os grants pelo `path` do Object, não só os cargos de quem dá.

Na receita do detalhe (abaixo), a policy da raiz que lê `resource.seller` em `order.read` faz o `gift_groups` exigir `sales_admin`. Por isso o grant `Manages` dá `sales_admin` também: o gerente regional troca o dono dentro da loja dele.

Testes de ataque:
- vendedor que liga `Seller` a si num pedido alheio é negado;
- vendedor que liga `Seller` a um colega é negado;
- gestor com grant na loja troca o dono dentro da loja; fora dela, é negado.

### Do detalhe à lista (receita oficial)

A lista `owner` não dá `read`. Para a vendedora abrir o detalhe de uma venda, a receita é:
- `Order` declara `read: sales_admin`, com `expose: http(read)`;
- a raiz tem a policy `permit(principal, action == Action::"order.read", resource) when { principal == resource.seller };`.

O `examples/sales` traz essa receita, e um teste de ponta a ponta faz a lista seguida do `GET` da mesma linha. A doc da macro explica isso em uma linha, apontando para o exemplo.

### Exemplo `examples/sales`

Um membro novo do workspace (`publish = false`), no padrão do bank:
- feature `base`, bin `base` e `policies.cedar`;
- uma linha a mais no job `cli` e na verificação padrão do `CLAUDE.md`.

O conteúdo:
- **Tipos**
  - `Store`.
  - `Order`, filho de `Store`, com os atributos `total: Money(BRL)`, `region: Text` e `channel: Text`. Atributos de tipo não aceitam `max`; o limite de tamanho fica no `input`.
- **Links**
  - `Seller` (acima).
  - `Manages: Store -> Person, grant(sales_view, sales_report, sales_admin)`.
- **Operations**
  - `open_store`.
  - `assign_manager`, em `Store`: dá o grant `Manages`.
  - `place`, em `Order`: `creates: true` sob a `Store`; liga `Seller` a quem chama; `input` com `channel` e `total`; `region` vem do `input` (`Text max 20`).
  - `reassign`: `unlink(Seller)` + `link(Seller)`, com "não escalar".
  - `relocate`: muda `region`, usado na carência do L4.
- **Grupos e cargos**
  - Grupos: `sales` (Operations de venda), `selling` (`own_group`), `sales_view` (`group`), `sales_report` (L4), `sales_admin` (`read` de `Order`), `stores` (lojas).
  - `seller: [sales, selling]`.
  - `regional_manager`: o cargo sem grupos de visão; a visão vem do grant `Manages`.
  - `director: [sales_view, sales_report, sales_admin, stores]`.

### Testes de ataque do L3

- O escopo substitui o `read`: quem tem `Order.read` por cargo, sem ser dono e sem `group`, não vê a linha.
- **Vendedora não vê pedido de outro vendedor**, mesmo tendo `selling`.
- Grant de `sales_view` na loja A não mostra pedidos da loja B.
- Dono trocado por `reassign`: a linha sai do antigo e entra no novo na próxima consulta.
- `forbid` da raiz em `my_sales.view` vence o dono; `forbid` da raiz em `order.read` também vence.
- Agente da vendedora:
  - sem `selling` delegado: sem chance de nenhum grupo, 403;
  - com `selling` delegado: vê só as dela.
- Agente por cargo (sem pessoa por trás): 403 em read model `owner` (R1, R4).
- Contact (fora de `callers`): 403 de `callers`, igual para qualquer parâmetro.
- Os ataques de dono da seção anterior.
- **Equivalência (proptest, R21):** para lojas, pedidos, donos, cargos, grants, delegações e `forbid` aleatórios, a lista é exatamente o que as regras acima permitem. São 200 casos no `test` e 2.000 no `perf`.
- **Desempenho (perf):** com 100 mil pedidos, dos quais a vendedora é dona de 10, a lista fica abaixo de 1,5 s.

### Pronto quando

- `examples/sales/tests/http.rs` passa com as três personas:
  - a vendedora lista as dela e abre o detalhe;
  - o gerente regional lista as da loja;
  - o diretor lista todas.
- Os testes acima passam, com prova por mutação de cada origem, do `forbid` e do "não escalar" do dono.
- O desenho (§10 e §14) está atualizado com o escopo `owner` como implementado. O §14 troca `owner(seller)` por `owner(Seller)`, com `own_group`.

---

## L4 — Escopo `aggregate`

### Declaração

```rust
define_read_model! { sales_by_region on Order,
    scope: aggregate(
        subject: Seller,                        // titular: o Link dono (um por linha, L3)
        scope_type: Store,                      // grants do relatório só valem em Store (escopos disjuntos)
        dims: [region, channel, created(month)],
        combos: [[region], [region, created(month)], [channel, created(month)]],
        measures: [count, sum(total)],
        k: 5,                                   // titulares distintos por grupo (>= 5)
        dominance: 80,                          // % máxima de um titular em count ou sum; ou `dominance: accepted`
        grace: 30d,                             // carência de mudança (MIN_GRACE..MAX_GRACE)
        differencing: accepted,                 // exigido porque há mais de um combo
        max_groups: 500,
        max_rows: 100_000,
    ),
    group: sales_report,
    order: dims,                                // única ordem aceita no aggregate (G9)
    callers: [Person],
    agents: allow,
}
```

Conferências na compilação, cada uma com caso no `trybuild`:
- **`k`**: no mínimo 5.
- **`dominance`**: inteiro de 50 a 100, ou `accepted`. Obrigatório.
- **`grace`**:
  - usa o parser de duração comum (`s`, `m`, `h`, `d`);
  - vale entre `MIN_GRACE = 1d` e `MAX_GRACE = 365d`.
- **Tetos**:
  - `max_groups` até `MAX_GROUPS_CEILING = 1_000`;
  - `max_rows` até `MAX_AGG_ROWS_CEILING`, valor medido no `perf` para ficar abaixo de 1,5 s, com ponto de partida em 100_000.
- **`subject`**: as mesmas regras do `owner(...)` do L3.
- **`scope_type`**:
  - é um tipo ancestral do read model pela cadeia de `parent`, e aparece **uma vez só** nessa cadeia (um `Store` com `parent: Store` aninharia escopos);
  - todo Link `grant(...)` que contém o `group` do relatório tem `from` igual a `scope_type`. O `catalog!` confere, e é erro se não for.
- **`dims`**:
  - cada uma é atributo do tipo (`Text`, `Bool` ou `Int`) ou `created(day|month|year)`, que sai do horário do UUIDv7 e é imutável;
  - nunca `Money`, `Qty` ou atributo `unique`.
- **`combos`**: não vazio, cada um subconjunto de `dims`, sem repetição.
- **`differencing: accepted`** é exigido quando existe mais de um combo, somando os combos de **todos** os `aggregate` do mesmo tipo, aninhados ou não.
  - Sem ele, o erro explica o ataque por subtração.
  - O combo vazio `[]`, o total geral, também é declarável.
- **Dimensões compartilhadas**: `aggregate` do mesmo tipo que dividem alguma dimensão usam os mesmos `k`, `grace` e `dominance`. Se não, erro.
- **`sum(attr)`**: só em `Money` com moeda fixa, `Qty` ou `Int`.
- **Campos do L2/L3**: `fields`, `filters`, `max_page`, `max_scan` e `own_group` não existem no `aggregate`. Se vierem, erro.
- **`callers`**: não aceita `Contact`, `Integration` nem `System`. Se aparecer, erro (G6).

### Escopos (sem união, sem diferenciação entre escopos)

- **`group` por cargo:** um escopo só, a raiz inteira. Os grants são ignorados.
- **`permit` da raiz** em action de `aggregate` é recusado em `root_policies` (não existe escopo para ele).
- **Agente por cargo** (sem pessoa por trás): 403 (R1, R4).
- **Sem cargo:** um escopo por grant de `group`. Cada grant está num Object do `scope_type` e cobre a subárvore dele.
  - Como o `parent` é imutável e todos os escopos são do mesmo tipo, eles são **disjuntos**.
  - O resultado sai **por escopo**, em blocos separados, e o `k` é aplicado em cada bloco.
  - Nunca há união: renunciar a um grant e consultar de novo não revela nada que o bloco daquele escopo já não mostrasse.

### Autorização no Cedar

- A action `<rm>.view` é avaliada **uma vez por escopo**, sobre uma entidade sintética do tipo do read model, sem atributos:
  - id igual à raiz e nenhum grant, para o escopo da raiz;
  - id igual ao `from` do grant, só com aquele grant, para o escopo de grant.
- A entidade sintética é válida no schema: tem `root`, `linked_contacts: []` e nenhum atributo opcional.
- **Recusado em `root_policies`** (vale na criação da raiz e no `base check`, R16b): qualquer `permit` da raiz na action de um `aggregate`, e qualquer `forbid` dela com condição sobre o recurso nessa action. Assim nenhuma policy fica "com erro" ou "sem disparar" na entidade sintética.
- Qualquer erro de avaliação do Cedar é **Deny** (como desde o M3). Teste que prova isso também nesta action.
- **`forbid` por linha:** se existir `forbid` da raiz em `<T>.read` com condição sobre o recurso, as linhas que ele nega saem **antes** do agrupamento.
  - Nesse caso, cada linha do escopo é avaliada pelo Cedar, e `max_rows` vale como teto dessa avaliação.
  - Sem esse tipo de `forbid`, o agrupamento é só em SQL.
  - Teste: uma linha "selada" não entra na soma.
- **Agente:** precisa de `group` delegado. O Event de auditoria registra o agente e a pessoa.

### Consulta e resposta

- **Rota:** `GET /r/{raiz}/views/sales_by_region?by=region,created(month)&region=sul`.
- **`by`** é obrigatório e tem de ser um combo declarado, em qualquer ordem. `by=` vazio é o combo `[]`. Se faltar, se vier repetido ou se não for um combo declarado, a resposta é o mesmo 400.
- **Filtros** são de igualdade e só valem para dimensões do combo pedido. Eles só escolhem grupos que o combo já mostraria, então não mudam a supressão. Filtro em dimensão fora do combo, ou qualquer outro parâmetro, dá o mesmo 400.
- **Resposta:**
  ```json
  {"scopes": [
    {"scope": "root",
     "groups": [{"dims": {"region": "sul", "created(month)": "2026-11"},
                 "measures": {"count": "42", "sum(total)": {"minor": "1234500", "currency": "BRL"}}}],
     "truncated": false}
  ]}
  ```
  - O `scope` vale `"root"` ou o id do Object do grant.
  - Os valores das dimensões seguem o JSON estrito dos atributos (G5). `created(month)` vem como `"AAAA-MM"`.
  - `count` conta linhas. O número de titulares nunca é devolvido.
- **Supressão:** um grupo some quando acontece qualquer um destes:
  - tem menos de `k` titulares distintos, **sem contar** quem chama nem a pessoa que ele representa;
  - um titular passa de `dominance`% do `count` ou de algum `sum`. Para o `sum`, a dominância é calculada sobre a **soma dos valores absolutos** por titular, para lançamentos de sinal oposto não esconderem um dominante (teste com negativos).
- **Truncamento:** vem **depois** da supressão. Com mais de `max_groups` grupos visíveis, saem os primeiros na ordem G9, com `"truncated": true`.
- **Tamanho:** um escopo com mais de `max_rows` linhas dá 422 com corpo fixo `{"error": "aggregate_too_large"}`. Overflow de soma dá o mesmo 422.
- **Teto de uso:** `MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR = 60` por raiz, somando a pessoa e os agentes dela.
  - Janela: a hora cheia de `statement_timestamp()`.
  - Contador numa tabela por raiz, incrementado com `INSERT ... ON CONFLICT DO UPDATE ... RETURNING` na mesma transação (sem corrida).
  - Acima do teto, 429 com corpo fixo.

### Carência (decisão do dono 11)

- **Tabela:** migração 0011, `aprumo.dimension_changes (root, object_id, attr, old_value jsonb, new_value jsonb, changed_at)`.
  - É append-only para o papel do app.
  - Tem RLS e FK composta.
  - O `changed_at` usa `DEFAULT statement_timestamp()`, e um trigger recusa valor vindo do cliente.
  - Índice em `(root, object_id, attr, changed_at)`.
- **Quando grava:** o executor grava na mesma transação, em qualquer escrita, inclusive as aninhadas, e só se o valor mudou. Grava nestes casos:
  - mudança de um atributo que é dimensão de algum `aggregate` do tipo;
  - criação ou remoção do Link titular, com `attr = "<Link>"` e o id do principal como valor.
- **A criação** não grava: nem os atributos nem o Link titular criados **na mesma Operation que criou o Object**. O valor inicial vale na hora. Linhas novas entram no agregado na hora, e esse resíduo (diferença entre consultas ao longo do tempo) fica documentado e medido em teste (R7).
- **Linha sem titular efetivo** (sem dono, ou com o dono ainda em carência de remoção sem um novo): fica **fora** das medidas (R1).
- **Valor efetivo** numa consulta feita em `t`, sendo `t = statement_timestamp()` do banco:
  - se não há mudança com `changed_at > t - grace`, vale o valor atual;
  - se há, vale o `old_value` da mudança **mais antiga** com `changed_at > t - grace`.
  - Para o titular, vale o mesmo cálculo: troca de dono só tem efeito no agregado depois da carência.
- **Testes:** envelhecem `changed_at` com `UPDATE` feito pelo papel dono do banco, na preparação, nunca pelo papel do app. O modelo puro do proptest recebe o "agora" como parâmetro. Nada de relógio injetável no código (R27).

### Auditoria (decisão do dono 7)

- **Um Event por consulta**, de tipo `aprumo.aggregate.queried`, com `Origin::System`. O ator e o `on_behalf_of` vão no header. Os campos, em UTF-8:
  - `read_model`;
  - `combo`: os nomes canônicos, separados por vírgula;
  - `scopes`: `root` ou os ids em hex, ordenados;
  - `filters`: nomes e valores canônicos, ordenados (decisão do dono 7: "dimensões e filtros");
  - `outcome`: `ok`, `too_large` ou `rate_limited`.
- **Sem resultado.** O Event usa a mesma trava de cadeia das escritas.
- Recusas 403 e 400 não gravam Event. A 422 grava. A 429 grava **só a primeira** de cada pessoa por janela, para quem passou do teto não continuar escrevendo na cadeia.
- A resposta só sai **depois** do commit. Se o commit falhar, é 500, sem resultado.
- O verificador da cadeia aceita o tipo novo, com teste.
- Quem lê esses Events é pendência do plano de feed. Até lá, ninguém pela API.

### Testes de ataque do L4

- Grupo com 4 titulares é suprimido; com 5, aparece. Com 5, sendo um deles quem chama, é suprimido. Muitas linhas de um titular só não completam o `k`. Um titular com mais de `dominance`%: o grupo é suprimido.
- Combo não declarado, `by` ausente, repetido ou com parâmetro extra: o mesmo 400, byte a byte.
- **Combos e diferenciação:**
  - sem `differencing: accepted` com dois combos: não compila;
  - dois read models no mesmo tipo com combos diferentes: também exigem;
  - com `accepted`: o resíduo da subtração é medido e documentado.
- **Escopos disjuntos:**
  - com grants nas lojas A e B, a resposta vem em dois blocos;
  - renunciar a B e consultar de novo não muda o bloco A;
  - grant de `sales_report` em Object que não é `Store` não compila.
- **Carência:**
  - mudar a região de pedidos, ou trocar o dono deles, para formar um grupo pequeno não tem efeito antes de `grace`;
  - mudanças em sequência também não têm efeito;
  - depois da carência, têm.
- Uma linha "selada" por `forbid` da raiz em `order.read` não entra.
- **Auditoria:**
  - toda consulta aceita grava exatamente um Event;
  - 422 grava; só a primeira 429 da janela grava;
  - 403 e 400 não gravam;
  - nenhuma outra escrita além do Event e do contador.
- Teto de uso: a 61ª consulta na hora dá 429. A pessoa e o agente dela somam juntos.
- Agente sem `sales_report` delegado: 403. Com o grupo delegado, a consulta passa e o Event diz agente e pessoa.
- **Equivalência (proptest, R21):** contra um modelo puro (escopos, agrupar, contar titulares sem quem chama, dominância, supressão, carência, truncamento). São 200 casos no `test` e 2.000 no `perf`.
- **Desempenho (perf):** com `max_rows` linhas num escopo, combo de duas dimensões, abaixo de 1,5 s. Esse teste define o valor final de `MAX_AGG_ROWS_CEILING`.

### Pronto quando

- O `examples/sales` tem o relatório "vendas por região e mês", com supressão, dominância, carência, escopos e auditoria, e um teste HTTP com o diretor (raiz) e o gerente regional (blocos por loja).
- Os testes acima passam, com prova por mutação de: supressão, exclusão de quem chama, dominância, carência (atributo e titular), escopos disjuntos, `forbid` por linha e Event.
- A doc da macro, na seção `aggregate`, explica os resíduos:
  - subtração entre combos;
  - linhas novas ao longo do tempo;
  - teto de tamanho como sinal;
  - cada consulta grava um Event, então não faça polling.
- O desenho §10 está atualizado.

---

## L5 — Endurecimento, revisão final e preparo da 0.2

### Endurecimento (antes da revisão)

Cada item tem teste de ataque e prova por mutação:
1. `begin_root` recusa a sessão se o `session_user` ou o `current_user` for membro, direto ou herdado, de `aprumo_owner` (R9). Quem é dono das tabelas pode desligar o RLS. O erro é o `UnsafeSession` do M1.
2. **Checksum antes do publish:** confira se o `release.yml` já reempacota e confere `sha256sum --check` antes do `cargo publish`.
   - Se já confere, registre como feito em `docs/decisoes.md`.
   - Se não confere, corrija.
   - Qualquer mudança no `release.yml` passa por `actionlint` e por um job de CI que roda só o empacotamento. O release em si não se testa sem tag (parada 1).
3. **`cargo package` no CI:** acrescente `cargo package --workspace --exclude bank --exclude sales --locked` ao job `cli`.

As demais pendências menores de DX e supply chain ficam para depois da 0.2, salvo as triviais (até ~20 linhas cada).

### Revisão final da leitura

São quatro revisores independentes (segurança, isolamento entre raízes, DX e cadeia de suprimentos), cada um só com `docs/design.md`, as decisões do dono e o código.
- Use os prompts fixos de `docs/autonomia.md`. Para isolamento e supply chain, adapte só o foco.
- No máximo 3 rodadas.
- Bloqueadores e importantes viram teste e correção num PR `review-leitura`. Os menores viram pendências.

### Preparo da 0.2

- **Versão:** `0.2.0` em todos os crates publicados.
- **`CHANGELOG.md`** com o que entrou e, principalmente, como migrar da 0.1:
  - as migrações 0009 em diante (o backfill do `path` pede uma janela em bases grandes);
  - o `HttpSettings` com `cursor_key` e `previous_cursor_key`, mostrando o trecho de código, avisando que a chave é a mesma em todas as instâncias e explicando como girá-la;
  - `TypeMeta.read_route`;
  - um Link `owner` por Object (409 no segundo);
  - mudanças em `Principal`/`Caller`, se houve;
  - os resíduos documentados.
- **README:**
  - "Getting started" com um `GET`, uma lista e um relatório;
  - seção de maturidade atualizada;
  - links apontando para a tag `v0.2.0`, não para `main`.
- **Doc:** OpenAPI das rotas de leitura com esquema próprio do `aggregate` (snapshot). Doc da macro com uma seção por escopo.
- **`docs/release.md`:** revisado para a 0.2, já sem o bootstrap das 0.0.1.
- **PR `l5-release-0.2`:** mergeado pelo ciclo.

### Pronto quando (parte do Claude Code)

- A `main` está em 0.2.0, com todos os checks verdes, `perf` e `tests-guard` inclusive.
- O `docs/diario.md` tem, em **"Para o dono"**:
  ```
  - [ ] git tag -a v0.2.0 <commit do merge> -m "aprumo 0.2.0" && git push origin v0.2.0
  - [ ] Aprovar o deploy em Actions → release
  - [ ] Avisar o Claude Code que a tag saiu (ou ele confere sozinho por `git ls-remote --tags origin`)
  ```
- **Parada obrigatória 1.** Enquanto espera a tag, o Claude Code rascunha o plano da 0.3 (`docs/roadmap.md`), só docs.
- Quando a tag sair, confere o release:
  - checksums do índice iguais aos atestados;
  - `gh attestation verify` nos `.crate`;
  - docs.rs dos cinco crates.

  Depois registra no diário e segue o roadmap.

---

## Pendências registradas (não entram na 0.2)

- **Menores da revisão do L2** (podem entrar no L5, endurecimento):
  - a equivalência dá ao agente só grupos que a pessoa tem por cargo; falta agente cujo `view`/`read` vem só de grant numa subárvore;
  - `ExecError::BadFilter` não diz qual filtro (o corpo do 400 continua fixo; o log poderia dizer);
  - `base explain <read_model>` descreve o pré-filtro, mas não mostra a consulta;
  - o teste de `base new read_model` não exercita um tipo sem atributo filtrável (`filters: []`);
  - o bank mostra só um cargo amplo listando; falta uma pessoa que veja parte das contas;
  - a foto da leitura (REPEATABLE READ) nasce antes do `lock_memberships` compartilhado: uma troca de cargo que termina durante a espera não é vista (estado de milissegundos antes, nunca uma mistura);
  - a 0009 sem teste de backfill com várias raízes nem de falha no meio (a transação única já desfaz tudo).
  - o `tests-guard` não vê os doctests (`cargo test --doc` não entra na lista do nextest).

- **Menores da revisão do L3** (L5):
  - a passagem do agente em `allows` não distingue erro de avaliação de negação padrão (D-0021);
  - mudar o pré-filtro do dono para "sem condição" não quebra teste nenhum (a regra por linha refaz tudo; só o `max_scan` sentiria): um teste de que o pré-filtro corta.

- **Menores da revisão do L5 (endurecimento):**
  - o passo de `cargo package` do CI usa o toolchain `stable`, e o release fixa `RUST_TOOLCHAIN`; o CI também não reempacota com `--no-verify` contra o `SHA256SUMS`;
  - "mude os dois" (`ci.yml` e `release.yml`) é só um comentário: uma checagem que compare as exclusões, ou que as tire de `publish = false` via `cargo metadata`;
  - defesa no banco, além do `begin_root`: `BEFORE TRUNCATE` nas tabelas de raiz que não têm (`objects`, `links`, `identities`, `idempotency`, `dimension_changes`, `aggregate_queries`, `roots`) e `refuse_change` em `UPDATE`/`DELETE` de `dimension_changes`. O teste de aggregates que envelhece com `TRUNCATE` (D-0024) precisa de outro caminho;
  - o `begin_root` não confere o dono dos objetos do schema (funções, tipos, sequências) além de `aprumo_owner`: o dono de uma função de gatilho poderia mudar o `search_path` dela. Recusar o login que alcança o dono de qualquer objeto de `aprumo`;
  - os grants em funções do schema (`EXECUTE`) ficam fora do mapa `BASE_GRANTS`;
  - os testes de `perf` do agregado têm pouca folga no CI (1,2 s a 1,7 s contra o teto de 1,5 s; o PR #21 precisou rodar o job de novo): medir o melhor de algumas execuções ou compilar o teste em release.

- **Do L4** (decisão do dono):
  - ~~o limite da janela de carência sem prova por mutação (D-0024)~~ feito (D-0039): `age_changes` em `tests/aggregates.rs`, sancionado na lint só ali, e `the_grace_ends_exactly_at_its_bound`.

- **Menores da revisão do L4** (L5, ou depois da 0.2):
  - no Event, `canonical(Null)` (`"null"`) colide com o Text `"null"`;
  - uma dimensão chamada `by` ou `cursor` colide com os parâmetros da rota, e `measures` repetidas (`[count, count]`) dão chave duplicada no JSON: recusar na compilação;
  - casos de `trybuild` que faltam: `combos: []`; `filters`, `max_page`, `max_scan` e `own_group` dentro do aggregate;
  - o teste dos 60/61 pode falhar se as consultas atravessarem a virada da hora;
  - o teste do Event não conta `idempotency` (G7);
  - não há teste HTTP de 422 e 429 com corpo fixo, e o teste HTTP do `sales` mostra só supressão e escopos (dominância, carência e Event estão provados no executor);
  - com um `forbid` da raiz em `<tipo>.read`, a checagem por linha também roda os `forbid` da base para o agente: o resultado do agente muda conforme exista uma policy sem relação (falha fechada; alinhar ou documentar);
  - um `forbid` que nomeia uma única Order desliga a avaliação compartilhada do tipo inteiro: usar o id na chave só quando ele está entre os literais;
  - um 500 (valor guardado ilegível, `transaction_timeout`) desfaz a transação sem Event nem contador;
  - o 422 não diz qual teto passou (corpo fixo; um `reason` na variante e no Event ajudaria o log);
  - um atributo com o mesmo nome do Link titular colidiria na coluna `attr` de `dimension_changes`: recusar no `catalog!` ou separar os nomes;
  - o `explain` das Operations que criam ou removem o titular não mostra o `group` do agregado que elas passam a exigir (D-0034), e um grupo separado para "mover titular" fica para o dono decidir;
  - o proptest não sorteia criação em nome de outro, remoção do titular nem vários grants (testes pontuais cobrem);
  - não há teste de dimensão `Int`/`Bool` ilegível (o app de teste só tem dimensões Text).
  - `aprumo.aggregate_queries` e `aprumo.dimension_changes` crescem sem limpeza (o que passou de `MAX_GRACE_SECS` nunca mais é lido).

- **Menores da revisão final da leitura** (D-0037; depois da 0.2, salvo os dois do preparo):
  - isolamento: conferir no `bind_root` os logs do servidor que o B1 pede (`log_error_verbosity = terse`, `log_parameter_max_length(_on_error) = 0`); hoje só o README do `aprumo-postgres` fala deles;
  - isolamento: `create_root` aceita qualquer `RootId` do app, e o 23505 de `roots_pkey` diria que outra raiz existe se o app derivasse o id de algo do usuário (gerar o id, ou mapear a colisão para um erro fixo);
  - isolamento: `aprumo.changed_at_from_the_database()` (0011) sem `SET search_path = pg_catalog`, que todas as outras funções têm (nova migração e uma trava no teste de schema);
  - isolamento: o teste HTTP de outra raiz passa pelo 404 do token; falta o caso com identidade válida em B pedindo um id de A, e a lista com filtro igual a um valor de B;
  - isolamento: índice `(root, type, id)` em `objects` para listas por cargo e agregados (vizinho barulhento);
  - isolamento: amarrar issuers a raízes (§8) é da 0.10; documentar para apps com um IdP por inquilino;
  - segurança: um Contact ligado por qualquer grant lê a subárvore toda pelo que a policy ou um cargo liberam (derivar `linked_contacts` pelo grupo da action, ou recusar cargo para Contact);
  - segurança: oráculo de tempo no GET (um id inexistente responde antes da cadeia e do Cedar) e na lista (uma linha oculta custa uma avaliação): documentar ou igualar;
  - DX: no OpenAPI do agregado, o `enum` de `by` lista só a ordem declarada (o servidor aceita qualquer ordem), e o 422 e o 403 omitem casos;
  - DX: `aggregate_on` força o 400 com um valor sentinela; passar um `enum` explícito ao executor;
  - DX: um aggregate declarado hoje não tem o histórico das mudanças anteriores, que valem na hora nos primeiros `grace` dias (documentar entre os resíduos);
  - DX: `base new read_model` só gera `scope: read` (`--scope owner|aggregate`, e conferir `read` antes);
  - DX: o teste de cursor adulterado do bank troca o último caractere do base64 e às vezes testa o decodificador, não o AEAD;
  - DX: "15 min" escrito à mão no `base explain` e nas docs, em vez de derivar de `CURSOR_TTL`;
  - DX: `read` e `list` em `executor/list.rs`, no molde de `executor/aggregate.rs`;
  - DX: o §7 diz que um Contact lê o que foi ligado a ele por Links ou grants; hoje só grants contam (falha fechada; documentar ou completar);
  - ~~cadeia (entra no preparo da 0.2): `aprumo` depende de `aprumo-macros = "0.2.0"` (`^`): fixar `=0.2.0`~~ feito no PR `l5-release-0.2`;
  - ~~cadeia (entra no preparo da 0.2): `LICENSE` e `include`/`exclude` nos crates (a chave de teste `testdata/leaf.key.der` iria para o crates.io)~~ feito no PR `l5-release-0.2`;
  - cadeia: o checksum do índice é conferido depois de publicar (mitigado pela reprodução antes); `strict_required_status_checks_policy`, `prevent_self_review` e os checks no commit da tag são configuração do dono;
  - cadeia: `cargo-deny-action` é action Docker (fixar a imagem, ou instalar o `cargo-deny` com versão fixa), e falta um job de MSRV (1.89);
  - cadeia: auditoria própria dos crates RustCrypto do cursor (`cargo vet certify`).
  - rodada 2: `matches_filters` sem teste de filtro `Bool`, `Int` e `Qty` (só `Text`); o ramo `Json::Number` não é alcançado hoje (Int e Qty são gravados como texto);
  - rodada 2: `Failure::Cursor` e `Failure::Grouped` sem teste com um `report` de captura;
  - rodada 2: o teste da raiz espelhada não prova a guarda da raiz (o RLS já cobre); a guarda não tem prova por mutação;
  - rodada 2: `names_role_or_group` poderia se chamar `names_reserved_entity`;
  - rodada 2: o passo novo do `release.yml` só roda na release; extrair para um script testável no CI.
  - rodada 3: a conferência de filtro `owner` em `list_filters` sem teste (um `ReadModelMeta` escrito à mão); `StoredPolicies` sem teste HTTP de que vira 500 relatado; o 403 da lista `owner` no OpenAPI não cita o agente de cargo; o ramo "main lists no test" do guard sem caso no `tests-guard-test.py`; `bare_resource` recusa também `resource.getTag(...) in ...` e `(if ... then resource else resource).attr in ...` (falso positivo inofensivo);
  - rodada 3: um teste que fixe o `forbid` que nomeia `Agent` valendo para o agente de cargo (o de pessoa já tem, D-0037 decidida).
  - PR #23: o gerador do proptest de `lists.rs` ganhar um `forbid` com `principal is Aprumo::Agent` (os testes por caminho já entraram);
  - PR #23: o `by` do OpenAPI do agregado é um `enum` numa ordem só, mas a rota aceita qualquer ordem; 422 e 429 sem esquema de corpo;
  - ~~PR #23: data no cabeçalho `## 0.2.0` do CHANGELOG quando a tag sair~~ feito no PR #24.

- ~~**Do L4, revisão 2** (decisão do dono, D-0030): carência também aos valores somados, ao que um `forbid` lê e ao titular removido~~ feito (D-0040).
- **Da D-0040:** a diferença entre perguntar como a pessoa e pelo agente dela (um `forbid` sobre `Agent`) e a renúncia de um cargo que um `forbid` lê mudam na hora o conjunto de linhas de quem pergunta; resíduo documentado. Fechar exigiria aplicar ao agregado sempre as duas avaliações; fica para a revisão final da 0.3.
- **Da revisão 2 do PR da D-0040 (menores):** desfazer Links em empate de `changed_at` (um Link criado e removido no mesmo instante volta na reconstrução): desempatar por uma coluna `seq` numa migração nova; teste de um Link `cedar_attr` que não é o titular, mudado por uma ação, com o registro e a ocultação; teste que distinga o filtro de tipo em `is_graced_link` (hoje sem ele só se gravam registros a mais, inofensivos).
- **Da D-0040:** `dimension_changes` passa a guardar também valores somados e atributos `access`; o `SHRED_INVENTORY` da 0.6 já lista a tabela (plan-0.6). Um `forbid` de `<tipo>.read` que leia `context` num tipo com agregado: hoje o agregado passa `context` vazio; se um dia passar tempo, vira erro no `base check` (R16b).

- **Dados pessoais:** `personal` proibido em `fields`, `filters` e `dims` (G4), e a tabela `dimension_changes` entra no shredding (0.4).
- **Proveniência na leitura** (`Tainted`, 0.3): enquanto não existir, a doc avisa que valores escritos por agente não são confiáveis.
- **Histórico de atributos que ainda não são dimensão:** um `aggregate` novo sobre um atributo antigo começa a carência no deploy, não antes. Fica como resíduo documentado; gravar todo atributo elegível é uma possibilidade futura.
- **Mais opções de lista:**
  - filtro pelo alvo de um Link (`?seller=<id>`, com risco de oráculo);
  - predicado fixo na declaração (`where:`);
  - filtros `in`/faixa;
  - ordenar por atributo;
  - contagem total;
  - agregado do próprio dono sem `k`;
  - dimensões de campos personalizados.

  Cada uma pede um plano com análise de oráculo.
- **Titular Contact** no `aggregate` (contar clientes): exige Link titular para Contact com as mesmas garantias do dono.
- **Quem lê os Events `aprumo.aggregate.queried`:** fica para o plano de feed.
- **Migração em lotes** para bases grandes.
