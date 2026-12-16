# aprumo — plano de construção do núcleo

Este plano leva o aprumo da 0.0.1 (ids por raiz + compromissos com sal) até um **núcleo funcional**: um app CRUD com permissões em Cedar, isolamento por raiz no Postgres e cadeia de Events auditável. A referência de comportamento é `docs/design.md` (v17). Quando este plano e o desenho divergirem, o desenho vence; quando o desenho for ambíguo, pare e pergunte.

Fora deste plano (vêm depois, em planos próprios): handlers, agentes, dados pessoais/DEK, read models, importação, integrações, SCIM/Shared Signals, Blobs, offline.

---

## Como trabalhar

### Regras de código
- Rust 2024, `unsafe` proibido, `unwrap`/`expect`/`panic` negados pelo lint (já no workspace). Erros com tipos próprios (`thiserror`), nunca `String`.
- **Guard clauses e early return.** Nada de `if` aninhado além de dois níveis.
- **Localidade:** o comportamento de uma ação se entende num único arquivo. Prefira código explícito e repetido a camadas genéricas. Tipos podem ser compartilhados; comportamento não vira abstração.
- Nada de mágica: todo limite, prazo e teto aparece escrito (constante nomeada ou `base.toml`), nunca um padrão escondido.
- Nada do app privado entra aqui. Exemplos são genéricos (banco, pedidos, aprovação).
- Docs públicas (`///`, README) em inglês. Comentários internos podem ser em português.

### Fluxo por marco
1. Branch `m<N>-<nome>` a partir da `main`.
2. Implementar o marco **com os testes primeiro** para as garantias de segurança (os testes de ataque listados).
3. Rodar a **verificação do marco** (abaixo) até passar inteira.
4. Abrir PR com: o que entrou, como cada item da seção "Pronto quando" foi verificado, e desvios do desenho com justificativa.
5. Antes de pedir merge, rodar uma **revisão independente**: um subagente que não escreveu o código lê o diff contra `docs/design.md` e procura falhas de segurança e quebras de localidade. Corrigir o que ele achar ou justificar no PR.
6. Não fazer push direto na `main`. Não publicar no crates.io (a publicação será por job com Trusted Publishing, M7).

### Verificação padrão (todo marco)
```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo test --workspace --doc --locked
cargo deny check
cargo vet --locked
cargo run -p bank --features base --bin base --locked -- check --src examples/bank/src --policies examples/bank/policies.cedar   # desde o M6
```
Mais, quando o marco toca o banco: os testes de integração contra Postgres 17 real (container), nunca mock de banco.

### Ferramentas de teste
- `cargo-nextest` para rodar os testes.
- `proptest` para propriedades (cadeia, compromissos, ordem de travas, caminhos).
- `trybuild` para testes de **não compila** (as regras que o compilador deve recusar).
- `insta` para snapshots (SQL gerado, schema Cedar gerado, saída do `explain`, OpenAPI).
- `testcontainers` (ou serviço Postgres no CI) com `postgres:17`.
- `cargo-llvm-cov` para cobertura; meta: ≥ 90% de linhas nos módulos de autorização, isolamento e cadeia.

---

## M0 — Fundação do workspace

**Entrega**
- Crates (cada um com um papel só):
  - `aprumo` — tipos do núcleo, executor, erros. Sem I/O de rede.
  - `aprumo-macros` — `define_type!`, `define_link!`, `define_operation!` (proc macros).
  - `aprumo-postgres` — schema, migrações da base, transação por raiz.
  - `aprumo-axum` — API gerada (M5).
  - `aprumo-cli` — binário `base` (M6).
- CI: job de Postgres 17 como serviço; nextest; cobertura publicada como artefato; atualizar `actions/checkout` para a versão com Node 24 (fixado por SHA).
- `CLAUDE.md` na raiz com as regras de código acima (só regras genéricas, nada de produto).
- `examples/bank` vazio, compilando, para ser preenchido ao longo dos marcos.

**Testes:** os 10 atuais continuam passando; um teste de fumaça conectando ao Postgres do CI.

**Pronto quando:** a verificação padrão passa no CI com o Postgres de pé.

---

## M1 — Isolamento por raiz no Postgres (desenho B1)

**Entrega**
- Migração da base: tabelas `objects`, `links`, `events`, `event_values` (valores redigíveis à parte), `roots`.
- Papéis: `aprumo_owner` (NOLOGIN, dono das tabelas), `aprumo_app` (sem `BYPASSRLS`), `aprumo_shredder` (único que apaga em `event_values`).
- `FORCE ROW LEVEL SECURITY` em todas as tabelas de raiz; policies com `nullif(current_setting('app.root', true), '')` em `USING` e `WITH CHECK`.
- Chaves estrangeiras compostas `(root, id)`; `unique` sempre incluindo a raiz.
- `events` append-only: sem `UPDATE`/`DELETE` para `aprumo_app` (por grant e por trigger).
- `transaction_timeout = 5s` e `idle_in_transaction_session_timeout` por `ALTER ROLE`.
- Função de transação por raiz: `SET LOCAL app.root`, confere `current_setting` logo no início e por constraint trigger diferida antes do commit.
- Lint (teste que varre o código e as migrações) que falha com `SET app.root` de sessão, `RESET`, `set_config(..., false)`, `SECURITY DEFINER`, `ALTER ROLE/DATABASE SET app.root`, `CREATE FUNCTION ... SET app.root`.
- Mapeamento de erro do Postgres sem `detail()`; configuração de logs do B1 documentada no README do crate.

**Testes de ataque (todos devem falhar do lado do atacante)**
- Consulta sem `app.root` definido retorna zero linhas em toda tabela.
- Com `app.root = A`, ler, inserir, atualizar ou apagar linha da raiz B: zero linhas / erro de `WITH CHECK`.
- Inserir Link com `from` na raiz A e `to` na raiz B: recusado pela FK composta, mesmo escrevendo SQL direto.
- `UPDATE`/`DELETE` em `events` com o papel do app: recusado.
- Transação que muda `app.root` no meio: recusada pela constraint trigger no commit.
- Transação que passa de 5 s: abortada.
- O papel do app não tem `BYPASSRLS` nem é dono de nenhuma tabela (consulta em `pg_roles`/`pg_class`).
- Lint encontra cada padrão proibido num arquivo de exemplo plantado no teste.

**Pronto quando:** todos os testes de ataque passam contra Postgres 17 real, e o snapshot das policies (`insta`) está revisado.

---

## M2 — Cadeia de Events (desenho §1.4, B4)

**Entrega**
- Event com cabeçalho (raiz, sequência, tipo, ator, proveniência) e campos como compromissos (`Commitment`, já existe).
- Encadeamento: `hash_n = H(domínio ‖ hash_{n-1} ‖ cabeçalho_n ‖ compromissos_n)`, por raiz.
- Valor e sal gravados em `event_values`; o hash da cadeia nunca depende do valor em claro.
- Lista de apagamento assinada (Ed25519): cada redação entra na lista **antes** de executar.
- `verify(raiz)`: confere a estrutura sem decifrar; valor ausente sem entrada na lista → alarme (erro tipado).

**Testes**
- Propriedade: qualquer alteração em qualquer byte de cabeçalho, compromisso ou ordem é detectada.
- Propriedade: apagar valores listados na lista assinada mantém a verificação válida.
- Apagar valor sem entrada na lista → `verify` acusa exatamente aquele Event e campo.
- Lista com assinatura inválida → recusada.
- Dois Events com o mesmo valor têm compromissos diferentes (não relacionáveis).

**Pronto quando:** as propriedades rodam com ≥ 10.000 casos sem falha, e a verificação de uma cadeia de 100.000 Events cabe num tempo medido e anotado no PR.

---

## M3 — Autorização com Cedar (desenho §7)

**Entrega**
- Dependência `cedar-policy`. Schema Cedar **gerado** a partir dos tipos e Operations declarados (snapshot com `insta`).
- Tipos de principal: `Person`, `Agent`, `Integration`, `Contact`, `System`.
- `authorize(principal, operation, recurso, contexto) -> Decision`, padrão negar.
- Regras da base como `forbid`: agente fora de `agents: allow`; agente ou integração em Operation `sensitive`; qualquer coisa entre raízes; `Contact` fora do que foi ligado a ele.
- Grupos de permissões e cargos em código; uma regra por Operation; Operation sem regra não roda.
- Policies da raiz restritas a atributos `access`/`cedar_attr` e `context` (validador recusa o resto).
- "Não escalar" ao dar cargo, grant ou `cedar_attr`: quem dá precisa ter tudo o que está dando.

**Testes de ataque**
- Operation sem regra → negada.
- Agente chamando Operation sem `agents: allow` → negada, mesmo com `permit` explícito na policy da raiz.
- Agente ou integração em `sensitive` → negada.
- Principal da raiz A em recurso da raiz B → negado.
- Policy da raiz usando atributo que não é `access`/`cedar_attr` → recusada pelo validador.
- Policy da raiz com `action` irrestrita → recusada.
- Usuário dando um cargo que ele mesmo não tem → negado.
- Propriedade: para policies e principais gerados aleatoriamente, nenhum `forbid` da base é contornado por um `permit` da raiz.

**Pronto quando:** todos os ataques passam e o schema gerado do `examples/bank` está em snapshot revisado.

---

## M4 — Macros e executor (desenho §3, §4)

Dividido em dois PRs (decisão de 2026-12-07), cada um com revisão independente e CI verde: **M4a** (macros) e **M4b** (executor).

### M4a — Macros

**Entrega**
- `define_type!`: attrs, `invariants`, `actions` (deltas `Money+`/`Qty+`), `ops`, `parent`, `constraints` (`unique`).
- `define_link!`: kinds `parent`, `member_of`, `grant(grupo, ...)`, `ref`; `requires`; `cedar_attr`.
- `define_operation!`: `group:` (obrigatório e único: a regra da Operation); `uses { nome: caminho => modos }` com `read`, `reference`, `create`, `link(L)`/`unlink(L)` e escrita por action/Operation; `check`; `apply`; `sensitive`; `callers`; `agents`; `context`.
- `define_role!`: cargos padrão que toda raiz recebe ao nascer, compostos de grupos.
- `catalog!`: lista explícita de tipos, Links, Operations e cargos; gera o `Catalog` do M3.
- Caminhos: `self | parent | input.x | actor`, `root.T[attr == input.x]`, `input.xs[] in root.T max N`, até 3 passos.
- Money = (i128 em unidade mínima, moeda ISO 4217); deltas `Money+`/`Qty+` de até i64 por chamada (desenho §3.1).

**Testes de não compila (`trybuild`)**, cada um com a mensagem de erro em snapshot:
- Atributo com id de outro Object (tem que ser Link).
- Operation de Object comum escrevendo em outro Object.
- Escrita em outro alvo sem nome de action/Operation.
- Action que pode violar invariante sem `read` e sem `reveals` (e: `credit` sem `read` compila quando só há invariante `>=`).
- Operation que dá `grant` com Operation sensível sem `sensitive: true`.
- Caminho com mais de 3 passos ou lista sem `max`.
- `apply` criando ou removendo Link não declarado com `link(L)`/`unlink(L)`.
- `define_role!` com grupo inexistente; item citado e ausente do `catalog!`; moeda que não existe.

**Outros testes**
- Propriedade: nenhuma sequência de deltas i64 dentro do teto escrito chega ao overflow de i128.
- O `examples/bank` confere que todo `define_*!` dele está no `catalog!` (até o `base check` do M6 fazer isso).

**Pronto quando:** as macros do `examples/bank` geram exatamente o catálogo escrito à mão no M3 (que então é removido), e todos os `trybuild` passam.

### M4b — Executor

Decisões de 2026-12-08 (registradas também no desenho v18):
- `define_operation!` ganha `input: { ... }` explícito e tipado, com todo limite escrito (`Text max N`, `[Id] max N`), campos opcionais (`note?: Text max 500`) e `personal` marcado; é a fonte do schema da API no M5. A macro confere cada `input.x` dos caminhos.
- `creates: true`: `self` é novo, com id UUIDv7 gerado pelo servidor; atributos iniciais vêm do input ou de `init` no tipo; invariantes conferidas no Object novo. O modo `create` no `uses` é o do pai.
- `apply` é fn síncrona e pura, `|self, input, alvos na ordem do uses|`, recebendo handles presos à chamada que só têm os métodos dos modos declarados (actions/Operations nomeadas, `link_*`/`unlink_*` dos Links declarados, leitura só com `read`, `available(n)` até N com `reveals`). Substitui a conferência por tokens do M4a.
- `permissions:` no `define_type!` (`read`, `reference`, `create`, e cada action), cada uma com seu grupo, tudo escrito: viram ações Cedar `<tipo>.<permissão>`. `read` implica `reference`; escrever por Operation usa a regra dela. Permissão que algum `uses` exige e falta = erro de compilação.
- Cargos: tipos internos `aprumo.Role` (id estável por raiz, semeados para cada `define_role!` quando a raiz nasce) e `aprumo.Principal` (provisório, só o id, até existir `define_actor!`), Link interno `aprumo.MemberOf: Role -> Principal`. O executor lê os cargos na mesma transação, sob o advisory lock `(namespace, raiz)` compartilhado; dar/tirar cargo pega o exclusivo, gera Event e segue "não escalar" e `sensitive`.
- `sensitive` falha fechado: o principal autenticado traz `step_up_at`; sem step-up recente (janela em constante), a Operation é negada.
- Events: a referência ao Event da Operation é `cause` no cabeçalho (migração 0003, `cause_seq` com FK e `cause_seq < seq`); o `verify` confere que aponta para um Event de Operation da mesma raiz.
- O executor roda `DECLARATIONS.check_links()` ao iniciar.
- Criação (decisão de 2026-12-08): criar `T` exige a regra da Operation e `T.create`, avaliada sobre o Object novo como será gravado (sob o pai, com atributos iniciais e os Links de `cedar_attr` que a Operation cria); o modo `create` no pai exige `reference`. `T` sem `create` não compila; tipo criável sob um pai que não declara `reference`/`read` é erro no `catalog!`.
- Policies da raiz ficam em `aprumo.roots.policies` (migração 0004), conferidas ao criar a raiz e lidas em toda execução; texto inválido nega tudo.
- Da revisão independente (2026-12-08):
  - recusa da Operation sobre um `self` existente é o conflito genérico (como "não existe"); `Denied` só na criação e em cargos;
  - `T.create` é conferido antes de invariantes e `unique` do Object novo (não revela valores `unique`);
  - dar/tirar cargo só por pessoa (sem `on_behalf_of`); dar cargo já dado ou tirar cargo ausente é conflito, sem Event; Event estrutural com a origem do ator; cargos lidos conferindo o tipo de principal;
  - caminhos: os Objects por onde o caminho passa são travados `FOR SHARE`, e o caminho é resolvido de novo depois das travas (mudou = conflito genérico). Criar filho trava o pai `FOR NO KEY UPDATE` (criações sob o mesmo pai se serializam), para `children(T)` ser estável;
  - teto de leitura escrito: `MAX_READS` (1000 Objects alcançados e travados por execução);
  - `check` só decide: se tentar escrever, a execução é recusada (`CheckWrote`);
  - um Link por (raiz, tipo, from, to) (migração 0005, que recusa rodar se houver repetidos); criar Link existente ou remover inexistente é conflito;
  - listas mantêm a ordem do input; id repetido é erro de input;
  - Operation que cria não pode ser escrita através de outra.
- Antes do merge (2026-12-08): `cedar_attr` conferido ao criar/remover Link (`role(...)` nunca para o próprio ator, `owner(...)` pode; para outro, `may_give`); setters tipados no `self` (`set_<attr>`); a regra da Operation não implica `read` em `self`; `role.give`/`role.take` só para o grupo `role_admin` do `catalog!`; `link(L)`/`unlink(L)` exigem `reference` (ou `read`) no alvo.
- Da segunda revisão (2026-12-08): os handles e setters ficam num módulo oculto gerado pela macro (o `apply`, no módulo do app, não alcança seus campos), e o executor confere todo efeito contra o declarado (action/Operation/Link no alvo que declara o modo; `set` só de atributo declarado do `self`, com o tipo certo; dentro de Operation aninhada, só `set` do próprio `self`): o resto é `UndeclaredEffect`. `link(L)` sem `reference`/`read` também é recusado em execução.
- Kind do Event de cada Object escrito: `<Tipo>.created` na criação; `<Tipo>.<action ou Operation>` quando o Object passou por uma só; `<Tipo>.updated` nos demais casos (inclui `set` no `self`). O Event de cada Object leva só os atributos que mudaram (todos, na criação) e o `id`.

**Entrega**
- Caminhos resolvidos no banco.
- **Executor em ordem fixa**, num arquivo só (`aprumo-postgres/src/executor.rs`) e lido de cima a baixo:
  1. Abre a transação da raiz (M1).
  2. Autoriza a Operation (M3), com os cargos lidos dos Links `member_of`.
  3. Resolve os caminhos de `uses`.
  4. Trava as leituras em ordem canônica `(root, id)` (`FOR SHARE`/`FOR KEY SHARE`).
  5. Autoriza cada modo de cada alvo.
  6. Roda `check`.
  7. Roda `apply` e obtém os rascunhos.
  8. Confere invariantes e o teto de 500 escritas.
  9. Grava estado e Events (M2), commita.
- Events: 1 Event da Operation (kind = nome da Operation, ator, input, autores por campo) + 1 Event por Object/Link escrito (kind = `<Tipo>.<action|created|removed>`, só os campos daquele Object), cada um com `cause` = seq do Event da Operation, na mesma transação. O estado continua em `objects.attrs`.
- Operation aninhada (`read + order.close`): executa check/apply/invariantes dela sobre o alvo, autorizada como se o ator a chamasse; herda `sensitive` e `agents`; grafo acíclico e profundidade máxima escrita.
- `member_of` pega o advisory lock `(namespace, raiz)` como primeiro comando.

**Testes de execução**
- Transferência do `examples/bank`: sucesso; saldo insuficiente → erro de invariante e nada gravado.
- Criação: invariante violada → nada gravado; `unique` repetido → conflito genérico.
- Propriedade: execuções concorrentes de transferências aleatórias nunca deixam saldo negativo e a soma total é preservada (sem write skew).
- Propriedade: para qualquer conjunto de alvos, a ordem de travas é sempre a canônica (sem deadlock entre duas transferências cruzadas).
- Alvo sem permissão de `read` → falha com o mesmo erro e o mesmo tamanho de resposta que "não existe".
- 501 escritas → recusado.
- Tirar cargo numa transação: uma Operation concorrente que já leu os cargos termina, e a próxima já é negada.
- `sensitive` sem step-up recente → negada.
- Adulteração de `cause` (troca, remoção) → `verify` acusa.

**Pronto quando:** o `examples/bank` (Account, Transfer) roda ponta a ponta nos testes.

### M4c — Efeito do grant na subárvore
Próximo marco depois do M4b (decisão de 2026-12-08). Antes dele, permissões valiam só por cargo, na raiz inteira. Entrega o efeito do Link `grant(grupo)` na autorização, restrito à subárvore do `from`, e o "não escalar" ao dar/tirar grant.

Decisões sobre o grant (2026-12-08, no desenho §3.2): união (cargos na raiz inteira, grant acrescenta na subárvore pela cadeia de `parent`, nunca por `ref`); grants dos ancestrais lidos na mesma transação com os ancestrais travados `FOR SHARE`; `MAX_DEPTH` (16) escrito, criar filho mais fundo é recusado; `parent` imutável (migração 0006, AP005); `explain` diz se veio de cargo ou de grant (e em qual Object); quem dá `grant(g)` em X tem `g` em X; revogar não cascateia; `reshare: false`; grant só para Person e Contact, e para Contact só de grupos que Contact chama. A Operation que cria é autorizada no passo 5, sobre o Object novo já sob o pai (os grants vêm de lá).

Da revisão independente (2026-12-08): criar sob um pai sem permissão é o conflito genérico (igual a pai inexistente), e a profundidade só é dita a quem pode criar ali; o último `role_admin` conta só pessoas (agente com o cargo não gere cargos); Contact com grant num Object conta como ligado a ele; Objects não são apagados (AP006, para `parent` imutável valer também contra apagar e reinserir).

**Testes (grant)**
- Propriedade do M3 com grants aleatórios: nenhum `forbid` da base é contornado.
- Grant vale em X, abaixo de X e em filho criado sob X; não em irmão, acima nem por `ref`.
- Revogação vale na próxima Operation; repasse dentro da subárvore ok, fora negado; `reshare: false` nega repasse; revogar Bruno não remove o grant que ele deu a Carla; renúncia ao próprio grant.
- Filho além de `MAX_DEPTH` recusado; trocar `parent` recusado pelo banco.
- `explain` com `Via::Grant(objeto)`; root policy não nomeia `Grant`.
- trybuild: grant do grupo `role_admin`; grant para Agent; grant a Contact de grupo só de Person.

Decisões de 2026-12-08 (também no desenho):
- Grant de grupo que contém poder estrutural da raiz (hoje: o grupo `role_admin`; depois, policies da raiz e cargos em runtime) é erro de compilação no `catalog!`: o escopo de subárvore não se aplica a poderes da raiz.
- Renunciar ao próprio cargo é sempre permitido (pessoa, step-up, gera Event), sem `role_admin`.
- Tirar ou renunciar a um cargo que deixaria a raiz sem nenhum membro com o grupo `role_admin` (por qualquer cargo) é conflito, conferido sob o lock exclusivo de `member_of`.
- Agente com `Delegator::Role` nunca cria nem remove Link com `cedar_attr` (falha fechado). Caminho legítimo: o agente gera rascunho e um humano do cargo confirma; na confirmação o "si mesmo" é quem confirma.
- `may_give` junta as policies por nome de atributo `cedar_attr` (dois Links com o mesmo nome somam o que liberam): mais grupos exigidos, portanto conservador.

**Testes**
- `grant(...)` do grupo `role_admin` não compila (trybuild).
- O último gerente não sai (nem renunciando); sai se outro cargo ainda dá `role_admin` a alguém; duas retiradas ou renúncias concorrentes cruzadas dos dois últimos admins: uma passa, a outra é recusada.
- Agente com `Delegator::Role` criando ou removendo Link com `cedar_attr`: negado.
- Remoção cruzada (um admin tira o cargo do outro ao mesmo tempo) não acontece no banco de exemplo: o supervisor não pode tirar `manager` (escalaria). A concorrência é provada com duas renúncias simultâneas sob o lock exclusivo.

### Pendências registradas
- Operations sobre um Link (`define_operation! { x on <Link> }`, com origens `link`/`from`/`to` nos caminhos), previstas no desenho §4: entram no M4b. Até lá, essas origens são recusadas em compilação.
- Operation aninhada (desenho §4): no M4a só `sensitive` é herdado. Herança de `agents: allow`, step-up, confirmação e `triggers`, grafo acíclico e profundidade máxima escrita entram no M4b.
- O executor (M4b) chama `DECLARATIONS.check_links()` ao iniciar e recusa iniciar se falhar (sombra de Link). O `base check` (M6) acusa `define_*!` fora do nível de módulo.
- `member_of`: até o M4b definir o que uma participação dá, criar ou remover um Link `member_of` exige `sensitive: true` (conservador).
- No M4b, o `apply` passa a receber tipos que só permitem criar/remover os Links declarados com `link(L)`/`unlink(L)`; no M4a a regra é conferida por leitura dos tokens.
- Cargos criados por raiz em runtime (compostos de grupos, Operation `sensitive`, "não escalar") fazem parte do desenho e não entram no M4. Os cargos de `define_role!` são só os padrão de cada raiz nova.
- Operation escrita através de outra (`read + order.close`) não tem `uses` próprio no M4b (conferido em compilação): profundidade 1, grafo acíclico por construção, todas as travas conhecidas antes de travar. Aninhar com `uses` próprio fica para depois.
- Operations sobre um Link (origens `link`/`from`/`to`) e o passo `.from` continuam recusados em compilação; listas de registros (`input.items[].product`) também.
- Grant para equipe (via `member_of`): um grant cujo `to` é um Object de equipe, valendo para os membros.
- Agentes não usam grants nem os cargos de quem representam (a autoridade é a do próprio agente; falha fechado). Delegação `allow(agente) ∧ allow(pessoa)` (desenho §7) fica pendente.
- Remover o cargo do último admin "sendo removido" por outro não acontece: quem remove tem `role_admin` e continua; só a renúncia (ou cargos dados a não pessoas) chega ao último, e ambos são testados.
- Mudar as policies de uma raiz depois de criada (Operation estrutural, `sensitive`, "não escalar") não entra no M4b.
- Os Links de `cedar_attr` do alvo são lidos sem trava de Link (as travas são por Object): um Link criado/removido por execução concorrente pode não ser visto. Rever junto com o M4c.
- O pai entra na entidade Cedar do Object no M4c (o `T.create` já é avaliado depois de resolver o pai).
- O setter de `Money(XXX)` confere a moeda em execução (`BadSet`), não em compilação: `Money` carrega a moeda como valor.
- Setters de atributos `access` existem sem "não escalar" (pendência abaixo).
- Do M3: "não escalar" na escrita de `access`, Contact "só entrega e só lê".
- Criar raiz deve virar Operation do sistema (hoje o papel do app insere em `roots`).

---

## M5 — API gerada (desenho §11, §12, §13)

Dividido em dois PRs (decisão de 2026-12-08), cada um com revisão independente e CI verde: **M5a** (base, sem rede) e **M5b** (`aprumo-axum`).

### M5a — Identidades, delegação e erros (sem rede)

Decisões de 2026-12-08 (também no desenho):
- **Identidades:** tabela por raiz `(iss, sub) → principal`, única na raiz (ligar identidade de outro = conflito). `identity.add`/`identity.remove` da base: `sensitive` (pessoa com step-up), só `role_admin`, com Event; a primeira identidade entra no `create_root`. Sem rota HTTP no M5. Remover identidade revoga na próxima requisição. Remover a única identidade do último membro com `role_admin` é recusado (mesma trava do último admin: admin = pessoa com cargo de `role_admin` **e** identidade ligada). Pendência do marco SCIM: provisionamento por integração exigirá exceção desenhada ao `sensitive`, sem afrouxá-lo de forma geral.
- **Delegação pessoa → agente:** registro estrutural na raiz com lista fechada de grupos e validade escrita, criado pela própria pessoa com step-up, "não escalar" (só grupos que ela tem), revogável. Autoridade do agente = grupos da delegação ∩ grupos da pessoa no momento (cargo, ou grant no Object). Mantém `agents: allow`, `sensitive` proibido, "si mesmo" = a pessoa. Sem delegação válida, ou `act` diferente do registrado = não autenticado (401 no M5b). Os cargos e grants do próprio agente não contam (grant não aponta para Agent).
- **Agente com `Delegator::Role`** nunca cria nem remove Link estrutural (`grant`, `member_of`, `cedar_attr`): regra única; caminho legítimo = rascunho + confirmação de um humano do cargo.
- **`grant.renounce`** da base: remove um Link de grant que aponta para quem chama, sem exigir grupo do app; só humanos (Person/Contact; nenhum agente renuncia por ninguém), sem step-up, com Event e trava de escrita no Object do grant; grant de outro ou inexistente = o mesmo "não existe". Não cascateia.
- **Erros** ("o status só depende do que quem chama já sabe"): recusa ou ausência do `self` = `NotFound` (idênticos); falha em alvo (inexistente, sem `read`, criação sob pai inacessível) = `Conflict` (idênticos); `Forbidden`/`Denied` só quando a recusa não depende de Object (principal fora de `callers`, grupo da Operation em lugar nenhum, criação sem pai recusada, "não escalar"); invariante legível = `InvariantViolated`, senão `Conflict`; step-up = `StepUpRequired`.
- **Idempotência:** `Idempotency-Key` obrigatória (até 255 caracteres imprimíveis), registrada na **mesma transação** da Operation, única por (raiz, ator, Operation, chave), com hash do corpo e só ids/status; concorrente com a mesma chave espera e devolve a mesma resposta; só sucessos são guardados; corpo diferente = erro genérico; janela em constante (24h); limpeza por papel próprio do banco, não pelo app.

Da revisão independente (2026-12-08):
- Um agente nunca remove um Link estrutural da sua pessoa sem os grupos (renúncia livre só para humano agindo por si); "si mesmo" de um agente é só a pessoa.
- A chave de idempotência pertence ao ator **e** a quem ele representa; a linha guarda o `self` da chamada (mesma chave e corpo sobre outro Object = reuso recusado).
- `identity.add` liga a um principal existente do mesmo tipo (senão `NotFound`, igual para qualquer outro id) ou a um novo, com id gerado pelo servidor; tipos que entram: Person, Contact, Agent, Integration (nunca System). Delegar exige o agente já existente (senão `NotFound`): nenhum dos dois cria principal a partir de um id dado.

Respostas do dono depois da revisão (2026-12-08): recusa antes do Cedar só se nem cargo, nem grant, nem policy da raiz que nomeie a Operation pode liberá-la; agente por pessoa = duas avaliações (pessoa como principal; agente só para os `forbid` da base), decisão = interseção; agente só autentica com a pessoa tendo identidade ligada; tipo da pessoa em `callers` e `agents: allow`; delegação de no máximo 90 dias (`MAX_DELEGATION`); repetir a chave depois de perder o acesso devolve só status e ids (aceitável; documentado no desenho §11).

**Testes**
- No executor, as variantes que o HTTP vai igualar já são indistinguíveis: `self` negado vs inexistente; alvo sem `read` vs inexistente; criação sob pai inacessível vs inexistente.
- Identidade: ligar a de outro = conflito; remover revoga; não remove a única do último admin.
- Delegação: pessoa perde cargo → agente perde na próxima Operation; expirada = não autenticado; `act` sem delegação = não autenticado; delegar grupo que não tem = negado; agente não faz `sensitive`.
- Agente com `Delegator::Role` criando ou removendo grant e `member_of`: negado.
- `grant.renounce`: funciona sem a Operation do app; agente não renuncia; grant alheio igual a inexistente.
- Idempotência: duas chamadas simultâneas com a mesma chave executam uma vez; repetir depois do commit não duplica; chave de outro ator não colide; corpo diferente recusado; chave fora do formato recusada.

### M5b — API HTTP (`aprumo-axum`)

Decisões de 2026-12-08:
- Rotas: `POST /r/{raiz}/{tipo}/{id}/{op}` e `POST /r/{raiz}/{tipo}/{op}` na criação, só Operations com `expose: http`; path explícito opcional em `expose: http(path: "...")`, sempre sob `/r/{raiz}`; rota duplicada = erro de compilação. Corpo = input tipado. Resposta só com status e ids (id criado, seq do Event), nunca atributos. GET fica para os read models. Rota da base `POST /r/{raiz}/grants/{link}/renounce`.
- Autenticação por trait; referência JWT: `(iss, sub)` → principal pela tabela de identidades (sem identidade = 401, sem JIT; o tipo vem da tabela, não de claim); `aud` contém o identificador configurado da API; a raiz vem de claim configurável ou resource indicator (RFC 8707), raiz do token ≠ raiz do path = 404; step-up por `acr` (exigido em configuração) + `auth_time`; agente por `act` (RFC 8693). Validação estrita: só EdDSA, `typ` `at+jwt`, `iss` em allowlist, `exp`/`nbf` com folga escrita, JWKS em cache com recarga por `kid` desconhecido limitada por tempo.
- HTTP: `NotFound` = 404; `Conflict` = 409; `Denied`/`Forbidden` = 403; `InvariantViolated` = 422 com o atributo; input = 400; step-up = 401 com `WWW-Authenticate: Bearer error="insufficient_user_authentication"` (RFC 9470); token inválido = 401; `Idempotency-Key` ausente ou fora do formato = 400; corpo diferente com a mesma chave = 422 genérico; em andamento = espera.
- OpenAPI gerado (snapshot).

Decisões de 2026-12-09:
- **JSON:** `Id` = UUID em texto; `Money`/`Money+` = `{"minor": "1234", "currency": "BRL"}` (minor em string decimal); `Qty` = string decimal; `Int` = número JSON só com |n| ≤ 2^53−1 (fora = 400; limite no OpenAPI); `Text`/`Bool` nativos. Strings numéricas canônicas (só dígitos e `-` opcional; sem `+`, zero à esquerda, espaço ou expoente; fora = 400). Chave JSON repetida = 400; campo desconhecido = 400; campo opcional (`x?:`) pode faltar, `null` = 400; obrigatório ausente ou `null` = 400. Resposta: `{"event": "123", "id": "uuid"}` (`event` em string; `id` só na criação).
- **JWKS:** validação estrita e cache atrás de uma trait `KeySource`; referência com `reqwest` + rustls atrás da feature `jwks-http` (ligada por padrão). URL do JWKS só por configuração (ignora `jku`/`x5u`/`jwk`/`x5c` do token); só HTTPS; sem redirect para outro host; timeout, tamanho máximo e número máximo de chaves em constantes; só chaves OKP/Ed25519 com `use`/`alg` compatíveis; falha na recarga mantém o cache até vencer; `kid` desconhecido segue recusado.
- **Configuração:** `HttpConfig::new(...) -> Result`, sem `Default` (todos os campos obrigatórios); recusa issuers vazios, issuer não-HTTPS, audiência vazia, `clock_skew` acima do teto em constante e janela de step-up acima do teto. A base não lê arquivo nem variável de ambiente.

Da revisão independente (2026-12-09): `act.iss`, se presente, tem de ser igual ao `iss` do token; NUL em `Text` e em `sub` é recusado (400/401, nunca 500); `[Id]` com id repetido é 400; JSON do token lido estritamente e `crit` recusado; o cache de chaves serve `kid` conhecido sem esperar recarga (uma recarga por vez); o pool tem teto escrito (`MAX_CONNECTIONS`); limite do corpo antes de qualquer leitura (413); esquema `Bearer` sem diferenciar maiúsculas; cliente JWKS sem proxy do ambiente, mesma porta no redirect; `too_many_reads` no HTTP é o 409 genérico (o caminho pode passar por Objects que quem chama não lê).

**Testes de ataque**
- `alg: none`, `alg` trocado, `kid` desconhecido em rajada, `iss` fora da lista, `aud` de outra API, identidade não ligada, `act` forjado sem delegação; token expirado, assinatura errada → 401.
- Raiz do token ≠ raiz do path → 404.
- Comparação byte a byte (status, headers, corpo, tamanho) dos pares iguais: `self` negado vs inexistente; alvo sem `read` vs inexistente; criação sob pai inacessível vs inexistente.
- Mesma `Idempotency-Key` com corpo diferente → recusado.
- `jku` apontando para outro servidor; JWKS com chave RSA e mesmo `kid`; JWKS gigante; redirect.
- Corpo com chave repetida, campo desconhecido, número fora do intervalo ou não canônico → 400.
- Cada recusa de `HttpConfig::new` na partida.

**Pronto quando:** o `examples/bank` sobe como servidor e um teste HTTP faz a transferência de ponta a ponta.

---

## M6 — CLI `base` (desenho §0)

Decisões de 2026-12-09:
- **Escopo:** `base new`, `base explain` e `base check` com o que já existe. `triggers`, `.trust` e `base fix` ficam como pendência até existirem handlers (`define_handler!`) e `Tainted`.
- **Como a CLI vê o app:** um bin `base` de duas linhas no próprio app (`aprumo_cli::main(DECLARATIONS, catalog())`). `explain` usa os metadados compilados; as conferências de fonte leem o código com `syn`, sem executar o app. O bin não conecta ao banco nem serve HTTP; policies da raiz (para `explain` e `check`) vêm por arquivo.
- **`base new`** só cria arquivos novos (recusa sobrescrever) e imprime as linhas a acrescentar (`mod`, `catalog!`), sem editar arquivos existentes; todo limite escrito no arquivo gerado.
- **`base check`** acusa: `define_*!` fora do `catalog!`; `define_*!` fora do nível de módulo; Link sombra (`check_links`); os avisos do catálogo (ex.: grupo sem cargo); policy da raiz que faz um `cedar_attr`/`access` liberar Operation `sensitive` (as atribuições existentes precisam de reconfirmação com step-up). Sai com código de erro se acusar algo; roda no CI sobre o `examples/bank`.
- **`base explain`**: saída determinística (snapshot) com travas, alvos, autorização (grupo, cargos, grants, policies da raiz que nomeiam a Operation) e efeitos.
- Ajuste do M5b no mesmo branch: `iat` obrigatório; `exp − iat ≤ max_token_lifetime` (no `HttpConfig`, com teto em constante, 24h); `iat` no futuro além da folga = 401; README: conexão com o Postgres por TLS fora da rede local.

**Entrega**
- `base new <type|link|operation>`: gera o arquivo com todos os limites escritos (nada implícito).
- `base check`: as acusações acima.
- `base explain <operation>`: travas, alvos, autorização e efeitos em linha.

**Testes:** snapshots do `explain` sobre o `examples/bank`; o `check` passa no bank e falha num exemplo plantado para cada acusação; o arquivo do `base new` compila (trybuild) e passa no `check`.

**Pronto quando:** um arquivo criado pelo `base new` compila e passa no `base check` sem edição.

Da revisão independente (2026-12-09): os templates usam `use super::*` (funcionam com os tipos num submódulo; o teste usa esse layout e as linhas impressas); `base new` recusa palavras reservadas do Rust e `read`/`reference`/`create`; o `check` compara tipos e Links pela identidade (módulo + nome; a sombra de mesmo nome noutro módulo é acusada), acusa `define_*!` renomeado (`use ... as`) ou escrito dentro de outra macro, ignora `#[cfg(test)] mod`, não segue symlinks e acusa declaração ilegível; argumentos estritos (flag desconhecida, sem valor ou repetida, posicional a mais = uso, código 2); o `explain` mostra a trava de vínculos, os Objects por onde o caminho passa, a recusa antes de qualquer Object, as regras de Link, o agente delegado, as policies da raiz sobre cada permissão que a execução pede, e os efeitos de Operation aninhada pelo tipo dela; o CI roda o `check` com as policies do bank (`examples/bank/policies.cedar`).

Respostas do dono depois do merge do M6 (2026-12-09), feitas no início do branch do M7:
- **Aviso** (não falha): policy da raiz que libera por atributo uma permissão de alvo usada por Operation `sensitive`, nomeando a Operation (só para alvos de tipo conhecido em compilação).
- **Erro:** `permit` sem condição numa Operation `sensitive`, e (achado 7 da revisão, decisão do dono) `permit` sem condição numa permissão de alvo usada por Operation `sensitive`. "Sem condição" inclui condição que não lê atributo do recurso nem do contexto (`when { true }`, `unless { false }`).
- O template de Link escreve `requires: []` explícito (o `define_link!` aceita lista); o `check` avisa `requires` vazio em Link estrutural (`grant`, `member_of`, `cedar_attr`). O bank passou a escrever os seus.
- O bin `base` fica atrás da feature `base` (`required-features`); `base new`, a doc da CLI e o README mostram `cargo run --features base --bin base`.
- CI: os testes da CLI (com o trybuild) e o `base check` rodam num job paralelo (`cli`).

**Pendências:** `triggers`/`base fix` (com handlers), `.trust` (com `Tainted`), `define_*!` fora do nível de módulo é acusado pelo `check` mas as macros continuam aceitando.

---

## M7 — Publicação 0.1

**Entrega**
- Job de publicação separado, com Trusted Publishing do crates.io (sem token guardado), conferindo o checksum do `.crate` contra o artefato atestado.
- `cargo-vet` inicializado.
- README com o exemplo do banco e o que está pronto e o que não está.
- `CHANGELOG.md`.

**Pronto quando:** uma tag `v0.1.0` publica os crates pelo job, e o docs.rs gera a documentação de todos.

**Feito (2026-12-09):** a tag `v0.1.0` (commit `b5d8db4`, merge da revisão final) publicou os cinco crates pelo job (run `48201270898`).
- A primeira tentativa falhou no `publish` porque o crate `aprumo` não tinha Trusted Publisher. O dono o configurou, e o re-run do job pulou `aprumo-macros` (já no índice com o checksum atestado) e publicou os outros quatro. A retomada funcionou como desenhada.
- Conferido por fora do job:
  - o artefato atestado (`SHA256SUMS`) bate com o `cksum` do índice do crates.io para os cinco;
  - `gh attestation verify` aceita os cinco `.crate`, emitidos por `release.yml` em `refs/tags/v0.1.0`;
  - o docs.rs gerou a documentação dos cinco em 0.1.0 (`doc_status: true`).
- Pendente, com o dono: *yank* das 0.0.1 dos cinco crates (passo 6 de `docs/release.md`).

**Decisões do dono (2026-12-09):**
- **Exceção única a "nunca publicar à mão":** o Trusted Publishing do crates.io só se configura em crate que já existe. O dono publica uma vez, à mão, a 0.0.1 de `aprumo-macros`, `aprumo-postgres`, `aprumo-axum` e `aprumo-cli` a partir da `main` (código real; os três últimos com `--no-verify`, porque a `aprumo 0.0.1` publicada é um placeholder, e são *yanked* depois da 0.1.0). Em seguida: Trusted Publisher de cada crate apontando para `release.yml`/environment `release`, `github:inthurns:maintainers` como dono, "Trusted Publishing only" em todos (inclusive `aprumo`), token revogado. Passo a passo em `docs/release.md`. A 0.1.0 sai só pelo job.
- Os cinco crates em 0.1.0, na ordem das dependências; `bank` segue `publish = false`. README com seção de maturidade (0.x, fixe a versão; pronto; ainda não existe; limites conhecidos) e o `CHANGELOG.md` com o mesmo resumo.
- Disparo: tag `v*` com ruleset (só admins criam; ninguém apaga nem move); environment `release` com aprovação do dono, aceitando só tags `v*`. O job 1 (`package`, sem OIDC) falha se o commit da tag não descende da `main` ou se a versão dos crates difere da tag; empacota offline depois de `cargo fetch`. O job 2 (`publish`, único com `id-token: write`) atesta os `.crate`, confere que reempacotar dá os mesmos bytes (o empacotamento é reprodutível), publica na ordem das dependências com `crates-io-auth-action` fixada por SHA e espera o índice de cada crate, conferindo que o checksum do índice é o atestado. Sem `pull_request_target`/`workflow_run`, sem cache. A configuração do GitHub está no README ("Releasing").
  - Toolchain fixo no release (`RUST_TOOLCHAIN`, hoje 1.100.1), lido pelos dois jobs: o reempacotamento do `publish` usa o mesmo Rust que gerou os `.crate` atestados. Trocar é decisão explícita, num PR.
  - A atestação fica no job de publicação, não no de empacotamento, para que `id-token: write` exista só num job; o que ela cobre é o artefato produzido pelo job 1.
- `cargo-vet`: `cargo vet init` com imports públicos (Mozilla, Google, Bytecode Alliance, ZcashFoundation); o resto em `exemptions`, versionado em `supply-chain/`; `cargo vet --locked` num job paralelo do CI. Isenção nova em PR precisa de justificativa no PR.
  - Os cinco crates têm `policy.<crate>` com `audit-as-crates-io = false`: o nome no crates.io é este workspace (inclusive as 0.0.1 do bootstrap), não terceiro a auditar (o `cargo vet` não guarda comentários no `config.toml`).
  - **Meta:** substituir as isenções das dependências críticas (`cedar-policy`, `tokio-postgres`, `ed25519-dalek`, `rustls`) por auditorias importadas ou próprias.

---

## Revisão final do núcleo
Antes da tag 0.1, rodar uma rodada de revisão com subagentes independentes (segurança, isolamento, DX), cada um recebendo só `docs/design.md` e o código. Cada falha encontrada vira primeiro um teste que falha e depois a correção.

**Lacuna do M5b fechada (branch `review-core`):** o `HttpJwks` é testado contra um servidor TLS real, com uma CA de teste em `crates/aprumo-axum/testdata/` (publicada com o crate, para os testes rodarem a partir do pacote) e confiada só por um construtor privado. Cobre:
- redirect para o mesmo host e para outro host: 3xx é falha (`KeyError::Redirected`), e o outro host nunca é consultado;
- JWKS de 64 MiB sem `Content-Length`: cortado no teto;
- o proxy explícito: é a única saída, e um proxy fora do ar faz o fetch falhar em vez de ir direto;
- proxy das variáveis de ambiente: ignorado (teste em processo filho);
- `HttpJwks::new`: não confia na CA de teste.

Sem as guardas, os testes de proteção falham (conferido por mutação).

**Rodada de revisão (2026-12-08)**

Quatro revisores independentes (segurança, isolamento entre raízes, DX, cadeia de suprimentos/release), cada um só com `docs/design.md` e o código. Bloqueadores e importantes viraram primeiro um teste que falha e depois a correção (PR `review-core`). Decisões do dono nesta rodada:
- **Identidade (§12.1):** `identity.add` em principal existente:
  - para si mesmo, sempre;
  - para outro, só se ele não tem identidade (recuperação) e com "não escalar";
  - para outro que ainda tem identidade, recusado.

  `identity.remove` de outro segue "não escalar".
- **Caminho (§12):** atravessar um Object exige `read` nele, em cada passo (fora o `self`). Sem `read`, 409 idêntico ao de inexistente. O `explain` mostra cada travessia.
- **Agente e Link estrutural:** todo agente (por pessoa ou por cargo) é recusado ao criar ou remover `grant`/`member_of`/`cedar_attr`. **O que vai reabrir isso é a confirmação humana** (rascunho + confirmação, §4.1).
- **JWKS (B5):** nenhum redirect; proxy de egress só por `HttpSettings::egress_proxy`, validado na partida, nunca lido do ambiente. Substitui a decisão do M5b.
- **CODEOWNERS:** `@inthurns/maintainers`. Ligar "Require review from Code Owners" só com um segundo mantenedor.

Achados corrigidos (bloqueador = B, importante = I):

| Revisor | Achado | Correção |
|---|---|---|
| Segurança (B) | Escrever atributo `access` não seguia "não escalar" | `Gift::Access`: quem escreve tem os grupos do que as policies liberam por ele |
| Segurança (I) | `identity.add`/`remove` permitia personificar | Regra de identidade acima |
| Segurança (I) | Caminho revelava a existência e os Links de Object ilegível | `read` em cada Object atravessado |
| Segurança (I) | `permit` da raiz numa permissão de alvo ignorava a delegação | Agente só usa grupos delegados em toda ação |
| Segurança (I) | Agente por pessoa escrevia Link estrutural sem confirmação | Recusado, como acima |
| Isolamento (I) | Lock de `unique` sem a raiz na chave | Migração 0008 (`lock_id`): chave = `lock_id` + hash |
| Isolamento (I) | `hashtext(raiz)` colidia entre raízes nos locks de cadeia e `member_of` | Locks `(namespace, lock_id)`, como o desenho B1 pede |
| Supply (I) | A configuração do GitHub de que o release depende não existia | Passo que recusa o release sem environment, ruleset de tag e ruleset da `main`; docs |
| Supply (I) | Atestação antes da conferência dos bytes | Atesta depois do reempacotamento |
| Supply (I) | Token do bootstrap exposto a build scripts | Pacote conferido sem token; `publish-new` inline com `--no-verify`; `change-owners` à parte |
| Supply (I) | Sem CODEOWNERS | `.github/CODEOWNERS` + passo de CI |
| Supply (I) | JWKS seguia redirect e não usava proxy | Como acima |
| DX (B) | Nenhum caminho do README até um app rodando | `examples/bank/examples/server.rs` (compilado no CI, rodado à mão) + "Getting started" |
| DX (I) | Sintaxe das macros fora do docs.rs | Referência em `crates/aprumo-macros/docs/` nas macros públicas |
| DX (I) | Escritas de `roles` públicas pulavam o executor | `pub(crate)` |
| DX (I) | Exemplo fabricava step-up | `Caller` e README dizem de onde vem `step_up_at` |
| DX (I) | Erros engolidos sem diagnóstico | `Api::report_to` e `Invalid(reason)` |
| DX (I) | Erros de macro sem o culpado | Mensagens com o atributo, a Operation ou o grupo (`decl::Message`); typo em `requires` aponta para o nome |
| DX (I) | README dizia que servia o OpenAPI | Corrigido: o documento é gerado para o app servir |
| Supply (menor, regressão deste PR) | `testdata/` excluída quebrava os testes do pacote | Publicada |
| Revisão do PR (should-fix) | `access` vindo do input numa criação pulava "não escalar" | Entra no mesmo "não escalar" (o `init` é do app) |
| Revisão do PR (should-fix) | Admin assumia o agente de outra pessoa (a regra de identidade comparava cargos, e o poder do agente é a delegação) | Só quem delegou muda a identidade do agente; a mudança remove as delegações dos outros (decisão do dono, §12.1) |

**Pendências da revisão final (menores), sem bloquear a 0.1:**
- Segurança:
  - um segundo Link `owner` a si desliga um `forbid` que lê `holder`;
  - os tetos de leitura são conferidos depois de trabalho sem limite (`LIMIT MAX_READS+1` nas consultas de `children`/`links`);
  - `grant.renounce` sem `Idempotency-Key`;
  - referenciar principal revela se ele existe;
  - as checagens de efeito confiam no `LinkMeta` do próprio efeito.
  - **Decidido pelo dono (antes era pergunta):**
    - escrever atributo `access` que alguma policy da raiz lê num `permit` de Operation `sensitive` exige step-up recente (401), e o `base check` avisa nas Operations do tipo;
    - escrever `access` é estrutural (§42): todo agente é recusado até existir a confirmação humana.

    Os dois estão no §42 do desenho.
- Isolamento:
  - `Principal`/`Caller` não carregam a raiz;
  - `begin_root` não confere se o papel de login é membro de `aprumo_owner`.
- Supply chain:
  - conferir o checksum de cada crate antes de `cargo publish` (hoje só depois, no índice);
  - fixar o toolchain contra `rust-toolchain.toml` (`RUSTUP_TOOLCHAIN`);
  - empacotar em sandbox sem rede (`unshare -rn`);
  - no `deny.toml`: `multiple-versions` como erro (o `base64` 0.22 do `aprumo-axum` duplica o 0.23), banir `openssl-sys`/`native-tls` e lista de crates com build script;
  - imagem do `cargo-deny-action` e `ubuntu-latest` sem pin;
  - auto-aprovação no environment;
  - CI sem `cargo package`;
  - meta do cargo-vet (auditorias das dependências críticas) continua.
- DX:
  - erros em cascata quando um `define_operation!` falha (o resto acusa itens ausentes);
  - typo num modo sugere renomear o método do handle;
  - dica do `base new` ignora o `--dir`;
  - `--help` sai com 2;
  - `explain` com typo não lista as Operations;
  - `--policies` inválido sai com 2;
  - achados do `check` sem caminho relativo nem linha;
  - `ops` do tipo não é conferido contra o `catalog!`;
  - `execute(this: Option<u128>)` com a escolha errada vira `NotFound`;
  - `give_role` por string;
  - `router` recebe as declarações de novo;
  - docs internas (passos do plano, módulos omitidos no `//!`);
  - o snippet do README é um trecho, não o arquivo inteiro.
