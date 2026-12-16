# aprumo — plano de construção da leitura (read models e GET)

Este plano leva o aprumo da 0.1 (só escrita: `POST` por Operation) até a **leitura**: um app lê, pela API, o que quem chama pode ler, com as mesmas garantias da escrita (isolamento por raiz, autorização em Cedar, "o status só depende do que quem chama já sabe"). A referência de comportamento é `docs/design.md` (§10, com §3, §7, §12, §13, B1, B2). Quando este plano e o desenho divergirem, o desenho vence; quando o desenho for ambíguo, pare e pergunte.

O "Como trabalhar" de `docs/plan.md` vale aqui inteiro: regras de código, fluxo por marco (branch `l<N>-<nome>`, testes de ataque antes, revisão independente contra o desenho antes do merge), verificação padrão, Postgres 17 real.

Fora deste plano (planos próprios depois): feed por raiz/canal e tempo real (§10, segundo item), efêmeros (`POST /r/<raiz>/ephemeral/<tipo>`), dados pessoais/DEK (§9: quando existirem, o read model apaga com o titular e nunca expõe `personal` em `dims`), campos personalizados (§3.3: `dims`, `filter`), cache de leitura com epochs (B2), MCP.

---

## Perguntas ao dono antes do L1

O §10 diz pouco sobre o *como*. Estas decisões mudam o que se constrói; cada uma traz uma proposta.

1. **GET de um Object avulso.** O M5b decidiu "GET fica para os read models". Existe `GET /r/{raiz}/{tipo}/{id}` (o Object com os atributos, para quem tem `<tipo>.read`), ou toda leitura passa por um read model declarado?
   *Proposta:* existe, como o read model "padrão" implícito de cada tipo que declara `permissions: { read: ... }`, sem macro nova. É o mesmo `read` que o executor já confere num alvo.
2. **Como se declara um read model.** O desenho fala em `Scoped<T>` e em `<read_model>.view`, mas não mostra a declaração.
   *Proposta:* `define_read_model! { sales_by_seller on Order, scope: owner(seller) | aggregate(...), fields: [...], filters: [...], max_page: N }`, listado no `catalog!` (`read_models: [...]`). Cada um gera a action Cedar `<read_model>.view` num grupo próprio (§10) e uma rota `GET`.
3. **Guardado ou calculado.** B1 proíbe matviews sobre dados de raiz e pede views `security_invoker`; o §9 fala em apagar read models com o titular, o que sugere linhas guardadas.
   *Proposta:* na 0.2, calculado na hora, sobre `aprumo.objects`, sob RLS e na transação de leitura da raiz, sem cópia nem defasagem. Tabelas projetadas (atualizadas na mesma transação da Operation) só quando o volume exigir, num marco à parte.
4. **Lista e autorização por linha.** Listar exige decidir `read` (ou `view`) por linha, com cargos (raiz inteira), grants (subárvore pela cadeia de `parent`) e policies da raiz (atributos `access`/`cedar_attr`).
   *Proposta:*
   - um pré-filtro em SQL que nunca deixa de fora uma linha permitida (cargo com o grupo: o tipo inteiro; grant: as subárvores, por um caminho `ltree` gravado na criação, já que `parent` é imutável; policy da raiz que pode liberar: todas as linhas candidatas);
   - depois, a decisão do Cedar por linha, que é a que vale;
   - um teto escrito de linhas examinadas por página.
5. **O que a resposta mostra.** Todos os atributos que o `read` libera, ou só os marcados (`display`, §3.1), ou os `fields` do read model?
   *Proposta:* o GET de um Object mostra todos os atributos (o `read` é do Object inteiro hoje); a lista mostra os `fields` declarados no read model; `display` é o rótulo para UI e listas, não uma permissão.
6. **Paginação e o que ela revela.** Página cheia, página curta e "tem mais" podem revelar linhas escondidas.
   *Proposta:*
   - cursor opaco e assinado (id da última linha visível e o fim do trecho examinado);
   - nenhuma contagem total;
   - a página termina no teto de linhas examinadas ou de linhas devolvidas, e o `next` existe sempre que o trecho examinado não chegou ao fim;
   - o resíduo (quem chama sabe que examinou um trecho) fica documentado.
7. **Auditoria do `aggregate`** ("consultas auditadas", §10). Onde fica o registro?
   *Proposta:* um Event por consulta na cadeia da raiz (quem, qual read model, quais dimensões e filtros, sem resultado), num tipo de Event próprio.
8. **Rate limit de leitura** (§12: "rate limit por pessoa"). Entra aqui ou no marco de rate limits?
   *Proposta:* teto escrito por consulta (linhas examinadas, página, dimensões) aqui; rate limit por pessoa no marco de rate limits.

---

## L1 — GET de um Object (desenho §12, §13)

**Entrega**
- No executor, `Executor::read(client, root, caller, type, id) -> Result<Read, ReadError>`:
  - abre uma transação da raiz só de leitura (`begin_root`, `READ ONLY`);
  - lê o Object e os grants dos ancestrais (`FOR SHARE` não é preciso: nada é escrito);
  - autoriza `<tipo>.read` com as mesmas regras de um alvo com `read`: cargo, grant, policies da raiz, agente só dentro da delegação, Contact só no que está ligado a ele;
  - devolve os atributos.
- Rota `GET /r/{raiz}/{tipo}/{id}` em `aprumo-axum`, para os tipos com `read` declarado e Operations `expose: http`:
  - mesmo token e mesma identidade do `POST`;
  - sem `Idempotency-Key` (não há efeito);
  - corpo no JSON estrito da escrita (`Money` como `{minor, currency}`, `Qty` em string, `Id` em texto);
  - `Cache-Control: no-store`, `Vary: Authorization`.
- OpenAPI com as rotas `GET` e o esquema de cada tipo.
- `base explain <tipo>.read`: quem lê (cargos, grants, policies da raiz que nomeiam a action).

**Testes de ataque** (escritos antes)
- Object sem `read` e Object inexistente: 404 idêntico, byte a byte (mesmo corpo, headers e tamanho).
- Object de outra raiz pelo id: 404 idêntico ao inexistente (RLS; o id não vaza entre raízes).
- Token de outra raiz: 404, como no `POST`.
- Grant revogado: o próximo GET já não lê (sem cache).
- Agente: só dentro dos grupos delegados; `read` liberado por policy da raiz fora da delegação continua negado.
- Contact: lê só o que está ligado a ele.
- Um GET nunca escreve: nenhuma linha em `events`, `objects`, `links` ou `idempotency` depois de mil GETs (conferido no banco).
- Id malformado: 404, não 400 (o formato não vira oráculo diferente de "não existe").

**Pronto quando:** o bank lê uma conta pelo `GET` com o token do titular, e os testes de ataque passam pelo executor e pelo HTTP.

---

## L2 — Read model padrão e listas (desenho §10, B1)

**Entrega**
- Migração: coluna `path ltree` em `aprumo.objects`, gravada na criação a partir da do pai e imutável, como o `parent` (AP005 cobre a troca), com índice GiST. Backfill das linhas existentes, na mesma migração.
- A declaração do read model, conforme a resposta à pergunta 2.
  - O padrão (`Scoped<T>` sem escopo) lista os Objects de `T` que quem chama pode ler.
  - Gera a action `<read_model>.view` num grupo próprio, e a rota `GET /r/{raiz}/{read_model}?filtro=...&cursor=...`.
- Filtros só por igualdade em atributos declarados como filtro (e `unique(lookup)`). Ordem por id (UUIDv7, a ordem de criação).
- Tetos em constantes nomeadas ou na declaração: linhas por página, linhas examinadas por página, filtros por consulta.
- A autorização de cada linha é a mesma do L1 (pré-filtro em SQL que só pode incluir mais; a decisão do Cedar por linha, que é a que vale).
- `base new read_model` escreve a declaração com todos os tetos; `base check` acusa read model fora do `catalog!`; `base explain` mostra a consulta, o pré-filtro e as actions exigidas.

**Testes de ataque**
- **Equivalência (proptest):** para árvores aleatórias de Objects, cargos, grants em subárvores, delegações e policies da raiz, a lista devolve exatamente os Objects que o GET do L1 deixaria ler. Nem uma linha a mais (vazamento), nem uma a menos (pré-filtro errado).
- Nenhuma linha de outra raiz, nem com filtro pelo id dela.
- Filtro sobre linhas que quem chama não lê: a resposta é a mesma de quando elas não existem (o filtro roda depois da autorização, e a página não revela que algo foi descartado além do resíduo documentado na pergunta 6).
- Cursor:
  - adulterado ou de outra raiz, outro read model ou outro principal: recusado igual a um cursor expirado;
  - nunca carrega atributo, só ids e a fronteira do trecho.
- Grant revogado entre duas páginas: a página seguinte já não traz a subárvore.
- `path` não muda depois de criado (o banco recusa) e é sempre o do pai mais o próprio id.
- Teto de linhas examinadas: uma subárvore enorme e ilegível não faz a consulta passar do teto nem do `transaction_timeout`.

**Pronto quando:**
- o bank lista as contas que cada pessoa pode ler, com paginação;
- a propriedade de equivalência passa com pelo menos 2.000 casos no CI;
- a lista de uma raiz com 100 mil Objects, dos quais quem chama lê 10, responde dentro do `transaction_timeout`.

---

## L3 — Escopo `owner(dimensão)` (desenho §10)

**Entrega**
- `scope: owner(dimensão)`: cada linha pertence a um principal pela dimensão (um `cedar_attr: owner(...)` do tipo).
  - O dono vê as suas.
  - O gestor vê as de quem estiver na subárvore onde recebeu, por `grant`, o grupo da action `<read_model>.view` (que fica num grupo próprio, §10).
- `explain` mostra de onde vem cada visão (dono, grant, cargo).

**Testes de ataque**
- Quem não é dono e não tem o grant do `view` não vê a linha, mesmo com `read` no Object por outro caminho, se o read model diz `owner`.
  - **Decisão a confirmar:** o escopo restringe, ou soma ao `read`?
- Grant do `view` numa subárvore não mostra linhas de outra subárvore.
- Dono trocado (o `cedar_attr` mudou) tira a linha do antigo dono na próxima consulta.
- Agente: só com o grupo do `view` delegado.

**Pronto quando:** o exemplo "vendas" (§14: `owner(seller)` + `view` do gestor) roda no bank ou num exemplo próprio, com os testes de ataque.

---

## L4 — Escopo `aggregate` (desenho §10)

**Entrega**
- `scope: aggregate(dimensões: [...], medidas: [count, sum(attr)])`, com as combinações de dimensões permitidas escritas na declaração; qualquer outra é recusada.
- Supressão: um grupo com menos de k titulares distintos (k ≥ 5, escrito na declaração; menor que 5 não compila) não aparece. As somas de grupos suprimidos não vazam em totais.
- Carência de dimensão: a mudança de dimensão de um titular só vale no agregado depois do prazo escrito (padrão 30 dias, na declaração). Isso exige guardar o histórico da dimensão, ou ler a dimensão vigente há N dias dos Events.
  - **Decisão a confirmar:** guardar o histórico ou ler dos Events.
- Auditoria de cada consulta conforme a pergunta 7. Ruído opcional fica fora da 0.2 (documentado).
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
- **Oráculos de paginação:** o tamanho da página e o "tem mais" revelam algo sobre linhas escondidas. A proposta da pergunta 6 limita isso a "existe trecho não examinado" e documenta o resto.
- **Policies da raiz com atributos:** uma policy que libera por `access`/`cedar_attr` impede o pré-filtro de cortar por cargo ou grant. Essas listas examinam mais linhas por página, até o teto.
- **`ltree` e migração:** gravar o caminho em todas as linhas existentes de uma base grande. A migração faz o backfill em lotes de até 5 s (B1: nenhuma transação longa), o que pede um mecanismo de migração em lotes que o aprumo ainda não tem.
