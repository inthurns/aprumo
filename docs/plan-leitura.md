# aprumo — plano de construção da leitura (read models e GET)

> Onde este arquivo divergir de `docs/plan-leitura-execucao.md`, vale o outro, exceto nas "Decisões do dono", que vencem.

Este plano leva o aprumo da 0.1 (só escrita: `POST` por Operation) até a **leitura**: um app lê, pela API, o que quem chama pode ler, com as mesmas garantias da escrita (isolamento por raiz, autorização em Cedar, "o status só depende do que quem chama já sabe"). A referência de comportamento é `docs/design.md` (§10, com §3, §7, §12, §13, B1, B2). Quando este plano e o desenho divergirem, o desenho vence; quando o desenho for ambíguo, decida pelas regras de decisão (`docs/regras-de-decisao.md`) e registre em `docs/decisoes.md`.

O "Como trabalhar" de `docs/plan.md` vale aqui inteiro: regras de código, fluxo por marco (branch `l<N>-<nome>`, testes de ataque antes, revisão independente contra o desenho antes do merge), verificação padrão, Postgres 17 real.

Fora deste plano (planos próprios depois): feed por raiz/canal e tempo real (§10, segundo item), efêmeros (`POST /r/<raiz>/ephemeral/<tipo>`), dados pessoais/DEK (§9: quando existirem, o read model apaga com o titular e nunca expõe `personal` em `dims`), campos personalizados (§3.3: `dims`, `filter`), cache de leitura com epochs (B2), MCP.

---

## Decisões do dono (revisão do plano, 2026-12-16)

1. **GET de um Object:** opt-in explícito no tipo (`expose: http(read)` no `define_type!`), nunca implícito para todo tipo com `read`. Exige `permissions: { read: ... }` (sem ele, não compila). O `base explain` mostra a rota.
2. **Declaração:** `define_read_model! { nome on T, scope: ..., fields: [...], filters: [...], max_page: N }`, listado no `catalog!` (`read_models: [...]`). Gera a action `<read_model>.view` num grupo próprio e uma rota `GET`.
3. **Calculado na hora**, sobre `aprumo.objects`, sob RLS e na transação de leitura da raiz, sem cópia. Tabelas projetadas, só num marco à parte, se o volume exigir.
4. **Autorização numa lista:**
   - um pré-filtro em SQL que nunca deixa de fora uma linha permitida (cargo: o tipo inteiro; grant: as subárvores, pelo `path ltree`; policy da raiz que pode liberar: todas as candidatas);
   - depois, a decisão do Cedar por linha, que é a que vale;
   - teto escrito de linhas examinadas por página.
5. **Resposta:** o GET de um Object mostra todos os atributos (o `read` é do Object inteiro); a lista mostra os `fields` do read model; `display` é rótulo, não permissão.
6. **Cursor cifrado com AEAD** (não só assinado):
   - chave no `HttpConfig`;
   - amarrado (dados associados) à raiz, ao principal (e a quem ele representa), ao read model e aos filtros;
   - pode carregar o id de uma linha examinada e ilegível (o UUIDv7 revela id e horário), por isso nada dele é legível por quem chama;
   - cursor adulterado, de outra raiz, outro principal, outro read model ou outros filtros = a mesma recusa;
   - sem contagem total, e o resíduo ("existe trecho não examinado") fica documentado.
7. **Auditoria do `aggregate`:** um Event por consulta na cadeia da raiz (quem, read model, dimensões e filtros, sem resultado). Por isso a leitura `aggregate` não é `READ ONLY`: ela grava o Event.
8. **Tetos por consulta aqui**; rate limit por pessoa no marco de rate limits.
9. **`ltree`:** rótulos em hex sem hífens (o id de 128 bits em 32 dígitos hexadecimais). Backfill direto na migração: a 0.1 não tem bases grandes, e o CHANGELOG avisa. O mecanismo de migração em lotes sai do escopo e fica como pendência.
10. **L3:** o escopo `owner` **substitui** o `read`. A visibilidade vem só de ser o dono ou de ter o grupo do `view`, por cargo ou grant.
11. **L4:** a carência usa uma tabela append-only, por raiz, com o histórico da dimensão, gravada na mesma transação da Operation. Não lê dos Events.

---

## L1 — GET de um Object (desenho §12, §13)

**Entrega**
- No executor, `Executor::read(client, root, caller, type, id) -> Result<Read, ReadError>`:
  - abre uma transação da raiz só de leitura (`begin_root`, `READ ONLY`);
  - lê o Object e os grants dos ancestrais (`FOR SHARE` não é preciso: nada é escrito);
  - autoriza `<tipo>.read` com as mesmas regras de um alvo com `read`: cargo, grant, policies da raiz, agente só dentro da delegação, Contact só no que está ligado a ele;
  - devolve os atributos.
- `expose: http(read)` no `define_type!` (opt-in; exige `permissions: { read: ... }`, senão não compila).
- Rota `GET /r/{raiz}/{tipo}/{id}` em `aprumo-axum`, só para os tipos com `expose: http(read)`:
  - mesmo token e mesma identidade do `POST`;
  - sem `Idempotency-Key` (não há efeito);
  - corpo no JSON estrito da escrita (`Money` como `{minor, currency}`, `Qty` em string, `Id` em texto);
  - `Cache-Control: no-store`, `Vary: Authorization`.
- OpenAPI com as rotas `GET` e o esquema de cada tipo.
- `base explain <tipo>.read`: a rota (ou "not exposed"), e quem lê (cargos, grants, policies da raiz que nomeiam a action).

**Testes de ataque** (escritos antes)
- Object sem `read` e Object inexistente: 404 idêntico, byte a byte (mesmo corpo, headers e tamanho).
- Object de outra raiz pelo id: 404 idêntico ao inexistente (RLS; o id não vaza entre raízes).
- Token de outra raiz: 404, como no `POST`.
- Grant revogado: o próximo GET já não lê (sem cache).
- Agente: só dentro dos grupos delegados; `read` liberado por policy da raiz fora da delegação continua negado.
- Contact: lê só o que está ligado a ele.
- Um GET nunca escreve: nenhuma linha em `events`, `objects`, `links` ou `idempotency` depois de mil GETs (conferido no banco).
- Id malformado: 404, não 400 (o formato não vira oráculo diferente de "não existe").
- Tipo sem `expose: http(read)`: nenhuma rota `GET` (404 do roteador, igual a qualquer caminho inexistente).

**Pronto quando:** o bank lê uma conta pelo `GET` com o token do titular, e os testes de ataque passam pelo executor e pelo HTTP.

---

## L2 — Read model padrão e listas (desenho §10, B1)

**Entrega**
- Migração: coluna `path ltree` em `aprumo.objects`, com rótulos em hex sem hífens (o id em 32 dígitos), gravada na criação a partir da do pai e imutável como o `parent` (AP005 cobre a troca), com índice GiST. O backfill das linhas existentes roda direto na migração; o CHANGELOG avisa que bases grandes pedem uma janela.
- A declaração do read model, conforme a decisão 2.
  - O escopo `scope: read` lista os Objects de `T` que quem chama pode ler (os campos obrigatórios estão no G2 de `docs/plan-leitura-execucao.md`).
  - Gera a action `<read_model>.view` num grupo próprio, e a rota `GET /r/{raiz}/views/{nome}?filtro=...&cursor=...`.
- Filtros só por igualdade em atributos declarados como filtro (e `unique(lookup)`). Ordem por id (UUIDv7, a ordem de criação), declarada em `order: id_asc | id_desc` e amarrada ao cursor.
- Tetos em constantes nomeadas ou na declaração: linhas por página, linhas examinadas por página, filtros por consulta.
- A autorização de cada linha é a mesma do L1 (pré-filtro em SQL que só pode incluir mais; a decisão do Cedar por linha, que é a que vale).
- `base new read_model` escreve a declaração com todos os tetos; `base check` acusa read model fora do `catalog!`; `base explain` mostra a consulta, o pré-filtro e as actions exigidas.

**Testes de ataque**
- **Equivalência (proptest):** para árvores aleatórias de Objects, cargos, grants em subárvores, delegações e policies da raiz, a lista devolve exatamente os Objects que o GET do L1 deixaria ler. Nem uma linha a mais (vazamento), nem uma a menos (pré-filtro errado).
- Nenhuma linha de outra raiz, nem com filtro pelo id dela.
- Filtro sobre linhas que quem chama não lê: a resposta é a mesma de quando elas não existem (o filtro roda depois da autorização, e a página não revela que algo foi descartado além do resíduo documentado na decisão 6).
- Cursor (AEAD, decisão 6):
  - adulterado, ou de outra raiz, outro principal, outro read model ou outros filtros: a mesma recusa, byte a byte;
  - não revela nada da linha examinada e não visível: o cursor de uma página que parou numa linha ilegível não contém o id nem o horário dela, e não se distingue do cursor de uma página que parou numa linha legível;
  - nunca carrega atributo.
- Grant revogado entre duas páginas: a página seguinte já não traz a subárvore.
- `path` não muda depois de criado (o banco recusa) e é sempre o do pai mais o próprio id.
- Teto de linhas examinadas: uma subárvore enorme e ilegível não faz a consulta passar do teto nem do `transaction_timeout`.

**Pronto quando:**
- o bank lista as contas que cada pessoa pode ler, com paginação;
- a propriedade de equivalência passa com pelo menos 2.000 casos no CI;
- a lista de uma raiz com 100 mil Objects, dos quais quem chama lê 10, responde dentro do `transaction_timeout`.

---

## L3 — Escopo `owner(<Link>)` (desenho §10)

> A forma do escopo (`owner(<Link>)`, `own_group`, as actions `view_own` e `view`, gestor por cargo ou grant) está em `docs/plan-leitura-execucao.md`, L3.

**Entrega**
- `scope: owner(dimensão)`: cada linha pertence a um principal pela dimensão (um `cedar_attr: owner(...)` do tipo).
  - O dono vê as suas.
  - O gestor vê as de quem estiver na subárvore onde recebeu, por `grant`, o grupo da action `<read_model>.view` (que fica num grupo próprio, §10).
- `explain` mostra de onde vem cada visão (dono, grant, cargo).

**Testes de ataque**
- O escopo `owner` substitui o `read` (decisão 10): um `Order.read` amplo (cargo com o grupo de `read` na raiz inteira) não amplia o read model `owner`. Quem não é dono e não tem o grupo do `view` não vê a linha.
- Grant do `view` numa subárvore não mostra linhas de outra subárvore.
- Dono trocado (o `cedar_attr` mudou) tira a linha do antigo dono na próxima consulta.
- Agente: só com o grupo do `view` delegado.

**Pronto quando:** o exemplo "vendas" (§14: `owner(seller)` + `view` do gestor) roda no bank ou num exemplo próprio, com os testes de ataque.

---

## L4 — Escopo `aggregate` (desenho §10)

**Entrega**
- `scope: aggregate(...)` (a forma, com `dims`, `combos`, `measures`, `k`, `dominance`, `grace` e `subject`, está em `docs/plan-leitura-execucao.md`, L4), com as combinações de dimensões permitidas escritas na declaração; qualquer outra é recusada.
- Supressão: um grupo com menos de k titulares distintos (k ≥ 5, escrito na declaração; menor que 5 não compila) não aparece. As somas de grupos suprimidos não vazam em totais.
- Carência de dimensão: a mudança de dimensão de um titular só vale no agregado depois do prazo escrito (padrão 30 dias, na declaração). O histórico fica numa tabela append-only por raiz, gravada na mesma transação da Operation que muda a dimensão (decisão 11), sob RLS como as outras.
- Auditoria de cada consulta conforme a decisão 7: a leitura `aggregate` grava um Event, e por isso não é `READ ONLY`. O ruído opcional fica fora da 0.2, documentado.
- Os resíduos (diferenciação entre consultas e ao longo do tempo) ficam documentados na doc do escopo, como o §10 pede.

**Testes de ataque**
- Grupo com 4 titulares: suprimido; com 5: aparece.
- Diferenciação:
  - duas consultas que diferem em um titular não isolam o valor dele quando a combinação de dimensões não é permitida;
  - o caso permitido é documentado com o resíduo medido no teste.
- Mudar a dimensão de um titular para entrar num grupo pequeno não tem efeito antes da carência.
- Uma combinação de dimensões não declarada é recusada com 400, igual para qualquer combinação não declarada.
- Toda consulta gera o registro de auditoria, inclusive a que volta vazia.
- Agente: só com o grupo do `view` delegado; o registro de auditoria diz agente e pessoa.

**Pronto quando:** um exemplo de relatório (vendas por região) roda com supressão e carência, e os testes de ataque passam.

---

## L5 — Publicação 0.2

**Entrega**
- Exemplo do banco e README com a leitura ("Getting started" com um `GET` e uma lista); CHANGELOG da 0.2 com o que mudou e como migrar; OpenAPI completo.
- Revisão final da leitura: rodada de revisores independentes (segurança, isolamento, DX), cada um só com o desenho e o código, nos moldes da revisão final do núcleo. Bloqueadores e importantes viram teste e correção; os menores, pendências.

**Pronto quando:** uma tag `v0.2.0` publica os crates pelo job, e o docs.rs gera a documentação de todos.

---

## Riscos conhecidos

- **Custo da autorização por linha:** Cedar por linha numa lista grande. O pré-filtro e o teto de linhas examinadas limitam; o teste de 100 mil Objects do L2 mede.
- **Oráculos de paginação:** o tamanho da página e o "tem mais" revelam algo sobre linhas escondidas. A decisão 6 (cursor AEAD) limita isso a "existe trecho não examinado" e documenta o resto.
- **Policies da raiz com atributos:** uma policy que libera por `access`/`cedar_attr` impede o pré-filtro de cortar por cargo ou grant. Essas listas examinam mais linhas por página, até o teto.
- **`ltree` e migração:** o backfill roda direto na migração (decisão 9). Numa base grande, isso seria uma transação longa, o que o B1 proíbe.
  - **Pendência:** um mecanismo de migração em lotes de até 5 s, antes de uma base grande migrar.
- **Proveniência na leitura:** o §4.1 diz que escritas de agente "chegam `Tainted` a quem as ler". O GET ainda não diz o que veio de agente, e `Tainted` não existe no código (pendência do `plan.md`).
  - **Pendência:** a resposta precisa marcar o que veio de agente, quando `Tainted`/`by_agent` existir.
