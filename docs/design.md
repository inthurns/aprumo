# aprumo — desenho (v31)

Framework público (MIT), todo em Rust, para sistemas de negócio (CRUD com permissões, auditoria e integrações). Não é para simuladores. Postgres 17+ (ltree, btree_gist), base dedicada; Cedar.

Parte A é o que o dev usa. Parte B são as garantias da implementação da base.

# Parte A — o que o dev usa

## 0. Filosofia
- **Um jeito só**, poucos conceitos (núcleo ~17 termos; total ~60, em camadas §15; a camada 3 é opcional).
- **Nenhum limite invisível:** todo limite, prazo e cota (rate limits, TTLs, carências, tetos) é escrito pelo `base new` no arquivo ou no `base.toml` do app.
- **Object conhece a si mesmo, seus Links de saída e o seu pai.** Toda interação com outros objetos mora no Link ou no tipo de interação. Atributo com id de outro Object é proibido: referência é Link.
- **Escolha:** relação simples → Link; estado próprio ou mais de duas pontas → tipo de interação.
- **Autorização num lugar só: Cedar.**
- **Localidade:** uma ação num arquivo. A Operation declara `uses` e `triggers` (nomes dos handlers); conferidos; `base fix` mantém `triggers`; estrutural é inferido e mostrado no `explain`.
- **Explícito > mágico;** nenhum limite ou prazo invisível (o `base new` escreve os valores).
- **Simples onde dá;** garantias do Postgres antes de mecanismos próprios.
- **Segurança por tipos, visível só quando importa:** o dev vê `Tainted<T>` e `.trust("motivo")`; o resto (proveniência, `WriteOnly`) é inferido pela base.

## 1. Primitivas
1. **Object** — tipo, id, raiz, atributos.
2. **Blob** — conteúdo ligado a Object.
3. **Link** — dois Objects da mesma raiz; atributos; estruturais guardam `granted_by`.
4. **Event** — imutável; a cadeia de hash cobre **compromissos** dos valores, não os valores: `H(domínio ‖ tamanho ‖ sal ‖ valor)` com sal aleatório de 128 bits **por ocorrência** (por Event e campo). Valor e sal ficam juntos na tabela redigível e são apagados juntos. A verificação confere a estrutura sem decifrar; todo valor ausente precisa constar da lista de apagamento assinada (senão, alarme).
5. **Run** — trabalho com estado.
6. **Policy** — Cedar, padrão negar.

## 2. Raiz
- Raiz no path (`/r/<raiz>/...`). Tokens de agente com audience de uma raiz. Sem Link entre raízes; entre raízes só por parceria + saga.

## 3. Tipos

### 3.1 `define_type!`
```
define_type! { Account {
  attrs: { number: Text unique(lookup), balance: Money },
  invariants: [balance >= 0],
  actions: { credit: balance += Money+, debit: balance -= Money+ },
  ops: [open],
}}
```
- Marcadores: `display`; `personal` (dono do dado = o próprio Object; `personal(of: actor)` ou `personal(of: link L)` com L estrutural); `retain(legal, 5y)`; `access` (usável em policy da raiz; escrever é estrutural: "não escalar", nenhum agente escreve até existir a confirmação humana, e step-up recente quando alguma policy da raiz o lê num `permit` de Operation `sensitive`, conferido no executor, sem step-up = 401 `insufficient_user_authentication`; o `base check` avisa nas Operations do tipo, que podem escrevê-lo); `unique(lookup)` (buscável por igualdade); `owned_by(integração)`; `payment_data`; `sequence(by: attr | parent | root)`.
- `invariants`, `constraints` (`unique`, `no_overlap`), `inherited`, `custom_fields`, `interaction: { ponta: Link -> T }`.
- `init <valor>` no atributo: valor inicial na criação, quando o input não o traz. Sem padrão escondido.
- **`permissions:`** (tudo escrito): `read`, `reference`, `create` e cada action, cada uma num grupo de permissões; viram ações Cedar `<tipo>.<permissão>` com uma regra cada. `read` implica `reference`. Por cargo valem na raiz inteira; por `grant`, só na subárvore do `from`.
- **`Money` e `Qty`**: `Money` = (inteiro em unidade mínima, moeda ISO 4217), com as casas decimais da tabela ISO; somar moedas diferentes é erro. O atributo fixa a moeda (`Money(BRL)`, conferido em compilação) ou aceita qualquer uma (`Money`, conferido em execução). `Qty` é inteiro. Valores guardados são i128 (no jsonb como string decimal, nunca número JSON); deltas `Money+`/`Qty+` vão até i64 por chamada e são estritamente > 0. A base só soma e subtrai: sem multiplicação, divisão, arredondamento ou ponto flutuante. Aritmética `checked_*`; um overflow (inalcançável na prática com deltas i64 sobre i128) vira o conflito genérico do §12 e não serve de oráculo.
- **`actions`**: deltas permitidos sobre o tipo quando o ator não tem `read` (`Money+`, `Qty+`). Se uma action **pode violar alguma invariante**, o compilador exige `read` do ator **ou** `reveals: availability(max: N)` declarado na action: quantidade máxima por chamada escrita no arquivo, e reservas feitas por quem não tem `read` expiram (prazo escrito). Assim o oráculo fica limitado a "tem/não tem até N". **Pela direção:** `+=` só pode violar invariantes que limitam por cima (`attr <= k`, `attr < k`); `-=`, as que limitam por baixo (`attr >= k`, `attr > k`); invariante de outra forma conta como violável nas duas direções. Ex.: com só `balance >= 0`, `credit` (`+=`) não exige `read`; `debit` (`-=`) exige.
- `Text` comum não é cifrado; dado pessoal precisa de `personal`. Campos personalizados de texto livre são `personal` por padrão (`personal: false` ao definir).

### 3.2 `define_link!`
```
define_link! { BookedBy: Booking -> Person, ref, cedar_attr: owner("booked_by") }
define_link! { Approver: Expense -> Person, ref, cedar_attr: role("approver") }
```
- Kinds: `parent`, `member_of`, `grant(grupo, ...)` (estruturais), `ref`. `grant` dá uma lista fechada de grupos de permissões (nunca um cargo), válida na subárvore do `from`; é sensível se algum desses grupos tem Operation `sensitive` (conferido no `catalog!`).
- **Efeito do grant:** cargos valem na raiz inteira; um grant **acrescenta** seus grupos em `from` e nos seus descendentes pela cadeia de `parent` (incluindo Object novo criado sob eles; Links `ref` não propagam). Os `forbid` da base e da raiz continuam vencendo. O executor lê os grants dos ancestrais do alvo na mesma transação, com os ancestrais travados `FOR SHARE` (um grant só muda sob trava de escrita no seu Object): revogar vale na próxima Operation. A cadeia tem no máximo `MAX_DEPTH` Objects; criar um filho mais fundo é recusado. O `explain` mostra se o grupo veio de um cargo ou de um grant, e em qual Object.
- **`parent` é imutável** depois de criado (a subárvore de um grant é a cadeia de `parent`; mover um Object mudaria em silêncio quem tem acesso a ele): o banco recusa a troca (AP005) e recusa apagar Objects (AP006: apagar e reinserir também o moveria; a exclusão definitiva virá com suas regras).
- Grant só aponta para Person ou Contact (Agent, Integration e System como `to` não compilam); para Contact, o `catalog!` recusa grant de grupo com Operation que não tenha Contact em `callers`. Grant para equipe (via `member_of`) é pendência. Um Contact com grant num Object está ligado a ele (lê e chama ali o que o grant permite).
- **"Não escalar" no grant:** quem dá `grant(g)` em X tem `g` valendo em X (por cargo, ou por grant que cubra X); tirar grant de outro segue a mesma regra; renunciar ao próprio é sempre permitido. `reshare: false` no `define_link!` impede que quem recebeu por aquele Link repasse. **Revogar não cascateia:** grants repassados por quem perdeu o seu continuam (cada grant registra quem deu, no Event).
- `requires` (o `base new` escreve `edit(from)`) vale para criar e remover; remover estrutural segue "não escalar"; renunciar ao próprio grant é sempre permitido.
- "Si mesmo" em `role(...)` é sempre o **humano** por trás do ator (o delegante, quando o ator é agente). Agente delegado por um **cargo** não tem humano por trás: nunca cria nem remove Link com `cedar_attr`; gera rascunho, e um humano do cargo confirma (na confirmação, "si mesmo" é quem confirma).
- `cedar_attr: owner(nome)` ou `role(nome)`. Estrutural. O executor confere ao criar e ao remover o Link ("si" = o humano por trás do ator); "não escalar" = quem cria tem os grupos das Operations que as policies da raiz liberam por aquele atributo.
  - `role(nome)`: nunca para si; para outro, "não escalar"; remover o próprio é sempre permitido.
  - `owner(nome)`: **um por Object** e tipo de Link (o segundo é o 409 genérico; com dois vindos de dados antigos, nada vale no Object até a limpeza). Para si, só num Object criado pela mesma Operation; qualquer outro caso (para si num Object que já existe, para outro, remover, inclusive o próprio) exige, valendo naquele Object (por cargo ou por grant num ancestral), o `group` de gestor de todo read model `owner(<esse Link>)` e os grupos que as policies da raiz liberam pelo atributo.
- Sem limite padrão em `to`; abuso tratado por rate limit (§7).

### 3.3 Campos personalizados
- `custom_field.define` (sistema) por raiz; chave pela regex fixa; tipo; `filter`; `dimension`; `personal` (padrão em texto livre). No read model, coluna `dims: Map` (nunca `personal`).

## 4. Operations (`define_operation!`)
```
define_type! { Transfer { attrs:{ amount: Money(BRL) }, interaction:{ src: Debit -> Account, dst: Credit -> Account },
  permissions:{ read: payments, reference: payments, create: payments }, ops:[make] } }
define_operation! { make on Transfer, group: payments, creates: true,
  input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
  uses: { src: input.src => read + account.debit + link(Debit),
          dst: root.Account[number == input.dst] => account.credit + link(Credit) },
  apply: |_t, input, src, dst| { src.debit(input.amount); src.link_debit(); dst.credit(input.amount); dst.link_credit() },
}
```
- Cargos são dados e tirados por `role.give`/`role.take`, oferecidas pela base: `sensitive` (pessoa com step-up), "não escalar", e só para quem tem o grupo que o app declara em `catalog! { role_admin: <grupo> }` (obrigatório; algum cargo precisa incluí-lo). Dar cargo já dado ou tirar cargo ausente é conflito. Renunciar ao próprio cargo é sempre permitido (com step-up), salvo se a raiz ficaria sem nenhum membro com `role_admin` (conflito, conferido sob o lock exclusivo de `member_of`). Grant de grupo com poder estrutural da raiz (`role_admin`, e depois policies e cargos em runtime) não compila: subárvore não se aplica a poderes da raiz.
- `group:` obrigatório e único: o grupo de permissões da Operation é a regra dela (§7). `define_role! { nome: [grupos] }` declara os cargos padrão que toda raiz recebe ao nascer; grupo inexistente é erro de compilação. Cargos criados por raiz em runtime também são compostos de grupos.
- `catalog! { types: [...], links: [...], operations: [...], roles: [...], handlers: [...] }`: lista explícita de tudo o que o app declara. Item citado e ausente da lista é erro de compilação; `define_*!` fora da lista é acusado pelo `base check`.
- **Modelo de ameaça das macros:** as regras de compilação protegem contra **erro** do autor do app, não contra o autor burlando de propósito (ele já controla o código e o banco). Uma declaração "sombra" escrita de propósito num bloco local (mesmo nome, mesmo `module_path!`) pode enganar as conferências de compilação; não engana o que roda: a autorização vem só do catálogo do `catalog!`, e o executor recusa iniciar se alguma Operation resolve um Link diferente do listado (`DECLARATIONS.check_links()`). O `base check` acusa `define_*!` fora do nível de módulo.
- **`input: { ... }`** explícito e tipado, com todo limite escrito (`Text max N`, `[Id] max N`), opcionais com `?`, e `personal` marcado (o Event da Operation guarda o input); é a fonte do schema da API.
- **`creates: true`**: `self` é novo, id UUIDv7 gerado pelo servidor; atributos iniciais vêm do input ou do `init` do tipo; invariantes conferidas no Object novo. Criar um `T` exige a regra da Operation **e** `T.create`, avaliada sobre o Object novo como será gravado (posicionado sob o pai, com atributos e Links de `cedar_attr` que a Operation cria), para policies da raiz com `access`/`cedar_attr`; `T` sem `create` declarado não compila. O modo `create` no alvo pai exige `reference` (ou `read`) nele.
- **`apply`** é fn síncrona e pura, `|self, input, alvos na ordem do uses|`; cada alvo chega como handle preso à chamada com só os métodos dos modos declarados (actions e Operations nomeadas, `link_*`/`unlink_*` dos Links declarados, leitura só com `read`, `available(n)` até N com `reveals`). O executor aplica os rascunhos, confere invariantes e grava. O `self` escreve seus atributos só por setters tipados gerados pelo `define_type!` (`set_frozen(true)`, conferidos em compilação). A regra da Operation **não** implica `read` em `self`: ler atributos de `self` exige o alvo `self => read` declarado. `check` só decide; se tentar escrever, a execução é recusada.
- `callers` padrão `Person`. Agentes só chamam Operations com `agents: allow` (qualquer transporte). `expose` padrão `http`.
- **`uses { nome: caminho => modos }`**, modos combináveis com `+`: `read`, `reference`, `<tipo>.<op_ou_action>` (escrita), `create`, `link(L)` e `unlink(L)` (cria ou remove o Link `L` até o alvo, que precisa também de `reference` ou `read`, conferido em compilação; o `apply` só cria e remove Links declarados assim, e a macro usa o kind, os `requires`, o "não escalar" e o `sensitive` de `L`).
  - `read` sempre trava (`FOR KEY SHARE`/`FOR SHARE`, em ordem canônica): não há modo sem trava nem write skew.
  - **Escrita em alvo que não é `self`:** sempre por nome. Com `read`, o modo pode ser uma `action` do tipo ou uma **Operation** daquele tipo (ex.: `read + order.close`), que executa a lógica dela (check, apply, invariantes) sobre o alvo, autorizada como se o ator a chamasse. Sem `read`, só `actions`. Nunca há escrita livre em outro Object.
  - **A interação mora no Link:** o compilador só aceita escrita em outro alvo se a Operation for de um tipo de interação ou de Link, ou se o caminho seguir um Link do próprio tipo da Operation até o tipo escrito: existente (`self.links(L)` ou `self.links(L).to`) ou criado na mesma Operation (`link(L)` no alvo). Um tipo de interação escreve só nas pontas declaradas em `interaction:`. Escrever através de uma Operation `sensitive` torna a de fora `sensitive` (a Operation precisa declará-lo). Uma Operation de Object comum não escreve em outro Object.
  - **Operation aninhada:** grafo acíclico e profundidade máxima escrita (padrão 2); `sensitive`, `agents: allow`, step-up, confirmação e `triggers` são transitivos (a de fora herda os da de dentro); travas de toda a árvore em ordem canônica; escritas aninhadas contam no limite de 500; o `explain` mostra o efeito em linha.
- **`sensitive`** é declarado na Operation (`sensitive: true`) e é obrigatório (o compilador marca e exige a declaração) para: dar ou tirar `grant`/`member_of` com Operation sensível, `cedar_attr` ou `access` **apontando para outro principal quando isso libera Operation sensível** (atribuir aprovador ou responsável comum segue só "não escalar", rate limit e auditoria; quando uma policy muda e uma atribuição existente passa a liberar Operation sensível, o `base check` sinaliza e a atribuição fica suspensa até reconfirmação com step-up), `payment_data`, policies, cargos, exportação (Operation marcada `export` acima do teto escrito), exclusão definitiva, identidade. **Não é sensitive:** criar com pai e `cedar_attr: owner(...)` apontando para si mesmo (continuam estruturais para auditoria e epoch). Efeitos de `sensitive`: step-up humano, proibido para agentes e integrações, proibido em importação e em handler `system`.
- **Caminhos:** origem `self | parent | link | from | to | input.x | actor`, mais:
  - `root.T[attr == input.x]` (atributo `unique(lookup)`; se `personal`, exige `read` do atributo);
  - `input.xs[] in root.T max N` (lista de ids) ou `input.items[].product in root.T max N` (lista de objetos com um campo id, ex.: itens com quantidade), cada id alcançável e com o modo pedido.
  - Até 3 passos: `parent | children(T) | links(L) | .to | .from`. Estourar teto = erro.
  - Contam no limite de 500: cada Object ou Link escrito.
- Numeração: `n.allocate()`, `n.void(numero)`, `n.void(faixa)` no `apply`.
- **Autores de cada valor escrito (0.3):** cada atributo guarda origem (`direct`, `by_agent`, `system`, `imported`), autores (até `MAX_AUTHORS`, 16; acima, `many`) e quem escreveu. O setter aceita três formas, e o tipo diz qual: `input.x` (`Input<T>`, o campo do input: os autores são o principal que chama; num `op!` de handler, quem age e os autores de tudo o que o `do` leu); um valor lido com seus autores (`view().with_authors().x()`, `Authored<T>`: os dele, mesmo depois de `clone`); qualquer outro `T` (literal, `format!`, conta, `to_string` de um `Authored`) é **derivado**: a união de quem chama com os autores de todos os atributos de todo Object que a Operation leu. Um derivado nunca sai mais limpo do que o que se leu. Uma `action` soma os autores do valor antigo aos do novo; o `init` de um atributo é derivado; a Operation aninhada grava derivados. Link criado leva os autores do input. Isto vale também para um literal (um enum de status): é mais restritivo que o §4.1 ("enums não carregam autoria"), que segue valendo só para a autoridade do agente (R1). `Authored<T>` não se constrói fora da base (sem `From`).
- **Leitura mostra proveniência sem ids:** ao lado de `attrs`, `provenance` traz, para cada atributo que não foi escrito só por quem o escreveu (`origin` diferente de `direct`, ou autores diferentes de quem gravou), `{"origin", "authors": "<n>"|"many"}`: a origem e a **contagem**, nunca quem. Atributo sem proveniência conhecida (anterior à 0.3 e sem backfill) lê como `many`.
- Criação: `self` é o novo Object; o pai vem de `uses` com `create`.

### 4.1 Agentes
- Agente nunca inicia importação.
- Agentes **nunca** executam `sensitive`.
- **Confirmação humana** quando o ator é agente e a Operation (ou sua cadeia de `triggers`, incluindo aninhadas) tem `deliver`/`call` externo ou é estrutural. Demais escritas ficam `by_agent` (visível na UI) e chegam `Tainted` a quem as ler.
- **`define_agent!`** (agente executado pela base): declara `owner: <cargo>` (a autoridade usada é a do cargo; qualquer membro confirma), `ops: [...]` (teto exato de Operations), o modelo (`processor: llm`) e o rate limit. Começa cada execução **vazio**: todo dado entra por releitura com o token da execução (inclusive o payload do Event que o disparou); chamadas ao provedor de LLM são sem estado entre execuções.
- **Duas etiquetas por execução de agente** (a base acompanha; o dev não escreve nada):
  - **Leitores** (sigilo): o conjunto de quem pode ler **tudo** o que a execução leu. Todo efeito precisa ter audiência contida nesse conjunto: quem vai ler o comentário escrito, os destinatários do `deliver`, o provedor do `call`. Se não couber, o efeito vira rascunho.
  - **Autores** (integridade): os autores de todo conteúdo lido (o que voltou ao contexto do modelo, inclusive o payload do gatilho). Todo efeito precisa ser permitido a agente ∩ dono ∩ cada autor. Conteúdo de integração tem como autor o `Contact` ligado ou o principal mínimo `External`.
  - A **leitura** da execução é agente ∩ dono: o agente lê o que precisa (vários tickets, base de conhecimento).
- **Duas regras que garantem utilidade:**
  - **Rascunho** (`draft`): escrever num espaço que só o dono lê é sempre permitido; o rascunho carrega as etiquetas, e um humano o aplica (a aplicação mostra o conteúdo inteiro). É assim que o agente resume 50 tickets.
  - **Responder ao próprio autor:** um autor `Contact` autoriza `deliver` **para ele mesmo**, desde que a etiqueta de leitores o inclua (o agente só usou o que esse cliente pode ler). É assim que o agente responde o cliente sem confirmação e sem vazar nada.
- Toda confirmação humana mostra o **conteúdo inteiro** do efeito, os destinatários reais e as etiquetas.
- **Precisões:**
  - A etiqueta de leitores cobre **todo** valor que voltou ao contexto, de qualquer tipo (inclusive números, ids, retornos e erros de Operations chamadas); como vale para a execução inteira, cobre também fluxos implícitos.
  - A etiqueta de leitores fica guardada por célula (como a de autores). Ao dar um grant que amplia a audiência de algo escrito por agente, a base mostra e exige confirmação.
  - Efeito negado por qualquer etiqueta vira rascunho (nunca falha silenciosa). Antes de todo efeito, a base confere os epochs das fontes lidas.
  - "Espaço só do dono" = só quem lê tudo o que o cargo leu (interseção dos membros). Aplicar um rascunho roda com a autoridade de quem aplica e mantém os autores.
  - Provedor `processor: llm` registrado como subprocessador da raiz é **transparente** (não entra na audiência). Em handlers, a saída do LLM herda a etiqueta de leitores do que foi enviado (`sends`), e escrita/`deliver` conferem essa etiqueta.
  - Atributo `audience: contacts` marca conteúdo legível por qualquer Contact da raiz (ex.: artigos da base de conhecimento), para que respostas que o usem caibam na etiqueta.
  - **Triagem:** uma etapa isolada (`classify`) recebe o texto e só devolve um enum tipado declarado; o efeito seguinte (prioridade, fila) fica limitado aos valores desse enum e não herda os autores do texto. Residual de escolha entre valores do enum documentado.
- **"Conteúdo" é texto livre e Blob.** Enums, números, datas e ids não carregam autoria (não reduzem a autoridade), mas ids escolhidos pelo modelo continuam sujeitos à autorização dos efeitos.
- A autoridade reduzida **propaga**: tudo o que a execução disparar (Events, handlers `as: causer`, outro agente) usa o retrato reduzido, nunca o humano por trás.
- Nas chamadas do `define_agent!`, a interseção substitui o `.trust`: o alvo escolhido pelo modelo ainda precisa ser autorizado por ela e estar no teto `ops`.
- **`deliver` sem confirmação** (`agent_confirm: off("motivo")`) só existe para **agentes executados pela própria base** (`define_agent!`), nunca para agentes externos via MCP (para esses, `deliver` sempre pede confirmação). É o caso particular da regra de leitores acima: a base já emite o token de leitura como a interseção com cada destinatário, para que o efeito caiba. O destinatário vem de Link estrutural ou escrito por humano que não o agente, e não foi criado na cadeia. O token é preso ao conjunto exato de destinatários. Antes de entregar, a base confere os epochs dos objetos lidos e dos destinatários; se algum mudou, aborta. Rate limit escrito no arquivo.
- `call` a provedor de LLM declarado `processor: llm` (subprocessador): conta conferida como nas integrações, `sends` tipado; não pede confirmação; o retorno é `Tainted`.
- Escrita confirmada por humano continua com proveniência `by_agent` (a confirmação autoriza o efeito, não torna o conteúdo confiável).
- **Confirmação:** pelo humano delegante (em handler system: o dono declarado do handler), na UI do app, TTL 24 h, presa ao hash da Operation e às versões dos alvos; mostra endereços reais e proveniência; ao confirmar, reexecuta e reautoriza; cancelada na revogação; sem aprovação em lote; rate limit.

## 5. Handlers (`define_handler!`)
```
define_handler! { escalate_sla, on: Approval.created, after: 2 business_days(br), as: system(owner: gestor, ops: [approval.escalate]),
  uses: { a: self => read },
  do: |_ev, a| { guard!(a.view().state().as_deref() == Some("pending"))?; op!(approval.escalate, a) } }
```
- Nome obrigatório (é o que `triggers` cita). `on`: Event ou `Tick(cron)`. `after`: duração ou `business_days(calendário)`. O disparo relê e reautoriza.
- **`after`** (0.3): duração (`30m`; `s`, `m`, `h`, `d`; de 1 s a `MAX_AFTER`, 365 dias) ou `N business_days(<calendário>)` (1 a `MAX_BUSINESS_DAYS`, 200): a linha do outbox vence N dias úteis depois, na mesma hora local do fuso do calendário. Vencimento calculado na gravação; além de `MAX_AFTER_DAYS` (365, derivado de `MAX_AFTER`) dias corridos a linha nasce `dead` (`after_too_far`, não volta). Toda linha da fila conta em `MAX_PENDING_PER_ROOT`. A linha de `after` ainda não vencida fica fora da fila, em `waiting` (até `MAX_WAITING_PER_ROOT`, 100 000, por raiz; a Operation que passaria disso é recusada inteira com 429 `too_many_waiting`); vencida, entra na fila na transação do arrendamento, só se a fila tem vaga (contadores travados), e senão espera: a fila nunca passa de `MAX_PENDING_PER_ROOT`.
- **`define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }`**: todos os campos escritos; o arquivo (lido por `include_str!`, uma data `AAAA-MM-DD` por linha, crescente, até `MAX_HOLIDAYS`) é a verdade inteira: feriado fora dele é dia útil (`base explain <calendário>` mostra o último). Fuso conferido na forma ao compilar e contra o Postgres quando o worker começa; o `Executor` recusa partir com calendário escrito à mão que o `define_calendar!` recusaria, ou com handler que usa calendário que não é exatamente o listado. Fuso desconhecido no meio de um cálculo (`create_root`, `after`) é erro que nomeia calendário e fuso. Horário de verão: hora que não existe anda para frente; hora repetida é a segunda. Listado no `catalog!` em `calendars`.
- **`Tick("<cron>"[, tz: <calendário>])`** (0.3): cron de cinco campos (minuto, hora, dia do mês, mês, dia da semana 0–6 com domingo 0; `*`, `a`, `a-b`, `*/passo`, `a-b/passo`, listas; só números; `a/passo` não), em UTC ou no fuso do calendário. Não compila: seis campos (segundos, abaixo de `MIN_TICK` = 1 min), dia do mês e da semana restritos juntos, cron que nunca dispara. Um `Tick` só age como `system`, não tem `self` (sem `uses`), nem causer, nem `after`. Uma linha por (raiz, handler) em `aprumo.schedules(spec, next_at)`, com a identidade do `Tick` (`spec`: SHA-256 do cron e do fuso). O `create_root` semeia e escreve a linha da raiz no índice do worker; nas raízes que já têm essa linha, o worker alinha as agendas na primeira visita de um processo que começou depois do último que as alinhou (`work_index.ticks_since`; a rodada também acha essas raízes): `Tick` novo ganha agenda, `Tick` de cron ou fuso mudado é recalculado a partir de agora (inclusive o que estava parado em `infinity`). Raiz de antes da 0.3 sem linha no índice (nunca acordou handler) é invisível ao worker: `Executor::schedule` uma vez por raiz. Processo que começou antes (binário antigo num deploy em andamento) não reescreve nem dispara agenda de identidade diferente da sua, e diz isso a cada visita (`Report::skipped_ticks`) e na leitura `worker::skipped_ticks(client, executor, raiz)`, que o operador consulta como o `lag` (o `run` não para por isso); no índice, a agenda pulada nunca vem antes de `SKIPPED_TICK_BACKOFF` (10 min) a partir de agora, então a raiz ainda é achada, mas no fim da rodada, sem passar na frente de linha vencida de outra raiz (D4): o que começou por último vence, e dois binários nunca se reescrevem sem fim. Um processo antigo que reinicia no meio do deploy vence e, quando sai, os novos não realinham sozinhos: o deploy que muda um `Tick` reinicia os processos novos depois que o último antigo saiu. Início de processo adiantado mais que `MAX_CLOCK_AHEAD` (60 s) do relógio do banco não alinha nada (o `worker::run` recusa partir: `ClockAhead`), e um `ticks_since` adiantado assim não segura ninguém. O worker grava a linha do outbox do disparo e avança `next_at` para o primeiro disparo depois de agora na mesma transação: disparos perdidos viram **um**. Um disparo por (handler, instante) no outbox; teto de pendentes vale (o disparo espera). `base explain` mostra o próximo disparo de um `Tick` em UTC; num fuso, só diz que é na hora local daquele fuso, sem o instante (o CLI não tem os dados de fuso).
- **Tipos de Event** (sensíveis a maiúsculas): `<tipo>.<op>` (a Operation rodou; `self` é o Object dela), `<Tipo>.created`, `<Tipo>.<mudança>` (uma só action ou Operation aninhada), `<Tipo>.updated` (as demais), `<Link>.created`/`<Link>.removed` (`self` é a ponta `from`). Nunca `aprumo.*` (são da base). Tipo que nenhuma Operation listada gera é erro de compilação, com o mais próximo sugerido.
- **`triggers: [...]`** na Operation: exatamente os handlers listados cujo `on` ela pode gerar (aproximação por cima: o próprio Event, `created`/`updated` de `self`, cada escrita nomeada e seu `updated`, cada `link`/`unlink`, e o que as Operations aninhadas geram). Faltando ou sobrando, o `catalog!` diz a lista a colar; `base fix` reescreve só essas listas lendo só o fonte (o app não precisa compilar). Omitido vale `[]`.
- **`uses`** do handler: `self` e `self.links(L).to` por Link estrutural (`parent`, `member_of`, `grant`, `cedar_attr`), só `read`/`reference`; o handler nunca escreve, só as Operations que chama.
- **`do`** (0.3) só aceita `guard!(cond)?` (falso: a execução termina sem efeito, `skipped`, não é erro) e `op!(<tipo>.<op>, alvo[, input])` seguido de `?` ou fechando o bloco (o tipo do alvo é o da Operation, conferido em compilação; o alvo é um handle da execução, com marca própria, e um `Id` no input só vem de `.id()` de um alvo); outra macro não compila, para todo `op!` ser visto. `system` exige ainda que `owner` tenha o grupo de cada Operation de `ops`. Ciclo de handlers (um `op!` que leva de volta a uma Operation que acorda o handler) é erro de compilação com o caminho.
- `as: causer` (retrato ∩ estado atual; nunca step-up) ou `system(owner: <cargo>, ops: [<operations>])`: `owner` é o cargo humano responsável (qualquer membro do cargo confirma; a leitura usada nas interseções é a de quem confirma, ou a do cargo quando não há confirmação); `ops` é o teto, a lista exata de Operations que o handler chama (cada uma chamada por algum `op!`; nenhuma `sensitive`, nenhuma estrutural, que cria ou remove Link estrutural ou escreve Object com atributo `access`; todas com `System` em `callers`); `owner` é cargo listado. `causer` não chama Operation `sensitive`.
- `do`: `op!(...)` (0.3), `deliver(caminho)` (0.3, interno; e-mail na 0.8), `call(...)` (0.8). Em cada release, só as macros dela compilam no `do`; outra não compila.
- **Proveniência (inferida pela base, por autor):** um valor é confiável se foi escrito pelo próprio causer, por system **a partir de fontes confiáveis**, ou é Link estrutural/atributo `access`/`cedar_attr`. **Toda escrita** (de system, de pessoa, de agente) carrega o **conjunto de autores** das fontes de onde o valor veio: copiar, citar ou encaminhar texto de um cliente pela UI mantém o cliente como autor. Só o texto que o humano digitou no próprio input é dele. Saída de LLM e escritas `by_agent` (confirmadas ou não) têm como autores a união dos autores lidos na execução mais o agente. Read models carregam autores por célula de texto. Linhas importadas ficam marcadas "importado de Blob" (não confiáveis); para usá-las como destinatário de `deliver`, a importação declara `contacts: confirmed_by_importer`, e o primeiro envio a cada destinatário importado exige opt-in dele (link de confirmação). Validação por tipo **não** torna um valor confiável.
- Valor não confiável chega como `Tainted<T>`: pode ser comparado em `guard`/`check` e usado como input comum; usá-lo como **alvo, destinatário ou chave de busca** exige `.trust("motivo")` (listado pelo `base check`, sob CODEOWNERS).
- **`Tainted` em 0.3 (estático):** `self` e os alvos por Link estrutural chegam limpos; os alvos por Link `ref` chegam `Tainted` (com `view()` para ler, sem `.id()`). `x.if_authored_by_causer()?` (o Link foi escrito só pelo causer, pessoa ou base) e `x.if_trusted()?` (`causer`: o mesmo; `system`: todos os autores do Link são o `System` da raiz ou pessoas que têm hoje o cargo `owner`) devolvem o handle limpo, ou terminam a execução como `skipped` (`untrusted`), como um `guard!`. Link estrutural escrito por agente, importado ou sem proveniência conhecida: a execução fica `skipped` (`untrusted`) antes do `do`. Campo de input de `op!` que **acha** um alvo (`input.x`, `root.T[attr == input.x]`, `input.xs[] in ...`) só aceita valor limpo (id de handle limpo) ou `.trust("motivo")`, nunca literal; os outros campos aceitam valor comum. `.trust` só vale no argumento inteiro de um `op!` (alvo ou valor de campo), com motivo literal não vazio. O worker confere de novo que todo alvo e id de input de cada `Call` vieram de handle limpo ou confiado (`dead`, `call_untrusted`). Cada `.trust` precisa da sua entrada em `trust.lock` (`base check --trust-lock`; chave: handler, `op!`, argumento, ordem e hash da expressão, mais o motivo), arquivo sob CODEOWNERS.
- `suppressible` marca handlers que a importação pode suprimir.
- **Execução (0.3):** a Operation grava, na mesma transação, uma linha do outbox por (Event, handler) cujo `on` casa, com `depth` = do pai + 1 e, para `causer`, o retrato da autoridade (grupos, delegação, ids dos grants). Nasce `dead` (com Event `aprumo.handler.dead`) acima de `MAX_HANDLER_DEPTH` (8), com causer `System` (um `causer` acordado pela base; o `catalog!` recusa o `system` que chama Operation que acorda `causer`) ou retrato acima de `MAX_SNAPSHOT_GRANTS`. Acima de `MAX_PENDING_PER_ROOT` linhas pendentes na fila da raiz, a Operation inteira é recusada (429 fixo, `too_many_pending`); toda linha da fila conta (a de `after` entra na fila no arrendamento, só com vaga); acima de `MAX_WAITING_PER_ROOT` linhas de `after` fora da fila, também recusa (429 fixo, `too_many_waiting`). O worker (biblioteca, `aprumo_postgres::worker`) arrenda uma linha por commit (`SKIP LOCKED`, tentativa +1, espera `RETRY_BASE·2^(n−1)`, `dead` em `MAX_ATTEMPTS`) e a executa numa transação: relê o `uses` com a autoridade de agora (`causer`: retrato ∩ hoje, delegação mudada = `dead`; `system`: os grupos do `owner`, como o principal `System` da raiz); alvo inexistente ou ilegível = `skipped`; o `do` roda numa thread com `DO_TIME_LIMIT` (estouro ou pânico = `dead`); cada `Call` é reconferida contra a declaração (índice, Operation, `ops`, não `sensitive`, não estrutural para `system`, não `creates`, alvo e ids de entrada lidos pelo handler); até `MAX_EFFECTS_PER_RUN`; tudo ou nada. Falha transitória (40001, 40P01, 57014, 25P04) devolve a linha; outra é `dead`. `aprumo.handler.retry` (pessoa de `role_admin`, step-up) devolve uma linha `dead` a `pending` por chamada; a que nasceu morta não volta; `dead_handler_rows` (mesmo portão) lista as `MAX_DEAD_ROWS` mortas mais novas. A Operation que um handler roda é autorizada com `context.via == "handler"` e o Event dela leva os campos `aprumo.handler` (o nome) e `aprumo.cause` (o `seq` do Event que acordou a linha). Alvo só referenciado chega ao `do` sem atributos. Com `MAX_STUCK_RUNS` execuções presas o worker para sem arrendar nada (`TooManyStuck`); linha de handler desconhecido (deploy em andamento) volta. Até `MAX_CALLS_PER_RUN` `op!` por execução. A linha de um `Tick` leva `tick_at` (o instante do disparo) no lugar do Event, age como o `System` da raiz e a chave de idempotência dos seus efeitos usa esse instante (RV-4); linha de Event para handler `Tick` (ou o contrário) morre `malformed_row`, e um `HandlerRun` de `Tick` com causer ou alvos morre `tick_causer`/`tick_targets`.

### 5.1 `deliver`
- Payload filtrado pela leitura de cada destinatário; refs por `reference`. Links: GET mostra página; ação é POST com token de uso único.
- Respostas por e-mail: token preso ao destinatário e à thread, com TTL; `From` igual ao endereço verificado com **DKIM alinhado (pass)**.

### 5.2 `call`
- `sends` explícito; `idempotency_key` determinística; `on_response: op`, `on_reject: op`, `on_unknown: reconcile | manual`.
- O schema da integração marca os campos **afirmados pelo provedor** (status, valor, ids): só esses são confiáveis; campos de terceiros (nome do pagador, mensagem) chegam `Tainted`.

### 5.3 `payment_data` e `Contact`
- Troca pendente com confirmação pelo endereço antigo ou carência de 48 h; POST com token; uma troca por vez.

## 6. Importação
- `define_import!` gera um Run em lotes (padrão 200), reautorizando por lote, idempotência por linha, retomada, relatório de linhas rejeitadas (erros seguindo §12). Cota própria de escrita; **`deliver`/`call` disparados contam na cota de interação da pessoa**.
- Proibida para Operations sensitive, estruturais ou com `payment_data`; só Blob liberado pelo antivírus; `suppress` só alcança `suppressible`.

## 7. Autorização (Cedar)
- Uma regra por Operation via grupos de permissões; sem regra não roda. `read` implica `reference`.
- Cargos: cada raiz nasce com um Object `aprumo.Role` (id estável) por cargo padrão; quem tem o cargo é ligado por `aprumo.MemberOf: Role -> Principal` (os principais são, por ora, Objects `aprumo.Principal` só com o id). O executor lê os cargos na mesma transação; dar ou tirar cargo é estrutural (Event, "não escalar", `sensitive`).
- `sensitive` exige step-up humano recente (janela escrita); sem ele, nega.
- Base como `forbid`: agentes fora de `agents: allow`; agentes/integrações sem sensitive; `Contact` só entrega e só lê o que foi ligado a ele (Links/grants para o Contact), que é também o filtro de `deliver`; actions secundárias não chamáveis; nada entre raízes.
- Todo pedido tem `context.via`: `"handler"` quando o worker roda a Operation de um handler, `"direct"` em qualquer outro caso; nenhuma Operation declara um `context` com esse nome.
- Policies da raiz: só atributos `access`/`cedar_attr` e `context`; sem `action` irrestrita; sem o próprio recurso de nenhum lado de um `in` (os Objects não têm pais nem filhos no Cedar; uma subárvore se alcança por grants); editar é sensitive.
- Delegação: `allow(agente) ∧ allow(pessoa) ∧ ação ∈ escopos do consentimento`.
- Step-up só interativo do humano.
- Não escalar: cargo, grant, template, grupo, conexão, `cedar_attr`, escrita em `access`.
- Rate limit agregado por pessoa (agentes e tokens somados) e por raiz; violação de `unique` em `personal` também entra no rate limit e na auditoria.
- Revogar um principal: Events estruturais e mudanças em `access` (causer de origem), conexões, handlers agendados, escritas dele consumidas por `trust`; desfazer; revoga os Agents.
- Uma revogação concorrente com uma transação já em voo (≤ 5 s) é tratada como posterior a ela (documentado).

## 8. Atores (`define_actor!`)
- Padrões: `Person`, `Strict`, `Single`, `on_behalf_of: Never`.
- Oidc multi-issuer (raízes por issuer; `Jit` com domínio/tenant verificado; identidade (raiz, iss, sub)); SCIM com `externalId = sub` e `hd`/`tid` conferidos; só grupos `scim_managed`.
- Integrações: conexão com prova de controle, `unique(provedor, conta)`, reverificação com período escrito no arquivo (`reverify: 30d`); `route: evento -> op`, `target: external_id(campo)` (o campo precisa ser `owned_by` daquela integração); webhook como notificação + busca do estado. A base traz schemas curados dos provedores comuns marcando os campos afirmados pelo provedor.

## 9. Dados pessoais
- `Personal<T>` cifrado com a DEK do dono do dado (Link `of:` só estrutural; reapontar recifra e gera Event).
- Blind index para `unique`/`filter(exact)`/`lookup` em `personal`; **nunca dentro de Events**.
- Shredding: destrói **todas as gerações** de DEK do titular, apaga blind index, read models, Blobs, outbox, valores e sais redigíveis dos Events; feed emite `subject.shredded`; provedores avisados. `retain(legal)` adia até o fim do prazo. Cada redação consta da lista assinada **antes** de executar.
- `rekey(subject)` (sistema): nova DEK para o estado atual **e recifra o histórico** (os valores ficam na tabela redigível, então a cadeia não muda).
- Reapontar `personal(of: link)`: o histórico anterior continua do dono antigo (documentado).
- `personal` com `filter(exact)` de baixa cardinalidade (gênero, faixa etária) exige `low_cardinality: accepted` explícito, porque o índice revela a distribuição.

## 10. Leitura entre tipos, feed, tempo real
- Read models (`define_read_model!`), servidos em `GET /r/<raiz>/views/<nome>`, com o escopo escrito em `scope:` e todas as chaves obrigatórias (`scope`, `group`, `order: id_asc | id_desc`, `callers`, `agents: allow | never`, `fields`, `filters`, `max_page`, `max_scan`, com tetos nomeados). Escopos: `read` (cada linha exige `<tipo>.read`), `owner(<Link>)` (abaixo) e `aggregate` (k ≥ 5 titulares distintos, supressão; mudança de dimensão só vale no agregado depois de carência, padrão 30 dias, escrita no arquivo).
  - Chamar exige a action `<read_model>.view`, num **grupo de views**: vários read models podem dividi-lo, mas nenhuma Operation, permissão de tipo ou `role_admin` fica nele. Sem chance de `view` em lugar nenhum: 403 antes de olhar qualquer Object, igual para quaisquer filtros e cursor (ordem view → parâmetros → cursor). Com `view` e nenhuma linha legível: 200 com lista vazia.
  - Cada linha é decidida no Cedar (`<read_model>.view` e o escopo); o pré-filtro em SQL só pode incluir mais, nunca excluir o que o Cedar permitiria. Um `view` vindo de `grant` lista só a subárvore do grant.
  - Páginas na ordem declarada, sem contagem total, com cursor opaco cifrado com AEAD (XChaCha20-Poly1305, chave em `HttpSettings`, domínio `aprumo/cursor/v1`, amarrado à raiz, a quem chama e por quem age, ao read model, à ordem e aos filtros; expira em 15 min; chave atual e anterior para rotação). `max_page` e `max_scan` limitam cada página; o resíduo sobre linhas ocultas (um `next` quando o teto de varredura parou a página) é documentado e limitado por `max_scan`. Os filtros valem depois da decisão de cada linha e não reduzem a varredura, então esse resíduo não depende deles.
  - A resposta é `{"rows": [...], "next": <cursor> | null}`; linhas e página podem ganhar chaves (`provenance` reservada).
  - Rotas novas ficam sob `/r/<raiz>/` com prefixos em `RESERVED_PREFIXES` (`grants`, `views`), que nenhum tipo pode usar.
  - **`scope: owner(<Link>)`** com `own_group` (o Link é `cedar_attr: owner(...)` do tipo listado para `Person`; `own_group` ≠ `group`, ambos grupos de views; o tipo não precisa de `read`). Duas actions: `<rm>.view_own` (grupo `own_group`; a base proíbe em linha de que o principal não é o dono) e `<rm>.view` (grupo `group`, o gestor: cargo = raiz inteira, grant = subárvore). Uma linha aparece se uma das duas permitir e nenhum `forbid` negar: os da base, os das duas actions e os de `<tipo>.read`. Os `permit` de `<tipo>.read` não mostram linha. Policy da raiz não faz `permit` em nenhuma das duas, e a que nomeia uma nomeia as duas (recusado em `root_policies`). Todo filtro de uma lista `owner` está entre os `fields` (a linha aparece sem `read`). Para agente de pessoa, a pessoa é o dono e os grupos precisam estar delegados; agente de cargo (sem pessoa) recebe 403. O pré-filtro é: as linhas com o Link para a pessoa, as subárvores dos grants de `group`, o tipo inteiro com cargo de `group`. Do detalhe: a lista não dá `<tipo>.read`; a receita é uma policy da raiz `permit(... "<tipo>.read" ...) when { resource.<attr> == principal }` (`examples/sales`).
  - **`scope: aggregate(...)`** (titular `subject`: o Link `cedar_attr: owner` do tipo; `scope_type`: tipo ancestral, uma vez na cadeia, de onde saem todos os grants do `group`; `dims` Text/Bool/Int ou `created(day|month|year)`; `combos` declarados; `measures` `count` e `sum` de Money de moeda fixa, Qty ou Int; `k ≥ 5`; `dominance` 50..100 ou `accepted`; os `aggregate` de um tipo usam os mesmos `subject`, `k`, `grace` e `dominance`; `grace` 1d..365d; `differencing: accepted` com mais de um combo entre os `aggregate` do tipo; `max_groups`, `max_rows`; `order: dims`; `callers: [Person]`). Por cargo de `group`: um escopo, a raiz; sem cargo: um bloco por grant de `group` (subárvores disjuntas, nunca a união). O `view` é avaliado no Cedar uma vez por escopo, numa entidade sintética do tipo (os atributos `access` no `init`); policy da raiz não faz `permit` nele nem `forbid` com condição sobre o recurso. Linha que um `forbid` da raiz em `<tipo>.read` nega, agora ou com os valores de `grace` atrás, fica fora (Cedar linha a linha; linhas que o Cedar vê iguais, mesmos atributos `access` e Links `cedar_attr`, dividem uma avaliação, salvo `forbid` que nomeie um Object do tipo ou linha que mudou na carência o que um `forbid` lê; mais de `MAX_AGG_FORBID_EVALUATIONS` avaliações: 422). Um grupo some com menos de `k` titulares distintos sem contar quem chama (nem a pessoa por trás do agente), ou com um titular acima de `dominance`% da contagem ou de uma soma (por soma de valores absolutos), também sem contar as linhas de quem chama. Linha sem titular efetivo (nenhum, ou dois de dados antigos) fica fora; titular removido dentro da carência sem um novo conta para o antigo até ela passar. Mudança de dimensão, de valor somado, de titular, de atributo `access` ou de Link `cedar_attr` numa linha que já existia só vale depois de `grace` (registrada em `aprumo.dimension_changes`, na mesma transação, datada pelo banco); linha nova vale na hora, salvo criada em nome de outro (o titular não é quem cria): essa espera a carência fora dos grupos. Linha selada na carência (que um `forbid` nega agora e não negava `grace` atrás) nunca conta, e o escopo inteiro dela não responde grupo nenhum, em todo combo, até a carência passar (D-0040). Mais de `MAX_AGG_LINK_CHANGES` mudanças de Link `cedar_attr` na carência a desfazer numa consulta: 422. Mover o titular de outro exige também o `group` do agregado ("não escalar"). Somas exatas em 128 bits; valor somado ilegível é erro, nunca zero. Truncamento depois da supressão (`truncated`); mais de `max_rows` linhas num escopo, mais de `MAX_AGG_SCOPES_PER_QUERY` escopos, mais de `MAX_AGG_ROWS_CEILING` linhas ou de `MAX_AGG_FORBID_EVALUATIONS` avaliações somadas na consulta, ou soma visível além de 128 bits: 422 fixo; mais de `MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR` consultas na hora cheia, pessoa e agentes juntos: 429 fixo. Cada consulta aceita grava um Event `aprumo.aggregate.queried` (o que foi pedido, nunca a resposta; a 422 também, e só a primeira 429 da hora); 403 e 400 não gravam; a resposta sai depois do commit. Resíduos documentados na macro: subtração entre combos, linhas novas no tempo, o teto de tamanho como sinal, a carência que adia sem apagar, o escopo vazio por selagem como sinal (e quem sela pode mantê-lo oculto), o que não é registrado (policy da raiz editada, cargos e agente de quem pergunta) valendo na hora, e não fazer polling.
- Feed por raiz/canal, filtrado na entrega.
- Efêmeros: `POST /r/<raiz>/ephemeral/<tipo>`, autorizados pela action `<tipo>.emit` sobre o recurso; payload enum/booleano/número/ref (o emissor precisa de `reference` sobre cada ref); fora da cadeia; não são gatilho; rate limit.
- `aggregate`: só combinações de dimensões declaradas no arquivo; consultas auditadas; residual de diferenciação entre consultas e no tempo documentado (ruído opcional).

## 11. Offline e idempotência
- `Idempotency-Key` única (no create offline, o UUIDv7); escopo (raiz, ator, Operation, hash do corpo); resposta guardada só com ids/status; lote offline: create que falhou derruba as escritas que o referenciam.
- Obrigatória (até 255 caracteres imprimíveis); registrada na mesma transação da Operation; concorrente com a mesma chave espera e devolve a mesma resposta; só sucessos são guardados; corpo ou `self` diferente com a mesma chave = erro genérico; a chave é do ator e de quem ele representa; janela escrita (24h); limpeza por papel próprio do banco.
- Chaves que começam com `aprumo/` são da base (as de um handler: `aprumo/handler/v1:` + SHA-256 de raiz, Event, handler, índice do `op!`, iteração e alvo; corpo com domínio `aprumo/handler-input/v1`): o chamador que as usa recebe 400. Duram `OUTBOX_RETENTION` (30 dias), o mesmo que as linhas terminadas do outbox.
- A resposta guardada **nunca** contém atributos: só status e ids (o seq do Event, o id criado). Autenticação válida é exigida antes de olhar a chave; quem perdeu o acesso e repete a chave recebe só o que já tinha recebido.

## 12. Erros
- Principal ilegível → 404. Falha originada em alvo sem `read` → conflito genérico (tamanho/headers idênticos), salvo `reveals` declarado; rate limit por pessoa; auditoria. Bits residuais documentados.
- A recusa antes do Cedar (403) só acontece quando nem cargo, nem grant, nem alguma policy da raiz (que sempre nomeia suas actions) pode liberar a Operation.
- **O status só depende do que quem chama já sabe:** recusa ou ausência do `self` = 404 (idênticos); falha em alvo = 409 genérico (inexistente, sem `read`, criação sob pai inacessível); 403 só quando a recusa não depende de Object (fora de `callers`, grupo da Operation em lugar nenhum, criação sem pai recusada, "não escalar"); 422 com o atributo só se quem chama tem `read` no Object da invariante; step-up = 401 com `WWW-Authenticate: Bearer error="insufficient_user_authentication"` (RFC 9470). Um caminho de `uses` lê o que atravessa: seguir `links(L)`, `children(T)` ou `parent` a partir de um Object (fora o `self`) exige `read` nele, em cada passo, conferido no executor (para agente, dentro da delegação); sem `read`, 409 idêntico ao de inexistente. O `base explain` mostra cada travessia e o `read` que ela exige.

## 12.1 Identidades e delegação
- Quem chama carrega a raiz em que entrou (`Caller.root`); toda entrada do executor confere que é a raiz em que age (senão 403, antes de qualquer leitura).
- Identidade = `(iss, sub)` ligado a um principal na tabela da raiz (única na raiz); o tipo do principal vem da tabela, nunca de claim. `identity.add`/`identity.remove` da base: `sensitive`, só `role_admin`, com Event; a primeira identidade nasce com a raiz. Sem identidade ligada = não autenticado (sem JIT). Remover a única identidade do último admin é recusado. Identidade deixa quem a tem agir como o principal, então o risco é personificação, não só escalada: `identity.add` para principal existente é (a) sempre permitido para si mesmo; (b) para outro, só se ele não tem nenhuma identidade ligada no momento (recuperação) e com "não escalar" (quem liga tem todos os grupos dos cargos e grants dele); (c) para outro que ainda tem identidade, recusado. `identity.remove` de outro segue "não escalar"; a trava do último admin continua. Criar principal novo não muda.
- Delegação pessoa → agente: registro estrutural com lista fechada de grupos e validade escrita (no máximo `MAX_DELEGATION`, 90 dias; o app pode pedir menos; renovar = delegar de novo com step-up), criado pela própria pessoa com step-up e "não escalar", revogável. O agente só autentica se a pessoa tiver ao menos uma identidade ligada (a delegação fica, mas não vale; religar a identidade a reativa). Duas avaliações, e a decisão é a interseção: a **pessoa** como principal (grupos da delegação ∩ grupos dela no momento, por cargo ou grant no Object, e as policies da raiz com `owner`/`role`), e o **agente** como principal `Agent` para todos os `forbid`, os da base (`agents: allow`, sem `sensitive`, entre raízes) e os da raiz, menos o `forbid` de dono da base (o dono de uma linha é a pessoa), inclusive nas Operations aninhadas, nas leituras, nas listas e nos agregados. Um `forbid` da raiz que compara `principal` com uma pessoa (dono, aprovador) também nega o agente dela: só aperta. O tipo da pessoa precisa estar em `callers` e a Operation em `agents: allow`. Sem delegação válida, ou `act` diferente do registrado = não autenticado.
- **Nenhum agente** (delegado por pessoa ou por cargo) cria ou remove Link estrutural (`grant`, `member_of`, `cedar_attr`): gera rascunho, e um humano (a pessoa, ou um do cargo) confirma, com as regras normais na confirmação. Até a confirmação humana existir, a escrita é recusada.
- **Identidade de um Agent:** se alguém delegou a ele, só uma dessas pessoas (com step-up) liga ou remove identidade dele; outro admin, 403. Toda mudança de identidade do agente remove as delegações das outras pessoas (só a de quem fez a mudança continua; as outras delegam de novo), com Event. Agent sem delegação segue a regra geral de recuperação.
- `grant.renounce` da base: remove um grant que aponta para quem chama, sem exigir grupo do app; só humanos; com Event; grant alheio ou inexistente = 404 idêntico. Não cascateia.

## 13. API e protocolos
- API gerada; OpenAPI; MCP; OIDC, SCIM, Shared Signals, AuthZEN.

## 14. Receitas (esboços)
```
// Comentário com menções
define_link!{ Mention: Comment -> Person, ref }
define_operation!{ post on Comment, group: commenting, creates: true,
  uses:{ post: input.post => create, who: input.mentions[] in root.Person max 20 => reference + link(Mention) },
  triggers:[notify_mention],
  input:{ body: Text max 2000 personal, post: Id, mentions: [Id] max 20 },
  apply:|_c, _input, _post, who| for person in who.iter() { person.link_mention() } }
define_handler!{ notify_mention, on: Mention.created, as: causer,
  uses:{ c: self => read, to: c.links(Mention).to => reference }, do:|_ev, _c, to| deliver(to, fields: [body], channel: inbox) }

// Pedido com estoque
define_type!{ Product { attrs:{ stock: Qty }, invariants:[stock >= 0],
  actions:{ reserve: stock -= Qty+ reveals availability(max: 20), reservation_ttl: 30m } } }
define_type!{ Order { interaction:{ items: OrderItem -> Product }, ops:[place] } }
define_operation!{ place on Order, group: sales,
  uses:{ order: input.customer => create, ps: input.items[].product in root.Product max 50 => product.reserve + link(OrderItem) },
  apply:|o, ps| for (item, p) in o.input.items.zip(ps) { o.link(OrderItem{ qty: item.qty }, p); p.reserve(item.qty) } }

// Aprovação com SLA
define_operation!{ approve on Approval, group: approvals, uses:{ others: parent.children(Approval) => read },
  check: guard!(self.state == Pending), apply:|a| a.state = Approved }

// NF: rejeição mantém o número; abandono inutiliza
define_handler!{ send_sefaz, on: invoice.issue, as: system(owner: fiscal, ops: [invoice.authorize, invoice.reject]),
  uses:{ i: self => read }, do:|_ev, i| call(sefaz.send, i, on_response: invoice.authorize, on_reject: invoice.reject, on_unknown: reconcile(sefaz.status)) }
define_operation!{ abandon on Invoice, group: invoicing, triggers:[inutilizar_sefaz], apply:|i| n.void(i.number) }
```
Demais: transferência (acima), reserva com dono (`owner("booked_by")`), CPF único, compartilhar (`grant`), vendas (`scope: owner(Seller)` com `own_group` + `group` do gestor, `examples/sales`), campo personalizado (`dims`, `personal: false`), pagamento (`call` + `route`), chat (efêmero `typing.emit`), importação, agente que resume (escrita `by_agent`) e responde (`deliver` com confirmação, ou `off` dentro das condições de §4.1).

## 15. Camadas
- **Núcleo (~17):** raiz, `define_type` (attrs, parent, invariants, constraints, `actions`), `define_link` (kind, requires), `define_operation` (`uses` com `read`/`create`/escrita, `check`, `apply`, `guard!`), caminho, Cedar com cargos, API gerada.
- **Comum (~20):** interação, `define_handler` (`after`, `as`, `do`, `op!`, `deliver`), `triggers`, read model, `inherited`, efêmero, importação, `reference`, `cedar_attr` (`owner`/`role`), `sensitive`, `display`.
- **Quando precisar (~25):** personal (`retain`, `unique(lookup)`, `low_cardinality`), sequence (`allocate`/`void`), custom fields, `define_actor`, `define_agent`, saga/parceria, offline, Blob, `call` (`on_response`/`on_reject`/`on_unknown`), `Tainted`/`trust`, `payment_data`, `owned_by`, `route`, `reveals`, `access`, `Contact`.

# Parte B — garantias da implementação da base

## B1. Banco e isolamento
- Tabelas com dono `owner` (NOLOGIN), `FORCE ROW LEVEL SECURITY`, policies com `nullif(current_setting('app.root', true), '')` e `WITH CHECK`; FKs compostas `(root, id)`; `unique` com a raiz; views `security_invoker`; sem matviews sobre dados de raiz; CDC filtrado.
- Nenhum `BYPASSRLS`. Workers por lotes de uma raiz com `SET LOCAL app.root`; no início de cada transação o executor confere `current_setting` = raiz esperada; lint + CODEOWNERS proíbem `SET`/`RESET`/`set_config` de sessão em código e migrações. Workers particionados por grupo de raízes (limita o impacto de um processo comprometido): `PARTITION_COUNT` partições (`aprumo.partition_of(root)` = 8 primeiros bytes de SHA-256 da raiz mod N, com vetor fixo na migração e no Rust); papel `aprumo_worker` (grupo NOLOGIN, membro de `aprumo_app` só por herança, `SET FALSE`) e `aprumo_worker_<n>` (LOGIN, 5 s); policy restritiva de partição em toda tabela de raiz, então um worker não lê nem escreve raiz de outra partição nem com o `app.root` dela. Fila global só com `(raiz, id)`: `aprumo.work_index(root, partition, next_due, pending, waiting, next_tick, ticks_since)`, que o worker lê sem `app.root` (só a sua partição) para escolher a raiz; os contadores `pending` (a fila, teto `MAX_PENDING_PER_ROOT`) e `waiting` (linhas de `after` ainda fora da fila; a linha diz em qual está, `outbox.waits`, e passa de um para o outro no arrendamento, só com vaga) sobem e descem na transação que muda a linha. Escalonamento justo (`MAX_BATCH_PER_ROOT` por raiz por rodada), atraso por raiz (`worker::lag`).
- `events` append-only (valores redigíveis em tabela à parte, só pelo papel de shredding). Índices de campos personalizados por migrador separado; filtros com a mesma expressão; jsonpath do servidor.
- `member_of`: advisory lock de dois inteiros (namespace, id interno da raiz) como primeiro comando.
- Leituras travadas em ordem canônica `(root, id)`.
- Lint cobre também `CREATE FUNCTION ... SET app.root`, `ALTER ROLE/DATABASE SET` e `SECURITY DEFINER`; `current_setting` conferido no início e por constraint trigger diferida antes do commit.
- xmin: também alarmes para leituras longas, `hot_standby_feedback`, slots lógicos (`catalog_xmin`) e `max_slot_wal_keep_size`.
- Blind index em duas colunas: trigger exige a coluna nova em todo UPDATE durante a transição; backfill condicional à versão do cifrado; uma transição de época por vez; chave derivada por (raiz, campo).
- Âncora com intervalo máximo escrito (padrão 5 min) e alarme de atraso.
- **Nenhuma transação longa com xid atribuído:** jobs (Run, migração, rewrap) commitam em lotes ≤ 5 s; `max_prepared_transactions = 0`; base dedicada; alarme de idade do xmin. Cursores entregam `xid8 < xmin`.
  - *Exceção nomeada (decisão do dono, D-0001):* a migração 0009 já publicada (`path ltree`) preenche o `path` direto, numa transação só; o CHANGELOG da 0.2.0 avisa que bases grandes pedem uma janela. Vale só para a 0009: toda migração nova com backfill usa lotes.
- `transaction_timeout` e `idle_in_transaction_session_timeout` por `ALTER ROLE`. LISTEN direto.
- Logs: `log_error_verbosity = terse`, `log_parameter_max_length = 0`, `log_parameter_max_length_on_error = 0`, `auto_explain.log_parameter_max_length = 0`; `DbError` mapeado sem `detail()`.

## B2. Caches e revogação
- Escrita estrutural incrementa o epoch do principal e do recurso; policy da raiz incrementa o da raiz; chaves de cache incluem epochs e `policy_version`; TTL ≤ 5 s; reconexão do LISTEN limpa caches; checagens no primário.

## B3. Criptografia e chaves
- KEK (KMS) → chave por raiz (memória) → DEK por titular. Higiene de memória para chaves e DEKs (zeroize, DONTDUMP, sem core, sem swap); texto claro em buffers de rede/JSON é resíduo aceito e documentado, coberto por DONTDUMP + sem core + sem swap.
- DEKs fora do Postgres, duráveis antes do commit; restore coordenado; alarme de cifrado sem DEK.
- KEK e chave de blind index por época. **Transição de blind index:** grava as duas colunas (época antiga e nova), cada uma com `unique`; buscas consultam as duas; corte só após backfill verificado. Destruição de época só com contagem zero e quórum; escrow Shamir por época com cerimônia de destruição.
- Rotação normal só do embrulho; `rekey(subject)` para vazamento.
- Cache de DEK com teto; página limitada pelo custo cripto; cota por raiz; aquecimento da KMS com jitter; KMS fora → 503.
- Lista de apagamento assinada, na âncora, reaplicada antes de qualquer restore.

## B4. Auditoria e restore
- Cadeia sobre compromissos com sal; âncora Merkle frequente (processo/papel separados, WORM), com ponto mais alto de `sequence` e outbox.
- **Backups cifrados com chave que só a KMS libera, com política de vários aprovadores**; restore publicado na WORM; verificação Merkle na partida; pular faixas de `sequence` e reconciliar `call`. Times pequenos: modo documentado com custodiante externo ou time-lock.

- **Proveniência (0.3):** `objects.attr_meta` (por atributo: origem, autores ou `many`, quem gravou) e `links.provenance`, gravados na transação da escrita. Linha anterior à 0.3 fica sem proveniência (lida como `many`, e Link estrutural assim não é confiável para handler) até `Executor::backfill_provenance(client, raiz)`, em lotes curtos de `BACKFILL_BATCH` linhas, retomável: cada atributo recebe origem e autores do compromisso do último Event do Object que o gravou; cada Link, a origem e o ator do último `<Link>.created`, autor só quando o destino estava no input da Operation que o causou (ou é o próprio ator), senão `many`. Sem backfill dentro da migração (as travas de raiz o impedem).

## B5. Rede, upload, integrações, supply chain
- JWKS (o único egress da base hoje): nenhum redirect (3xx = erro, a configuração aponta a URL final); proxy de egress só por configuração explícita no `HttpConfig` (`egress_proxy`, validado na partida), nunca lido do ambiente. Substitui a decisão do M5b de seguir redirect para o mesmo host.
- Egress por proxy com **lista de permissão** (só global unicast segundo o registro IANA), negando explicitamente NAT64 (`64:ff9b::/96`, `64:ff9b:1::/48`), `::ffff:0:0/96`, 6to4, Teredo e os IPs públicos da própria infraestrutura; `CONNECT ip:porta`; TLS pelo hostname; sem redirects; teto de resposta.
- Backup contínuo cifra com chave pública/envelope (sem aprovação); decifrar exige vários aprovadores; snapshots de disco do provedor bloqueados por IAM.
- Links de ação em mensagens exigem interação explícita na página (não basta carregar a página ou executar JS), ou sessão autenticada.
- Fetch-back por allowlist + id, conta conferida, rate limit, conciliação local.
- Upload por POST policy; quarentena sem versionamento, ≤ 24 h, recifrado no servidor; antivírus em sandbox com assinaturas atualizadas por imagem assinada e alarme de idade.
- Publicação: `cargo publish --no-verify` em job separado, conferindo que o checksum do `.crate` bate com o artefato atestado; build offline em sandbox; `cargo-vet`/`cargo-deny`; Actions por SHA; snapshots de macros de autorização sob CODEOWNERS.
- `base check` recalcula `cedar_attr`/`role`/`owner` quando policies mudam.

## B6. Público/privado
- Base MIT pública; app privado separado; dependência só app → base; exemplos genéricos.
