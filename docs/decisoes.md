# aprumo — decisões tomadas sem o dono

Registro das decisões que o Claude Code toma sozinho, pelo formato de `docs/autonomia.md`. Numeradas em sequência; nunca apagadas. Decisões do dono continuam nos planos (seções "Decisões do dono").

## D-0001 — Backfill da 0009 direto na migração, apesar do B1 (L2, 2026-12-16)
- **Dúvida:** o B1 do desenho proíbe migração com transação longa ("lotes ≤ 5 s"); a decisão do dono 9 manda o backfill do `path` direto na migração 0009.
- **Opções:** seguir o B1 e criar já a migração em lotes; seguir a decisão 9 como exceção limitada à 0009; mudar o B1.
- **Escolha:** exceção limitada à 0009, como o dono decidiu na sessão de 2026-12-16 (a 0.1 não tem bases grandes; o CHANGELOG avisa da janela). O B1 **não** muda; a migração em lotes segue como pendência e vale para toda migração nova com backfill.
- **Por quê:** instrução direta do dono na sessão (`docs/autonomia.md`, "Instruções do dono"); mudar o B1 seria afrouxar o desenho (parada 5), então a confirmação de registrar a exceção no desenho fica em "Para o dono".
- **Muda:** nada no desenho; `docs/plan-leitura.md` (decisão 9) já descreve a exceção.
- **Revista pela D-0038:** o dono mandou registrar a exceção no B1 (desenho v24).

## D-0002 — Auditoria e teto de uso do `aggregate` × decisões do dono 7 e 8 (L4, 2026-12-16)
- **Dúvida:** a decisão 7 diz "um Event por consulta" e a 8 deixa o rate limit por pessoa para o marco de rate limits; o L4 de `plan-leitura-execucao.md` não grava Event em 403/400, grava só a primeira 429 por janela e cria um teto de 60 consultas `aggregate` por pessoa por hora.
- **Opções:** seguir a execução; gravar Event em toda recusa e tirar o teto de 60/h; conciliar as duas leituras.
- **Escolha:** conciliar. "Consulta" é a que roda (resposta `ok` ou `too_large`): cada uma grava exatamente um Event (decisão 7). 403 e 400 são recusas antes de consultar; a 429 é recusa de uso, e gravar a primeira de cada janela é auditoria a mais, não a menos. O teto de 60/h é um teto do próprio `aggregate` (contra a subtração entre consultas), não o rate limit geral por pessoa, que segue no marco de rate limits (0.7).
- **Por quê:** as decisões do dono vencem o plano de execução, e esta leitura as cumpre sem afrouxar nada (R1: a opção mais restritiva que respeita as decisões).
- **Muda:** nada; o L4 segue a execução com esta leitura.

## D-0003 — Atualizar branch de PR por merge, não por rebase (processo, 2026-12-16)
- **Dúvida:** o `docs/autonomia.md` manda rebasear o branch em conflito com a `main`, mas o push forçado que o rebase exige foi recusado no ambiente.
- **Opções:** rebase + push forçado; merge da `main` no branch.
- **Escolha:** merge da `main` no branch (nenhum histórico reescrito); o squash no merge do PR deixa a `main` linear do mesmo jeito.
- **Por quê:** R1 e a parada 4 (nada de reescrever histórico publicado); o resultado na `main` é o mesmo.
- **Muda:** nada.

## D-0004 — Como o `tests-guard` lê a `main` e o primeiro PR (L2, 2026-12-16)
- **Dúvida:** o plano manda ler o script da `main` com `git show origin/main:...`; o PR que cria o script não o encontra na `main`.
- **Opções:** falhar o job até o script existir na `main`; rodar a cópia do PR só quando a `main` não tem nenhuma; rodar sempre a do PR.
- **Escolha:** o job faz checkout com histórico e abre a base do PR (`pull_request.base.sha`, a `main` que o PR vai receber) num worktree; roda o script de lá. Só quando a base não tem o script (este PR), roda a cópia do PR, e diz isso no log. O corpo do PR entra por variável de ambiente, nunca interpolado no shell. Conta funções `#[test]`/`#[tokio::test]` em `crates/` e `examples/` (testes de integração e módulos `#[cfg(test)]`), casos `trybuild` com `.stderr` e snapshots de autorização e OpenAPI; mudança no conteúdo de um snapshot não é bloqueada (a revisão a vê), só a remoção.
- **Por quê:** R1 (depois do primeiro merge, nenhum PR afrouxa a própria guarda); a alternativa de falhar travaria o próprio PR que cria a guarda; a base do PR é a mesma árvore que `origin/main` no momento do teste.
- **Muda:** CI (job novo `tests-guard`).

## D-0005 — `callers`/`agents` de um read model pelo mesmo caminho das Operations (L2, 2026-12-16)
- **Dúvida:** onde valem os `callers:` e `agents:` agora obrigatórios.
- **Opções:** checar só no executor; gerar a action `<rm>.view` com eles, como uma Operation (forbids da base no Cedar + `callable` no executor).
- **Escolha:** a action `view` herda os `callers` e `agents` declarados; a base gera os `forbid` por tipo de principal e para agentes (`agents: never`), e o `callable` do executor recusa antes de olhar linhas (403, G8). O banco de exemplo usa `callers: [Person]`, `agents: never`.
- **Por quê:** R13 (nada implícito; antes a view aceitava todos os tipos de principal), R4, localidade (um só caminho para quem chama); prova por mutação nas duas guardas.
- **Muda:** API pública do `define_read_model!` (não publicada); políticas da base do exemplo (só estreitam).

## D-0006 — Arquivo gerado por `base new read_model` (L2, 2026-12-16)
- **Dúvida:** o que o arquivo gerado traz em `fields`, `filters` e nas chaves novas.
- **Opções:** chaves com marcadores que não compilam; valores escolhidos pelo tipo do app.
- **Escolha:** `scope: read`, `order: id_asc`, `callers: [Person]`, `agents: never` (o mais fechado), o primeiro atributo do tipo em `fields` e o primeiro filtrável (`Text`, `Bool`, `Int`, `Qty`) em `filters` (ou `[]`), com um comentário pedindo revisão de cada linha. Tipo desconhecido ou sem atributo: erro do `base new` que nomeia o tipo.
- **Por quê:** plano L2 item 1; R1 (padrões do gerador são os mais fechados); o arquivo compila.
- **Muda:** CLI.

## D-0007 — `catalog!` com `operations: []` (L2, 2026-12-16)
- **Dúvida:** um app sem Operation não compilava (inferência de tipo do array vazio), o que apareceu ao escrever um caso `trybuild`.
- **Opções:** exigir ao menos uma Operation; tipar o array.
- **Escolha:** tipar o array no `catalog!` (mesma correção já feita para `read_models`).
- **Por quê:** R16 (o erro tem de nomear o culpado, não a inferência); nenhuma garantia muda.
- **Muda:** nada na API.

## D-0008 — Valores fixados no L2 antes do registro (L2, 2026-12-16)
- **Dúvida:** valores e regras que o L2 fixou em sessões anteriores, sem entrada aqui (achado da revisão).
- **Opções:** registrar como estão; rever cada um.
- **Escolha:** registrar como estão:
  - `MAX_PAGE_CEILING = 200`, `MAX_SCAN_CEILING = 2_000` (de 5.000: uma página no teto levava 1,47 s; com 2.000 e os Links lidos adiante, ~0,6 s, medido no `perf`);
  - `CURSOR_TTL` 15 min, AEAD XChaCha20-Poly1305, chave atual e anterior (decisões do dono na sessão do L2);
  - uma página cheia procura uma linha visível a mais antes de emitir `next` (nunca sugerir linhas ocultas);
  - filtros só em `Text`, `Bool`, `Int`, `Qty` (igualdade em texto canônico; `Money` e datas ficam fora até haver forma canônica);
  - o nome de um read model não pode ser o snake de um tipo (a action `view` se misturaria com as permissões do tipo);
  - `cursor_key` obrigatório mesmo num app sem read model (R18: sem `Default`; um app que ganha um read model não sobe sem chave);
  - `ltree` instalado em outro schema para a migração com `AP008`.
- **Por quê:** R1, R7, R14, R18 e as decisões do dono do L2; cada um com teste.
- **Muda:** nada além do que o PR #16 já traz.

## D-0009 — Uma foto só por leitura (L2, 2026-12-16)
- **Dúvida:** a transação de leitura em READ COMMITTED lê grants, linhas e Links em comandos separados; uma escrita concorrente pode misturar estados (revisor de segurança, M2).
- **Opções:** manter; REPEATABLE READ nas leituras.
- **Escolha:** `begin_root_read_only` abre a transação já `READ ONLY` e `REPEATABLE READ` (vale para o GET do L1 e as listas); teste confere o nível.
- **Por quê:** R1 (uma decisão nunca combina estados que não existiram); leitura pura não sofre conflito de serialização.
- **Muda:** comportamento interno, também do GET de um Object (L1); nenhuma API.

## D-0010 — Tetos dos filtros e `cursor` (L2, 2026-12-16)
- **Dúvida:** o plano pede teto escrito de filtros por consulta; o tamanho de um valor era limitado só pela URI; um atributo `cursor` colidia com o parâmetro da página.
- **Opções:** deixar implícito; constantes nomeadas.
- **Escolha:** `MAX_FILTERS = 8` (checado na compilação com a constante de `aprumo::decl`), `MAX_FILTER_VALUE_BYTES = 256` (400 antes da consulta), `cursor` nunca é filtro (erro de compilação). OpenAPI mostra o `maxLength` e o formato de `Bool`/`Int`/`Qty`.
- **Por quê:** R14, R13, R16 (casos no `trybuild`).
- **Muda:** API do `define_read_model!` (não publicada).

## D-0011 — `tests-guard` mais duro (L2, 2026-12-16)
- **Dúvida:** a revisão mostrou como contornar a guarda: renome para um teste que já existe, `cfg_attr(..., ignore)`, `#[cfg(...)]` no teste ou no módulo, e o workflow vir do próprio PR.
- **Opções:** aceitar e confiar na revisão; endurecer.
- **Escolha:** renome só para nome novo e um destino por renome; `cfg`/`cfg_attr` que não seja `cfg(test)` conta como ignorar; workflow próprio (`tests-guard.yml`), que roda também quando o corpo do PR é editado; teste do próprio script; os dois scripts sob CODEOWNERS e na conferência do job `vet`. O workflow vir do PR só se fecha com CODEOWNERS obrigatório em `.github/` (pedido em "Para o dono").
- **Por quê:** R1, parada 5 (remover teste de ataque é do dono).
- **Muda:** CI e `CODEOWNERS` (só aperta).

## D-0012 — `tests-guard` lê os testes do compilador (L2, 2026-12-16; revê D-0011)
- **Dúvida:** a segunda rodada da revisão de segurança mostrou que ler o texto não basta: `#![cfg(...)]` no topo do arquivo, `cfg` em várias linhas, um `mod` não mais declarado, `test = false` ou um crate fora do workspace somem com testes que o texto ainda mostra; e testes atrás de `cfg(feature)` contavam como ignorados já na `main`.
- **Opções:** remendar o leitor de texto; usar a lista do compilador.
- **Escolha:** os testes vêm de `cargo nextest list --workspace --all-features --run-ignored all --message-format json` em cada árvore (a base do PR num worktree com `target` próprio); chave `<binary id>::<teste>`; o `ignored` é o que o nextest diz. Casos `trybuild` e snapshots continuam lidos da árvore. O autoteste usa listas JSON (11 casos). A D-0011 continua valendo nos renomes e no CODEOWNERS; o workflow vir do PR só se fecha com revisão de code owner obrigatória (em "Para o dono").
- **Por quê:** R1, parada 5; a verdade de "o teste roda" é do compilador.
- **Revisores:** segurança (2ª rodada) pediu exatamente isso; correção e DX apontou os testes atrás de feature.
- **Muda:** CI (o job compila as duas árvores).

## D-0013 — `tests-guard` lista como a CI roda (L2, 2026-12-16; revê D-0012)
- **Dúvida:** a terceira rodada da revisão de segurança mostrou que `--all-features` vê testes que a CI não roda: um teste posto atrás de uma feature fora do padrão (ou `cfg_attr(not(feature), ignore)`) passava na guarda e parava de rodar.
- **Opções:** manter `--all-features`; listar exatamente com as invocações da CI.
- **Escolha:** duas listas por árvore, as mesmas dos jobs `test` (`--workspace --exclude aprumo-cli`) e `cli` (`-p aprumo-cli`), com as features padrão, juntadas pelo script. Um comentário no `ci.yml` e no `tests-guard.yml` diz que as duas mudam juntas (ambos sob CODEOWNERS). Os testes do `jwks-http` seguem contados, porque é feature padrão. Era a última rodada permitida (máximo 3): vale a opção mais restritiva (R1).
- **Por quê:** R1, parada 5.
- **Revisores:** segurança (3ª rodada) pediu exatamente isso.
- **Muda:** CI.

## D-0014 — `view_own` por `forbid` da base, não por `permit` (L3, 2026-12-16)
- **Dúvida:** o plano diz que a base gera o `permit` "o principal é o dono" para `<rm>.view_own`, e também que a linha do dono exige ser dono **e** ter `own_group`. No Cedar os `permit` se somam por OU: um `permit` da base mostraria a linha ao dono sem o grupo.
- **Opções:** `permit` da base (OU, contradiz a regra 1 do plano); a regra do grupo como único `permit` e um `forbid` da base `unless { resource has <attr> && resource.<attr> == principal }` (E).
- **Escolha:** o `forbid` (`base:owner:<rm>.view_own`). Para agente, o dono é conferido como a pessoa; na segunda avaliação, como o agente, esse `forbid` não conta (o agente nunca é dono de nada), os outros da base contam.
- **Por quê:** R1 (o mais restritivo), a regra 1 do plano.
- **Muda:** a base gerada (só em apps com read model `owner`).

## D-0015 — Raiz no `Caller` (L3, 2026-12-16)
- **Dúvida:** "o `Caller` passa a carregar a raiz" quebra a struct pública `aprumo_postgres::executor::Caller` (0.1.0 publicada).
- **Opções:** um tipo novo ao lado; um campo `root` e a conferência em toda entrada.
- **Escolha:** campo `root`; toda entrada pública do executor que recebe um `Caller` (inclusive `execute_call`) (e `authority`) devolvem `Denied` antes de qualquer leitura se ele não for a raiz em que se age. O `aprumo-axum` o preenche; o CHANGELOG mostra a migração (acrescentar `root`).
- **Por quê:** R1; parada 6 não se aplica (há caminho de migração escrito, e a 0.2 já quebra por outras razões listadas).
- **Muda:** API do `aprumo-postgres` (com migração no CHANGELOG).

## D-0016 — Quem escreve o Link dono (L3, 2026-12-16)
- **Dúvida:** o algoritmo do plano (para si só com o `from` criado na mesma Operation; o resto exige o `group` de gestor valendo no Object e o `gift_groups`) também alcança remover o próprio Link dono, que a regra antiga (design §3) sempre permitia.
- **Opções:** manter "remover o próprio sempre"; seguir o plano.
- **Escolha:** seguir o plano: renunciar a um Object também exige o gestor (é dar a linha para ninguém, e um `forbid` que dependa do dono deixaria de valer). Um agente nunca escreve o Link dono (estrutural, §4.1), nem para a pessoa dele.
- **Por quê:** R1, plano L3 ("qualquer outro caso ... remover"). O desenho v19 dizia o contrário e o desenho vence o plano; mas aqui o plano aperta uma garantia (um `forbid` como "o vendedor não estorna a própria venda" deixaria de valer se ele renunciasse ao pedido), e apertar não é parada (a 5 é afrouxar). Por isso o desenho muda junto (v20, R30), em vez de o plano ceder.
- **Muda:** desenho §3 (v20) e o comportamento de apps 0.1 que deixavam o dono renunciar (CHANGELOG).

## D-0017 — `examples/sales`: `requires` e o cargo do gerente regional (L3, 2026-12-16)
- **Dúvida:** o plano escreve `Seller` com `requires: [place(from), reassign(from)]`, mas `requires` exige **todas** as Operations listadas no `from` (desenho §3): o vendedor, sem `reassign`, não venderia. E o gerente regional sem grupo nenhum não passaria no `requires` do `reassign`.
- **Opções:** `requires: []` (o `base check` avisa); `requires: [place(from)]` e dar `sales` ao `regional_manager`.
- **Escolha:** a segunda. O `regional_manager` segue sem grupo de visão (vê pelo grant `Manages`), como o plano pede. `sales_report` entra no L4, com o escopo `aggregate`: um grupo sem nenhuma action é erro de compilação.
- **Por quê:** R16 (sem aviso no exemplo), plano L3.
- **Muda:** só o exemplo.

## D-0018 — Agente de cargo e listas `owner` (L3, 2026-12-16)
- **Dúvida:** o plano pede 403 para agente de cargo num read model `owner`; pelas regras gerais ele chamaria pelo `group` (um cargo de diretor veria tudo).
- **Opções:** só o `view_own` recusado; a lista inteira recusada.
- **Escolha:** a lista inteira: agente de cargo recebe 403 em read model `owner`, antes de qualquer Object (o dono e o gestor são pessoas).
- **Por quê:** R1, R4, plano L3.
- **Muda:** comportamento novo (L3).

## D-0019 — Dois donos vindos de dados antigos (L3, 2026-12-16)
- **Dúvida:** a 0010 não recusa dados da 0.1 com dois Links dono num Object; deixar o atributo de fora (o que o L3 fazia) faz cair todo `forbid` que lê o dono (`resource has seller && ...`), e o plano pede que "um segundo Link `owner` desliga um `forbid`" fique fechado também para esses dados (achado da revisão do PR #19).
- **Opções:** a migração recusar ou limpar os duplicados; deixar o atributo de fora; nada valer no Object até a limpeza.
- **Escolha:** nada vale no Object: nenhuma leitura, nenhuma Operation, nenhuma linha em lista (`allows` falso, `forbids` verdadeiro). A limpeza é por SQL, como `aprumo_owner`, com o texto no CHANGELOG.
- **Por quê:** R1 (falhar fechado) e o plano L3; recusar na migração quebraria o deploy de quem tem esses dados, e limpar sozinho escolheria um dono por eles.
- **Muda:** desenho §3 (v20: "nada vale no Object", em vez de "contam como nenhum") e o CHANGELOG.

## D-0020 — `own_group` só por cargo (L3, 2026-12-16)
- **Dúvida:** o plano diz "`p` tem `own_group` (por cargo)", mas nada impedia um Link `grant(...)` de dar o `own_group`, nem um `own_group` igual ao `group` de outro read model (quem tem o grupo de dono seria gestor de tudo no outro). Achados da revisão do PR #19.
- **Opções:** restringir na avaliação (ignorar grant do `own_group`); recusar na compilação.
- **Escolha:** recusar no `catalog!`, com caso no `trybuild` para cada um: nenhum Link `grant` dá um `own_group`, e um `own_group` nunca é o `group` de um read model.
- **Por quê:** R1, R12 (erro cedo e explícito, em vez de um grant que existe e não vale).
- **Muda:** conferências novas do `catalog!` (L3, ainda não publicado).

## D-0021 — Passagem do agente com erro de avaliação (L3, 2026-12-16)
- **Dúvida:** em `allows`, a segunda avaliação (como o próprio agente, só para os `forbid` da base) conta `Deny` sem fundamento como "não proibido"; um erro de avaliação também dá `Deny` sem fundamento. Achado menor da revisão do PR #19, anterior ao L3.
- **Opções:** distinguir erro de negação padrão na API do `Authorizer`; registrar como pendência.
- **Escolha:** pendência do L5 (endurecimento). A avaliação como a pessoa vem antes e já nega com qualquer erro; os insumos das duas diferem só no principal, que não tem atributos, e as policies da base não leem nada dele que possa falhar.
- **Por quê:** R7 (resíduo medido e escrito), R25 (fora do escopo do marco).
- **Muda:** pendência no plano de execução.
- **Revisto na 0.2.0 (D-0037):** com os `forbid` da raiz contando para o agente, um erro de avaliação passou a ser alcançável (o agente controla o `context`; um overflow pulava a policy). `allows()` agora usa `Authorizer::forbidden_for_agent`, que falha fechado como `forbidden()`. Teste de ataque `a_root_forbid_that_fails_to_evaluate_holds_for_an_agent`.

## D-0022 — "Vê a raiz inteira" no `base explain` (L3, 2026-12-16)
- **Dúvida:** o plano pede que o `base explain` **do cargo** diga, numa linha, que um cargo com os dois grupos de um read model `owner` vê a raiz inteira; não existe `base explain` de cargo (o comando explica Operations, `<tipo>.read` e read models).
- **Opções:** criar o explain de cargo no L3; pôr a linha no explain do read model.
- **Escolha:** a linha fica no explain do read model ("roles with both groups: ... (they see the whole root by <group>)"), com asserção no teste do `examples/sales`. O explain de cargo fica para quando houver mais a dizer sobre um cargo.
- **Por quê:** R25 (o marco não cria um comando novo para uma linha), e quem lê o read model é quem decide a visibilidade.
- **Muda:** nada além do texto do explain.

## D-0023 — A entidade sintética do `view` de um agregado (L4, 2026-12-17)
- **Dúvida:** o plano pede a entidade do tipo "sem atributos", válida no schema "com `root`, `linked_contacts: []` e nenhum atributo opcional"; o schema do Cedar exige os atributos `access` do tipo (obrigatórios), e sem eles a entrada é malformada e toda consulta dá 403.
- **Opções:** tornar os `access` opcionais no schema; pôr os `access` com o `init` declarado na entidade sintética.
- **Escolha:** a entidade leva os atributos `access` com o `init` (todo `access` tem `init`; sem ele, 403). Como `root_policies` recusa `forbid` com condição sobre o recurso na action de um agregado (e nenhum `permit` nela), esses valores não mudam nenhuma decisão.
- **Por quê:** R1 (falhar fechado) e o desenho só completado; afrouxar o schema mudaria a validação de todas as policies.
- **Muda:** desenho §10 (v21: "os atributos `access` no `init`").

## D-0024 — Envelhecer `changed_at` nos testes (L4, 2026-12-17)
- **Dúvida:** o plano manda envelhecer `changed_at` com `UPDATE` "pelo papel dono do banco"; o `aprumo_owner` é NOLOGIN e sem membros (de propósito), e o superusuário só escreve numa tabela de raiz fixando `app.root` ou desligando gatilhos, o que a lint (B1) proíbe fora dos testes de ataque das checagens de raiz.
- **Opções:** isentar `tests/aggregates.rs` na lint; um comando sancionado novo na lint; esvaziar o registro com `TRUNCATE` (que não dispara gatilho de linha).
- **Escolha:** `TRUNCATE` ("toda mudança passou da carência"), nos testes de ataque e no proptest. O limite da janela em si (`changed_at > agora - grace`) fica sem prova por mutação: pendência para o dono decidir se aceita uma isenção na lint.
- **Por quê:** R1; isentar ou sancionar na lint é afrouxar uma guarda (parada 5).
- **Muda:** pendência no plano de execução.

## D-0025 — Conferências repetidas antes do Cedar no agregado (L4, 2026-12-17)
- **Dúvida:** o `aggregate` recusa antes do Cedar o agente sem o `group` delegado e roda o agente contra os `forbid` da base; o Cedar já nega os dois (`may_use` e `base:agents`), então a mutação de cada conferência sozinha não é pega.
- **Opções:** tirar as conferências repetidas; mantê-las.
- **Escolha:** mantê-las, como no `callable` das listas: a recusa sai antes de qualquer leitura, e o Cedar segue como segunda barreira. Os testes de ataque cobrem o comportamento (agente sem o grupo: 403).
- **Por quê:** R1 (defesa em profundidade), localidade (o mesmo desenho das listas).
- **Muda:** nada.

## D-0026 — Agrupar em Rust (L4, 2026-12-17)
- **Dúvida:** o plano diz que, sem `forbid` por linha, "o agrupamento é só em SQL".
- **Opções:** agrupar em SQL (repetindo em SQL a carência, os titulares e a dominância); trazer só os valores de cada linha, como texto, e agrupar em Rust.
- **Escolha:** em Rust, num caminho só, com ou sem `forbid` por linha. O SQL traz, por linha, só o id, o titular e as colunas das dimensões e somas. No `perf` local (build de debug), 100 000 linhas num escopo, combo de duas dimensões: 525 ms, abaixo de 1,5 s.
- **Por quê:** localidade (a supressão e a carência num arquivo, testadas contra o modelo puro), R21; o teto de 1,5 s vale do mesmo jeito.
- **Muda:** nada no comportamento. `MAX_AGG_ROWS_CEILING` fica em 100 000 se o `perf` do CI confirmar.

## D-0027 — Linha criada em nome de outro espera a carência (L4, revisão, 2026-12-17)
- **Dúvida:** o plano diz que "a criação não grava" e que linha nova vale na hora. A revisão de segurança mostrou que quem cria linhas com o Link titular apontando para outra pessoa (permitido pelo "não escalar" do dono) completa `k` e tira um titular da dominância numa consulta só, isolando um valor que conhece.
- **Opções:** só documentar o resíduo; gravar a mudança do titular (`old = null`) quando o titular criado não é a pessoa por trás de quem cria.
- **Escolha:** gravar. A linha fica fora dos grupos durante a carência (sem titular efetivo). A linha que alguém cria como sua continua valendo na hora.
- **Por quê:** R1, R7; completa o desenho sem afrouxar nada (correção de segurança achada no caminho, R29).
- **Muda:** `executor.rs` (registro na criação), doc da macro, `design.md` §10.

## D-0028 — A dominância também deixa de fora quem pergunta (L4, revisão, 2026-12-17)
- **Dúvida:** o desenho diz "um titular acima de `dominance`%" sem dizer se as linhas de quem pergunta contam no total. Contando, quem pergunta dilui o dominante com linhas próprias (que valem na hora) e o faz aparecer; subtrai o que é seu e acha o valor dele.
- **Opções:** contar todos; contar só os titulares diferentes de quem pergunta, como o `k` já faz.
- **Escolha:** só os outros, na contagem e nas somas. O modelo puro do proptest segue a mesma regra.
- **Por quê:** R1; completa o desenho.
- **Muda:** `suppressed` virou `hidden_by_k` + `dominated`; doc da macro, `design.md` §10.

## D-0029 — `forbid` por linha no agregado: avaliação compartilhada e teto (L4, revisão, 2026-12-17)
- **Dúvida:** com um `forbid` da raiz em `<tipo>.read`, cada linha passava pelo Cedar montando todas as entidades em JSON e reanalisando o conjunto de policies: cerca de 250 µs por linha, ou seja, 25 s em 100 000 linhas (`transaction_timeout`, 500 em vez de 422).
- **Opções:** um teto menor de linhas só para esse caminho; acelerar.
- **Escolha:** acelerar, com teto para o pior caso:
  - o conjunto "forbids sobre um permit de tudo" é montado uma vez por `RootPolicies`;
  - `ForbidChecks` monta uma vez o que não muda entre linhas (raízes, grupos, cargos, quem chama);
  - linhas que o Cedar vê iguais (mesmos atributos `access`, mesmos Links `cedar_attr`) dividem uma avaliação. Isso é exato porque, sem `forbid` que nomeie uma entidade do tipo (`Policy::entity_literals`), o id não muda a resposta. Com um que nomeie, cada linha é avaliada;
  - mais de `MAX_AGG_FORBID_EVALUATIONS` (10 000) avaliações: o mesmo 422.
- Na mesma revisão:
  - a busca das linhas deixou de juntar os Links: um `LEFT JOIN` dependia das estatísticas (sem `ANALYZE`, laço aninhado: 87 s em 20 000 linhas). Os titulares vêm por `from_id = ANY(ids)`;
  - o registro de mudanças é lido só para as linhas buscadas.
- **Perf local (debug):** 805 ms sem `forbid`, 1162 ms com `forbid` em cada linha, ambos com 100 000 linhas.
- **Por quê:** R14, R22, R1 (um JSON que não lê conta como proibido).
- **Muda:** `authz.rs` (`ForbidChecks`, `forbids` montado uma vez), `aggregate.rs`, `decl.rs` (constante), doc da macro, `design.md` §10.

## D-0030 — O que sai do agregado na hora (L4, revisão 2, 2026-12-17)
- **Dúvida:** a segunda revisão mostrou três mudanças que valem na hora e, comparando duas consultas, isolam o valor de uma linha:
  - selar uma linha (um atributo que um `forbid` da raiz em `<tipo>.read` lê);
  - editar um valor somado;
  - remover o titular sem pôr outro.

  O plano manda a terceira ("fica fora") e não dá carência às duas primeiras.
- **Opções:** gravar também os atributos somados e os que um `forbid` lê, dar carência a eles e excluir a linha se o valor atual ou o antigo proibir (muda o desenho); ou deixar como está e escrever os três como resíduos, medidos em teste (R7).
- **Escolha:** os resíduos, medidos em teste (`residue_sealing_a_row_or_editing_a_sum_counts_at_once`, `a_row_whose_seller_left_counts_for_nobody_during_the_grace`), escritos na doc da macro e no `explain`, com o conselho de dar essas Operations só a quem pode ler as linhas. Estender a carência é pendência para o dono.
- **Por quê:** a mudança de regra contraria o plano em execução (só o dono); R7 cobre o que fica.
- **Muda:** doc da macro, `explain`, pendência para o dono.

## D-0031 — Dimensão `Int` como número JSON (L4, revisão, 2026-12-17)
- **Dúvida:** o G5 diz que `Int` vai como string decimal nos campos; o L4 diz que as dimensões saem no "JSON estrito dos atributos".
- **Escolha:** as dimensões `Int` saem como número JSON dentro de `MAX_JSON_INT` (o JSON estrito dos atributos), e fora disso dão 500, nunca arredondadas. Contagens e somas continuam strings decimais (R12). O OpenAPI descreve as duas coisas.
- **Por quê:** o texto do L4 e `encode_object`, que já fazem assim.
- **Muda:** `routes.rs`, `openapi.rs`.

## D-0032 — Tetos do agregado por consulta (L4, revisão 2, 2026-12-17)
- **Dúvida:** `max_rows` e `MAX_AGG_FORBID_EVALUATIONS` valiam por escopo, e o número de escopos (grants) não tem teto: um gerente de N lojas faria N vezes o trabalho, até o `transaction_timeout` (500, sem Event nem contador).
- **Escolha:** além de `max_rows` por escopo, as linhas lidas somadas entre os escopos de uma consulta não passam de `MAX_AGG_ROWS_CEILING`, e as avaliações do Cedar somadas não passam de `MAX_AGG_FORBID_EVALUATIONS`. Passou: o mesmo 422, com Event.
- **Perf local (debug):** dois escopos acima do teto recusados em 476 ms; 10 000 avaliações distintas em 1050 ms.
- **Por quê:** R14, R22.
- **Muda:** `aggregate.rs`, doc da macro, `design.md` §10, testes no `perf`.

## D-0033 — Um conjunto de limites e um titular por tipo (L4, revisão 3, 2026-12-17)
- **Dúvida:** o plano exige os mesmos `k`, `grace` e `dominance` só entre agregados do tipo que dividem uma dimensão. Dois agregados com titulares diferentes (dois Links `owner`), ou com dimensões disjuntas e ambos com `[]`, respondem grupos das mesmas linhas com regras diferentes: um mostra o que o outro esconde.
- **Opções:** tratar `[]` como dimensão comum e comparar o `subject` entre quem divide; ou exigir de todos os agregados do tipo os mesmos `subject`, `k`, `grace` e `dominance`.
- **Escolha:** todos os do tipo, com mensagem que nomeia o outro agregado e o campo (`aggregate_limits_differ`, que substitui `aggregate_shared_dims_differ`). Casos no `trybuild`: `read_model_aggregate_grand_total_other_k`, `read_model_aggregate_other_subject`.
- **Por quê:** R1, R5. Completa a regra do plano (nada permitido antes fica aberto; só se recusa mais).
- **Muda:** `decl.rs`, `catalog!`, doc da macro, `design.md` §10.

## D-0034 — Mover o titular de outro exige o `group` do agregado (L4, revisão, 2026-12-17)
- **Dúvida:** o L3 ("Criar e trocar o dono", item 2) pede o grupo de gestor de todos os read models `owner`/`aggregate` que usam o Link. Com o agregado, quem cria em nome de outro ou troca o titular passa a precisar do `group` do relatório, ou seja, de poder lê-lo (o contrário do menor privilégio para um despachante).
- **Opções:** seguir o plano; um grupo próprio para "mover titular", separado do `view`.
- **Escolha:** seguir o plano, que é do dono: mover um titular molda os grupos do relatório, e quem o faz precisa ver o que molda. O grupo separado fica como pendência. A regra entra como **Breaking** no CHANGELOG: declarar um agregado pode fazer Operations existentes darem 403 a cargos sem o `group`.
- **Por quê:** R3, e o plano.
- **Muda:** CHANGELOG; pendência (o `explain` das Operations que criam ou removem o titular mostrar o `group` exigido).

## D-0035 — Endurecimento do L5: sessão, checksum e empacotamento (2026-12-17)
- **Sessão (item 1):** `begin_root` recusa a sessão cujo login, o usuário autenticado (`usesysid` de `pg_catalog.pg_stat_get_activity` do próprio backend), consegue contornar o RLS. Isso inclui quatro casos:
  - alcança, direto ou herdado, um papel superusuário, `BYPASSRLS` ou `REPLICATION`, ou um de `ESCAPING_ROLES` (`aprumo_owner` e os papéis de arquivos e programas do servidor);
  - pode usar um grant no schema `aprumo` que não esteja em `BASE_GRANTS`, o mapa escrito dos grants das migrações. Isso vale para tabelas, sequências, colunas e o próprio schema, e para o grant dado a ele mesmo, a um papel que ele alcança (mesmo sem herança), a `PUBLIC` ou acrescentado depois ao papel base. `TRUNCATE` ignora o RLS, `TRIGGER` roda código nas escritas de outras raízes e `REFERENCES` revela se um id existe. Os grants são lidos das ACLs (`aclexplode`), e não por `has_table_privilege`, que só conta o herdado, só olha a tabela inteira e aceita o que o papel base tiver agora (revisão 3);
  - pertence aos dois papéis base, ou a nenhum.

  Sem login reportado, a sessão é recusada (`UnknownLogin`). O erro diz o motivo e, em `PrivilegedLogin`, o login e cada culpado (até `MAX_REPORTED_CULPRITS`). Os nomes do catálogo vêm qualificados com `pg_catalog.`, porque uma view temporária de mesmo nome os sombrearia.
  - **Diferença do plano:** o plano pede "`session_user` ou `current_user` membro de `aprumo_owner`". A regra é mais estrita, nunca mais frouxa, e chegou a essa forma em três passos.
    - O `current_user` é inalcançável sozinho.
    - O `session_user` um superusuário troca (revisão 1 do PR #21).
    - Só `aprumo_owner` deixava passar os outros papéis que fogem do RLS (revisão 1) e os privilégios de tabela concedidos por um papel comum (revisão 2).
    - Comparar com o papel base deixava passar o papel com `INHERIT FALSE`, o grant a `PUBLIC` ou ao próprio `aprumo_app`, o `REFERENCES` por coluna e as sequências (revisão 3). Daí o mapa escrito.
  - **Provas por mutação:** cada termo derruba o teste: `rolsuper`, `rolbypassrls`, `rolreplication`, a lista de nomes, "app e shredder", "nenhum dos dois", o grant a `PUBLIC`, o grant alcançável, a comparação do privilégio com o mapa, as ACLs de coluna e de schema, um grant a menos no mapa, o "and N more", um nome a menos na constante e a escolha do motivo.
    - Uma cláusula sobre o `session_user` sobreviveu à mutação, porque é inalcançável, e saiu do código.
    - O `UnknownLogin` é falha fechada que nenhum teste consegue provocar, e ficou.
  - **Teste:** `begin_root_refuses_logins_that_can_escape_rls`.
    - Tem um login por nome da lista, escrita no teste, que também confere a constante.
    - Tem logins com pertença herdada, só de sessão, a papel `BYPASSRLS`, a papel superusuário, com `REPLICATION`, com `TRUNCATE`/`TRIGGER`/`REFERENCES` concedidos por um papel comum, com `CREATE` no schema e no app e no shredder ao mesmo tempo.
    - Cobre um superusuário que trocou para `aprumo_app` ou para um login comum.
    - Dois controles são aceitos (um login do app, um do shredder).
    - Os papéis são criados numa transação e apagados antes das asserções.
    - Os prazos estão ligados, então a recusa só pode vir do login.
    - O teste roda sozinho (override do nextest), porque a migração 0001 de uma base paralela revoga `aprumo_owner`.
- **Checksum (item 2):** já feito. O job `publish` do `release.yml` reempacota e confere `sha256sum --check --strict` contra o artefato antes de atestar e publicar, e depois compara o checksum do índice com o atestado.
  - Achado ao conferir: o empacotamento excluía só o `bank`, então o `sales` (`publish = false`) entrava em `dist/` e na atestação. Corrigido com `--exclude sales` nos dois `cargo package`.
- **`cargo package` no CI (item 3):** é o mesmo comando do release (`cargo fetch` e `cargo package --workspace --exclude bank --exclude sales --locked --offline`) no job `cli`. Um comentário pede que os dois mudem juntos.
  - Com o workspace numa versão já publicada (0.1.0), a verificação compila contra a cópia do crates.io, e a 0.1.0 do `aprumo-macros` não tem as macros novas. Por isso a versão sobe para 0.2.0 neste PR, e não no de release. Nada sai sem a tag do dono.
  - A armadilha volta depois de cada release. Por isso `docs/release.md` ganhou o passo 5: subir a versão da `main` logo depois da tag.
  - O plano fala num "job de CI que roda só o empacotamento". O empacotamento entrou como passos do job `cli`, que o item 3 pede, e não num job próprio. O caminho do `publish` (reempacotar com `--no-verify` e conferir o `SHA256SUMS`) não roda no CI; ficou como pendência.
- **`actionlint`:** passa nos três workflows. O único aviso que deu era antigo (shellcheck SC2035, `sha256sum *.crate`) e foi corrigido com `--`, sem mudar os nomes no `SHA256SUMS`.
- **Por quê:** R9, R14, e o plano L5.
- **Muda:** `aprumo-postgres/src/lib.rs`, `isolation.rs`, `.config/nextest.toml`, `ci.yml`, `release.yml`, versões.

## D-0036 — Os testes de `perf` rodam um de cada vez (L5, 2026-12-17)
- **Dúvida:** o job `perf` falhou na `main` desde o merge do PR #20, e falhou também em três dos quatro commits do PR #21.
  - Na `main`, o teste com `forbid` em cada linha levou 1778 ms.
  - No PR #21, os testes do agregado levaram de 1534 a 1722 ms.
  - O teto é 1,5 s. Localmente, os mesmos testes levam de 0,86 a 1,2 s.

  O nextest rodava os testes ignorados (todos de `perf`) em paralelo no mesmo runner: um carregava 100 mil linhas enquanto outro media o tempo do seu agregado.
- **Opções:**
  - subir o teto: afrouxa uma meta do plano, então não;
  - medir o melhor de várias execuções: mede outra coisa;
  - rodar um teste de cada vez: mede o que o plano pede, sem vizinho;
  - baixar `MAX_AGG_ROWS_CEILING`, como o plano manda se o teto não couber.
- **Escolha:** rodar um teste de cada vez (`--test-threads 1` no job `perf`). Se ainda passar de 1,5 s, baixar `MAX_AGG_ROWS_CEILING` e as linhas dos testes de `perf` juntos, como o plano manda ("esse teste define o valor final").
- **Por quê:** R14, e o plano L4 ("Desempenho").
- **Resultado:** rodando um de cada vez, o agregado sem `forbid` levou 1230 ms e o com `forbid` em cada linha 1722 ms. Então, como o plano manda, `MAX_AGG_ROWS_CEILING` baixou de 100 000 para 50 000, e com ele o `max_rows` do `big_sales` e do `sales` e as linhas dos testes de `perf`. A 17 µs por linha no CI, 50 000 linhas dão cerca de 0,9 s, com folga para a variação do runner. Um `max_rows` acima de 50 000 passa a ser erro de compilação; o `aggregate` é novo na 0.2, então nada publicado quebra.
- **O mesmo para as avaliações:** localmente, 10 000 avaliações distintas no Cedar levaram 1054 ms. O CI tem sido cerca de 1,45 vez mais lento, o que daria uns 1,5 s. `MAX_AGG_FORBID_EVALUATIONS` baixou para 5 000 (o valor era escolha de D-0029, e baixar só aperta).
- **Muda:** `ci.yml`, `MAX_AGG_ROWS_CEILING`, `MAX_AGG_FORBID_EVALUATIONS`, o exemplo `sales`, a doc da macro, os testes.

## D-0037 — Revisão final da leitura (L5, 2026-12-17)
- **Dúvida:** os quatro revisores (segurança, isolamento entre raízes, DX e cadeia de suprimentos) acharam, sem bloqueador de código, importantes que pedem escolhas.
- **Escolhas:**
  - **Filtro depois da decisão** (segurança 1): o plano L2 diz "o filtro roda depois da autorização", e o código filtrava no SQL. Os filtros saíram do SQL. O preço é que um filtro seletivo numa lista grande dá páginas curtas ou vazias com `next`. Fica documentado na macro. A alternativa (filtrar no SQL só quando o pré-filtro é exato) exigiria provar a exatidão para cada combinação de policies, e um erro ali vazaria. O teste antigo (`a_filter_matching_only_hidden_rows...`) manteve todas as asserções; mudou só a montagem, para caber numa varredura. O caso maior está no teste novo.
  - **Policy da raiz que nomeia `Agent`** (segurança 2): **não** recusada. Na rodada 2 do PR, os revisores mostraram que a premissa valia só para o agente de pessoa: o agente de cargo é avaliado como ele mesmo nas policies da raiz, e esse `forbid` vale para ele. Recusar tirava um `forbid` que funciona (parada 5), por isso a recusa foi desfeita. Resta a diferença para o agente de pessoa. `Executor::forbids()` (lista `owner` e agregado) conta para ele os `forbid` da raiz, e `allows()` (GET, lista `read`, Operations) conta só os da base. Alinhar para um lado enfraquece um `forbid` que hoje vale; alinhar para o outro contradiz o §12.1. Falha fechada, sem vazamento: fica com o dono. Na rodada 3, o revisor de segurança sugeriu contar em `allows()` também os `forbid` da raiz para o agente avaliado como ele mesmo. Isso só estreita, e ele lê assim a "interseção" do §12.1. Mesmo assim muda o texto do §12.1 ("só para os `forbid` da base"), então continua com o dono, agora com essa opção escrita.
  - **Decisão do dono (depois do merge do #22): aceita.** `allows()` conta para o agente, avaliado como ele mesmo, todo `forbid` da raiz, além dos da base (menos o de dono). O desenho v23 atualiza o §12.1. Teste de ataque `a_root_forbid_on_agents_holds_for_a_persons_agent` (grants.rs) escrito antes, falhando sem a mudança, com prova por mutação. Consequência escrita no CHANGELOG: um `forbid` da raiz que compara `principal` com a pessoa (`unless principal in resource.approvers`) também nega o agente dela. Entra no PR `l5-release-0.2`.
  - **Revisão do PR #23 (rodada 1):** um importante de segurança. Com os `forbid` da raiz, um erro de avaliação (overflow provocado pelo `context`) deixava o agente passar: corrigido com `forbidden_for_agent`, que falha fechado (D-0021 revista), com teste de ataque antes e um controle positivo; o GET tem o caso do `forbid` simples (mesmo 404 de um Object inexistente), e o de erro de avaliação está nos testes por caminho (lista `read`, lista `owner`, Operation aninhada, agregado), todos pela mesma avaliação. O agente, avaliado como ele mesmo, deixou de herdar os grants da pessoa (já não herdava os cargos): só aperta. O `base explain`, os comentários, a rotação da `cursor_key` (três deploys) e o CHANGELOG foram corrigidos. A lista `read` e a Operation aninhada passam pela mesma `allows()` e ficam com teste como pendência; o agregado continua com `forbidden()`, mais estrito (inclui o `forbid` de dono), sem zerar grants: pendência menor.
  - **Revisão do PR #23 (rodada 2):** o revisor de segurança apontou que a lista `owner` (`forbids()`) e o agregado ainda davam ao agente os grants da pessoa, com o ataque `forbid(principal is Aprumo::Agent, ...) unless { principal in Aprumo::Group::"x" }`. O teste de ataque escrito para ele mostrou que a policy não existe: `root_policies` recusa nomear `Aprumo::Group` (`ForbiddenEntity`). Os grants só põem o principal em entidades `Group`, que só as policies da base leem, e nenhum `forbid` da base lê grupo, então não havia decisão alcançável. Mesmo assim os três caminhos zeram os grants do agente, para o CHANGELOG ("holds no group") valer em todos. Controle positivo acrescentado ao teste do `nest`. Depois, a pedido do dono, entraram os testes por caminho (lista `read`, lista `owner`, Operation aninhada), cada um com controle positivo, `forbid` simples e `forbid` com erro de avaliação, e um teste que fixa a recusa de `Aprumo::Group` nas policies da raiz.
  - **Revisão do PR #23 (rodada 3, a última):** sem bloqueador. Importante: o agregado não tinha teste do `forbid` da raiz contra o agente; entrou `a_root_forbid_holds_for_an_agent_in_an_aggregate` (controle positivo; `forbid` simples e com erro, sobre `sales.view` e sobre `order.read`), com prova por mutação no alcance e na verificação por linha. Menores corrigidos: a lista `owner` e o alcance do agregado usam também `forbidden_for_agent` (uma regra só: todo `forbid` menos o de dono); `forbidden_for_agent` é pública e responde "proibido" para quem não é agente; o texto sobre o GET foi corrigido. A verificação por linha do agregado (`ForbidChecks`) segue com o conjunto inteiro, que inclui o de dono: não muda nada (o de dono só fala de `view_own`), falha fechado.
  - **`resource in` nas policies da raiz** (segurança, menor 6): recusado, também em `is ... in` e com o `resource` dentro de outra expressão (rodada 2). Uma raiz com uma dessas policies já gravada passa a dar `ExecError::StoredPolicies` (500 relatado, com a raiz e o motivo), não um 403 mudo. Os recursos não têm pais no Cedar, então um `forbid` com `in` não valia onde quem o escreveu queria, e isso acontecia em silêncio. Por isso não fica como pendência.
  - **Filtro de lista `owner` só sobre `fields`** (segurança 3): erro de compilação, e `BadFilter` no executor para um `ReadModelMeta` escrito à mão. A conferência do executor é defesa em profundidade: pela macro, nenhum teste chega até ela.
  - **Raiz explícita nas consultas do agregado e de `list_candidates`** (isolamento 1): é defesa em profundidade. Na rodada 3, o teste da raiz espelhada e o de lista entre raízes passaram a abrir o RLS das tabelas lidas (`ALTER POLICY ... USING (true)`, só no banco do teste). Com isso, cada filtro de raiz tem prova por mutação: sem ele, as linhas de B entram em A.
  - **`#[non_exhaustive]`** (DX, menor 10): só em `Failure`. Em `ExecError`, `ReadScope` e `ListOrder`, os `match` exaustivos do executor e da rota garantem que uma variante nova seja tratada de propósito (uma recusa nova mapeada, um escopo novo decidido). Com `_`, ela cairia num ramo genérico sem aviso.
  - **Isenções do `cargo vet` do cursor** (cadeia 5): receberam `notes` com a origem e o motivo. A auditoria própria dos crates RustCrypto fica pendente.
  - **Ruleset e revisão de CODEOWNERS** (cadeia 1 e 2): são configuração do GitHub (parada 3). Já estão em "Para o dono" desde o L2. O guard passou a ver o `default-filter`, e `/.config/` entrou no CODEOWNERS; só acrescenta.
  - **Rodada 3 (a última):** ficaram no desenho (v22) a recusa do recurso dos dois lados de um `in` (§12) e o filtro da lista `owner` entre os `fields` (§10, com os filtros depois da decisão). O CHANGELOG ensina a achar as raízes afetadas antes do upgrade, passando o texto gravado por `root_policies`. O teste do Event voltou a ter um grupo na resposta, e o caso `,`/`=` virou uma segunda consulta.
  - **`actionlint`** no `release.yml` alterado: limpo. O passo novo foi simulado num Ubuntu: o artefato limpo é aceito, e o com um arquivo a mais é recusado.
- **Por quê:** R14 (o plano e o desenho decidem), R19 e R20.
- **Muda:** `executor.rs`, `executor/aggregate.rs`, `authz.rs`, `define_read_model.rs`, `routes.rs`, `openapi.rs`, `tests-guard.py`, `release.yml`, `ci.yml`, `CODEOWNERS`, `supply-chain/config.toml`, as docs e o CHANGELOG.

## D-0038 — Decisões do dono depois da 0.2.0 (2026-12-17)
- **Dúvida:** três pendências estavam com o dono: D-0001 (registrar no B1 a exceção da 0009), D-0024 (a janela da carência sem prova por mutação) e D-0030 (as três mudanças que valem na hora no agregado).
- **Decisões do dono, na sessão de 2026-12-17:**
  - **D-0001:** registrar a exceção da migração 0009 no B1 do desenho. Entra no desenho v24, como exceção nomeada, válida só para a 0009.
  - **D-0024:** aprovada uma exceção nomeada na lint para `tests/aggregates.rs`, sob CODEOWNERS, para os testes envelhecerem `changed_at` e a janela ganhar prova por mutação. Entra num PR próprio.
  - **D-0030:** estender a carência às três mudanças (selar linha, editar valor somado, remover titular), num PR próprio antes da 0.3.
- **Ordem:** este PR (verificação da 0.2.0, data do CHANGELOG, D-0001), depois D-0024, depois D-0030, depois a revisão do plano da 0.3.
- **Muda:** desenho v24 (B1); CHANGELOG (data da 0.2.0).

## D-0039 — A isenção da D-0024: um `set_config` sancionado em `tests/aggregates.rs` (2026-12-17)
- **Dúvida:** o dono aprovou "exceção nomeada em `tests/aggregates.rs` sob CODEOWNERS". Isentar o arquivo inteiro da lint ou sancionar só o comando que envelhece?
- **Opções:** pôr o arquivo em `EXEMPT_FILES`; uma entrada em `SANCTIONED` só para esse arquivo, contada uma vez; desligar gatilhos no teste.
- **Escolha:** uma entrada em `SANCTIONED`: `set_config('app.root', $1, true)`, exatamente uma vez, só em `tests/aggregates.rs`. O resto da lint continua valendo no arquivo (o teste da lint confere: duas chamadas, a mesma chamada noutro arquivo e um `DISABLE TRIGGER` junto falham). O superusuário fixa `app.root` só na transação do teste e faz `UPDATE ... changed_at = changed_at - intervalo`; as checagens de raiz continuam ligadas. `tests/aggregates.rs` e `tests/lint.rs` entram no CODEOWNERS e na conferência do `ci.yml` (só acrescenta).
- **Por quê:** decisão do dono; R1 (a exceção mais estreita que serve); R27 (testes envelhecem dados pelo dono do banco, nunca pelo app).
- **Prova por mutação:** com a janela pela metade, `the_grace_ends_exactly_at_its_bound` falha na primeira asserção; com ela dobrada, na segunda. Também com a carência 2 h mais curta ou mais longa. A prova vale para a duração da janela, com resolução de uma hora: `>` contra `>=` no limite exato difere em 1 µs e não tem teste sem relógio injetável (R27), mutante equivalente na prática.
- **Revisão:** sem bloqueador. Aplicados: `WHERE root` no `UPDATE`, intervalo em horas (o dia de `interval` segue o fuso da sessão), `GRACE_HOURS` nomeado, e os outros arquivos isentos da lint (`chain.rs`, `isolation.rs`, `schema.rs`) também sob CODEOWNERS e na conferência do `ci.yml`.
- **Muda:** `tests/lint.rs`, `tests/aggregates.rs`, `CODEOWNERS`, `ci.yml`; nada no desenho.

## D-0040 — A carência ao selar, à soma editada e ao titular removido (D-0030, 2026-12-17)
- **Dúvida:** o dono decidiu estender a carência às três mudanças que valiam na hora no agregado. Somas e titular seguem o mecanismo das dimensões; selar não: a carência não pode atrasar um `forbid`.
- **Opções:** (X) excluir a linha se o valor atual ou o de `grace` atrás proibir (o texto da D-0030): selar continua valendo na hora, não fecha o resíduo; (Y) contar a linha selada com os valores antigos durante a carência: um `forbid` deixa de valer por até 365 dias (relaxa §10, R1); (Z) a linha selada nunca conta e todo grupo em que ela cairia fica oculto até a carência passar.
- **Escolha:** Z, com o ajuste dos dois revisores:
  - registrar também as mudanças de valores somados, de atributos `access` e de Links `cedar_attr` de um tipo com agregado (sempre, mesmo sem `forbid` hoje: um pode entrar depois);
  - na consulta, o `forbid` vê a linha agora e como era `grace` atrás (atributos `access` do registro; Links de agora com cada mudança desfeita, da mais nova para a mais velha). Proibida antes: fora (dessela só depois da carência). Proibida só agora, e com titular efetivo antes: nunca conta, e oculta os grupos;
  - os grupos ocultos são os de **todo valor** que cada dimensão teve desde `2 × grace` atrás (o de `grace` atrás e cada `old_value`/`new_value` registrado desde então), em todo combo, antes de `k` e dominância. Só o valor de `grace` atrás não basta: mover a linha e selá-la logo antes de a mudança sair da carência traria o grupo velho de volta sem ela uma hora depois (ataque dos dois revisores);
  - titular removido sem outro conta para o antigo durante a carência; soma editada conta com o valor antigo.
- **Por quê:** decisão do dono (D-0030, D-0038); R1 (o `forbid` vale na hora; ocultar demais falha fechado); R7 (os resíduos ficam medidos e escritos); R19, R20, R21.
- **Revisores (Dúvida nova, dois independentes):** os dois aceitaram Z e recusaram X e Y. Os dois acharam o ataque do movimento escalonado (alto), corrigido pela união. Os outros achados viraram texto: a carência adia, não apaga (o fim dela isola a linha num grupo estático, como já valia para as dimensões); "grupo oculto" diz que uma linha dali foi selada, e quem sela pode manter grupos ocultos (disponibilidade, não confidencialidade); o que não é registrado vale na hora (policy da raiz editada; cargos, grants e agente de quem pergunta). Pendências no plano: a pessoa × o próprio agente, e o `dimension_changes` no shredding.
- **Testes de ataque (antes do código):** `sealing_a_row_hides_its_groups_during_the_grace`, `a_move_then_a_seal_never_isolates_a_row`, `unsealing_counts_only_after_the_grace`, `editing_a_sum_counts_only_after_the_grace`, `a_row_whose_seller_left_counts_for_her_during_the_grace` (substitui o teste do resíduo), `handing_a_row_to_a_forbidden_seller_hides_its_groups`; controle: `sealing_a_row_that_never_counted_hides_nothing`. O proptest ganhou selagens, somas editadas e titulares removidos no modelo puro.
- **Prova por mutação:** sem a supressão (agora: do escopo), sem a união de `2 × grace` (antes da revisão), sem o "antes" do `forbid`, sem a carência da soma, com o titular removido fora, sem registrar `access`, sem desfazer os Links, e com a linha selada sem ocultar: cada uma derruba ao menos um teste (lista no PR).
- **Muda:** desenho §10 (v24, mesmo ciclo do PR #24); `executor.rs`, `executor/aggregate.rs`; a doc da macro; `explain`; CHANGELOG (`Unreleased`). Nenhuma migração: a mesma tabela.
- **Revista na revisão do código (rodada 1, mesmo PR):**
  - *Segurança:* ocultar só os grupos do valor da linha ainda vaza: cruzar combos (um oculta `região`, outro `canal`) dá a tupla de dimensões da linha selada. Troca: com uma linha selada na carência, o **escopo inteiro** não responde grupo nenhum, em todo combo, até a carência passar (R1: falha fechado; a união de `2 × grace` saiu, porque não é mais preciso). O histórico de Links lido não tinha teto: novo `MAX_AGG_LINK_CHANGES` (5 000), além dele o 422 fixo (R6). Testes novos: devolver a linha de um vendedor proibido só conta depois da carência; soma `Qty` editada; o teto de mudanças.
  - *DX:* `graced_attrs` voltava vazio num tipo com agregado sem dimensão `access` (corrigido, teste `sealing_hides_the_total_of_an_aggregate_by_creation_alone`); `is_graced_link` passou a olhar só os Links do tipo do agregado; a doc dizia "nunca dá os valores" sem a ressalva de cruzar combos (resolvido pelo escopo inteiro).
  - *Prova por mutação (rodada 2):* sem ocultar o escopo, sem marcar o escopo selado, com o `graced_attrs` vazio de antes, sem o teto de Links, sem o "antes" do `forbid`, sem a carência da soma (`Money` e `Qty`), sem desfazer os Links e com a linha selada sem ocultar: cada uma derruba ao menos um teste. A mutação "a linha selada conta" é equivalente: com o escopo oculto ela não aparece.
  - *Para o dono (no PR):* o "estender a carência" ao selar virou "ocultar o escopo durante a carência", não "atrasar o `forbid`": atrasar relaxaria uma garantia (parada 5).

## D-0041 — Plano 0.3, revisão rodada 3 (2026-12-17)
- **Dúvida:** os três revisores do plano (usuário, atacante, executor; 12 achados cada) acharam bloqueios: worker genérico impossível (o `do` é do app), laço de handlers, atomicidade de vários `op!`, descoberta de raízes sem furar o RLS, `Authored<T>` lavando autoria, `Tainted` meio estático meio dinâmico, `deliver` como oráculo.
- **Opções:** para cada bloqueio, (a) manter o texto das rodadas 1 e 2 e deixar o problema para o marco; (b) decidir agora a forma mais restritiva que ainda deixa o recurso usável. Ficou (b) em todos (R1).
- **Escolha:** RV-19 a RV-36 no `docs/plan-0.3-reacoes.md` ("Decisões da revisão (rodada 3)"). Revêem: a RV-11 (worker vira função de biblioteca), a RV-13 (`Authored<T>` sem `From<T>` público), a RV-17 (retrato da autoridade do causer gravado já na 0.3), a D2 (sem `running`, uma linha por Event e handler, arrendamento), a D4 (lista fechada de transitórios), a D9 (destinatário só `Person`, `aprumo.inbox`), a D12 (`Tainted` estático) e os marcos (R1a/R1b, ordem nova).
- **Revisores:** os três do plano (usuário, atacante, executor) e a revisão de coerência do PR, que pediu: partição dos workers de volta (B1), arrendamento escrito, retrato no outbox e não no Event, setter que aceita `T` com autores pela união, `self` e Links estruturais limpos também para `causer`, `System` sem cargo, chave do `trust.lock` com o ponto de uso; na rodada 2: partição na policy de toda tabela de raiz (não só na `work_index`), arrendamento com `due_at`, `lease_id` e `lease` acima do timeout, grants no retrato (senão "retrato ∩ atual" relaxaria o §5), schema do outbox consolidado; na rodada 3: arrendar uma linha por vez (o arrendamento do lote vencia antes da terceira linha), fórmula exata da partição, contador que desce, `work_index` além do B1 declarada. Todos aplicados.
- **Numeração:** a D-0040 é do branch `d0030-grace` (PR aberto junto).
- **Por quê:** R1 (alvo e entrega só com valor limpo; fora disso `skipped`), R2/R7 (`deliver` não diferencia ilegível), R9 (papel do worker sem `BYPASSRLS`, índice sem payload), R10 (formatos versionados, migração nova), R13/R18 (`WorkerSettings` sem `Default`), R14 (`MAX_HANDLER_DEPTH`, `MAX_EFFECTS_PER_RUN`, `MAX_PENDING_PER_ROOT`, `PARTITION_COUNT`, `MAX_SNAPSHOT_GRANTS`, `OUTBOX_RETENTION`), R16 (ciclo recusado com o caminho), R27 (domínio `aprumo/handler-input/v1`).
- **Rodadas:** esta é a terceira e última (`docs/roadmap.md`). O que sobrar vira achado de marco, não nova rodada.
- **Muda:** só o plano. O desenho muda no PR de cada marco (R30), com dois revisores onde tocar papel, `GRANT` ou policy.

## D-0042 — `triggers` omitido vale `[]`; exatidão conferida no `catalog!` (2026-12-17)
- **Dúvida:** o plano pede `triggers` exato e transitivo. Exigir `triggers: []` em toda Operation sem handler? Conferir onde: no `define_operation!` ou no `catalog!`?
- **Opções:** (a) obrigatório sempre; (b) omitido vale `[]`, e o `catalog!` acusa o que falta; conferir (c) na Operation, que não conhece os handlers listados, ou (d) no `catalog!`, que conhece todos.
- **Escolha:** (b) e (d). Omitido é `[]`; o `catalog!` acusa handler faltando, sobrando ou não listado, com a lista a colar e "run `base fix`", e o erro aponta a Operation na lista `operations:`. A ordem não importa. A Operation só confere, localmente, que cada nome é um handler (`<h as Handler>::META`).
- **Por quê:** R1 (a omissão não esconde nada: o `catalog!` a recusa quando há handler); exigir `[]` em todo app sem handlers só faria barulho (bank inteiro). Localidade (o erro diz o que escrever na Operation).
- **D8 ("`base check` com `triggers` desatualizado: falha"):** vale porque o app não compila (o `base check` roda do binário do app, que linka a lib); conferido no `examples/sales`.
- **Muda:** `define_operation.rs`, `catalog.rs`, `handler.rs` (`triggers_mismatch`), desenho v25 §5.

## D-0043 — Tipos de Event que uma Operation gera: aproximação por cima, com aninhadas (2026-12-17)
- **Dúvida:** o executor grava `<tipo>.<op>`, e por Object `<Tipo>.created`, `<Tipo>.<mudança>` ou `<Tipo>.updated`, e por Link `<L>.created/removed`. Qual conjunto a macro usa para `triggers`, `on` desconhecido e ciclos, sem rodar o `apply`?
- **Opções:** (a) o conjunto exato (impossível sem rodar); (b) por cima: o próprio Event; `created` ou `updated` de `self`; cada escrita nomeada `m.s` como `M.s` e `M.updated`; `link(L)`/`unlink(L)`; e, até `MAX_NESTING_DEPTH = 4`, o que as Operations aninhadas geram (sem o Event próprio delas, RV-24).
- **Escolha:** (b). `on` é sensível a maiúsculas; minúscula é Operation. O `self` do handler é o Object da Operation, o Object mudado, ou a ponta `from` do Link (trait `Subject`). Um `on` que nenhuma Operation listada gera recusa, sugerindo o mais próximo (Levenshtein). Ciclo: busca em largura de Operation a handler a `op!`, com o caminho na mensagem.
- **Por quê:** R1 (por cima: um handler pode ficar em `triggers` sem acordar, nunca acordar sem estar). R16 (ciclo com o caminho). O `explain` mostra a lista, marcada como aproximação.
- **Prova por mutação:** cortar a recursão nas aninhadas não derruba teste: hoje uma Operation aninhada não tem `uses` nem `create` (`nestable`), então só gera `<Tipo>.<op>` e `<Tipo>.updated`, que a de fora já conta pelo modo de escrita. Mutante equivalente; a recursão fica para quando a aninhada puder mais.
- **Muda:** `decl.rs` (`EventKind`, `OperationMeta.kinds/event`), `handler.rs`, `define_operation.rs`, `define_type.rs`, `define_link.rs`, `explain.rs`.

## D-0044 — `system`: `ops` exato, sem estrutural nem `sensitive`, com `System` em `callers` (2026-12-17)
- **Dúvida:** o que é "estrutural" para o teto de um handler `system`, e o que mais o teto exige?
- **Opções:** estrutural só por Link estrutural criado/removido; ou também quem escreve Object com atributo `access` e quem escreve por Operation aninhada estrutural.
- **Escolha:** a segunda (por cima). Cada entrada de `ops` é chamada por algum `op!` e cada `op!` está em `ops` (exato nos dois sentidos); nenhuma é `sensitive` nem estrutural; cada uma tem `System` em `callers`; `owner` é cargo listado. `causer` não chama Operation `sensitive`. `op!` sem `input` usa `<Tipo><Op>Input {}`; o tipo do alvo é conferido contra o da Operation (`AsHandle<'b, Object = T>` em `Scope::call`, desde a D-0048).
- **Por quê:** R1 (um `system` nunca muda quem pode o quê na 0.3); RV-25.
- **Muda:** `define_handler.rs`, `define_operation.rs` (`structural`, `system`), `define_link.rs` (`structural`).

## D-0045 — Alvos do handler e o que o `do` aceita (2026-12-17)
- **Dúvida:** sem `Tainted` (R4), que caminhos um handler lê? E como garantir que todo `op!` é visto na compilação?
- **Opções:** caminhos do `define_operation!`; ou só `self` e `self.links(L).to` por Link estrutural (`parent`, `member_of`, `grant`, `cedar_attr`), com `read`/`reference`.
- **Escolha:** a segunda. `o.links(L).to` com `o` sendo o alvo `self` vale como `self.links(L).to`. `read` numa ponta principal não compila. O `do` só aceita `guard!(cond)?` e `op!(...)`; outra macro (que poderia esconder chamadas) e nomes `__aprumo*` não compilam. `guard!` falso termina sem efeito (`skipped`, não é erro).
- **Por quê:** R1 (valor limpo só de `self` e de Links estruturais, RV-14/RV-27); outros caminhos chegam com `Tainted` no R4.
- **Muda:** `define_handler.rs`, `handler.rs`; desenho v25 §5 e receitas §14 (sintaxe com `uses` e `|ev, ...|`; `send_sefaz` em `invoice.issue`, pois `Invoice.issued` não é tipo que a base gere).

## D-0046 — Nomes da base reservados (2026-12-17)
- **Dúvida:** quais nomes o app não pode usar?
- **Escolha:** qualquer nome que comece com `aprumo` (sem distinguir maiúsculas) em tipos, Links, Operations, cargos e grupos, read models e grupos, handlers e grupos de permissões e grants; e as Operations da base (`role.give`, `role.take`, `grant.renounce`, `identity.add`, `identity.remove`, `delegation.give`, `delegation.take`). `on: aprumo.*` e `Tick` (R2) não compilam no handler.
- **Por quê:** R1; os Events `aprumo.*` e a fila de handlers são da base.
- **Muda:** `decl.rs` (`BASE_OPERATIONS`, `base_name_taken`), `catalog.rs`, `define_handler.rs`.

## D-0047 — `base fix` lê só o fonte, e há um binário `base-fix` (2026-12-17)
- **Dúvida:** com `triggers` desatualizado o app não compila, e com ele o binário `base` do app. Como o `base fix` roda?
- **Opções:** (a) só `base fix` no binário do app; (b) também um binário `base-fix` no `aprumo-cli`, que não depende do app.
- **Escolha:** (b). `aprumo_cli::fix` lê o fonte com `syn` (feature `span-locations` do `proc-macro2`, já dependência: nenhuma dependência nova, R24), refaz a mesma aproximação da D-0043 sintaticamente, pega os handlers na ordem do `catalog!`, e troca só o `[...]` de `triggers` (ou insere a entrada antes do primeiro `check`/`apply`, ou depois do cabeçalho). Comentários e código fora da lista ficam. Arquivo que não é Rust é relatado e não muda; módulos `#[cfg(test)]` são ignorados. Conferido no `examples/sales`: apagar os `triggers`, o build falha; `base-fix` os reescreve idênticos.
- **Por quê:** RV-34; localidade (o erro diz `run base fix`).
- **Muda:** `aprumo-cli` (`fix.rs`, `src/bin/base-fix.rs`, `lib.rs`, `Cargo.toml`).

## D-0048 — Revisão 1 do R1a: o `do` só chama pelo `op!` (2026-12-17)
- **Dúvida:** os revisores mostraram que o `do` alcançava o registro de chamadas com `r#__aprumo_calls`, e que um alvo ou um `Id` podiam ser inventados (`impl HandlerTarget` próprio; `Id(7)` no input). Conferir pelo texto ou pelo compilador?
- **Opções:** (a) mais conferências de texto na macro; (b) tipos que o compilador confere.
- **Escolha:** os dois, com (b) como garantia. Texto: `__aprumo*` recusado também cru (`unraw`). Compilador: os locais gerados têm span `mixed_site` (higiene: um nome do app nunca os alcança); handles são tipos da `aprumo` (`Handle<'b, T, Read|Reference>`, `Handles`), feitos só por `Scope<'b>`, que só existe dentro de `HandlerContext::enter` com uma marca `'b` invariante e nova a cada execução; `AsHandle` e `IntoField` são selados; o input do `op!` é escrito como `<Tipo><Op>Input { campo: valor }` e cada valor passa por `Scope::field`, que só aceita `Id` de `HandleId<'b>` (de `.id()` de um alvo). Um handle feito sobre Objects inventados, num `Scope` próprio, tem outra marca e não compila no `op!` da execução.
- **Também:** `guard!` sem `?` e `op!` que não termina o bloco nem tem `?` não compilam; `owner` de `system` precisa ter o grupo de cada Operation de `ops` (conferido no `catalog!`); `HandlerEvent.at: EventAt` (`Seq`, `#[non_exhaustive]`, para o `Tick` do R2); `base fix` sai com erro quando não lê um arquivo; handlers com o mesmo nome dizem qual (defesa: o `catalog!` já recusa alias e repetição, então não há teste que chegue lá).
- **Por quê:** R1 (o compilador confere, não o texto); desenho §4 (macros protegem contra erro; o worker reconfere cada `Call` no R1b, pendência no plano).
- **Prova por mutação:** cada conferência nova desligada derruba um caso; a higiene sozinha não, porque o texto (`__aprumo*`) recusa antes: são duas camadas de propósito.
- **Muda:** `handler.rs`, `define_handler.rs`, `catalog.rs`, `fix.rs`; desenho v25 §5; plano (pendências do R1b).

## D-0049 — Revisão 2 do R1a: o tipo do `op!`, posições do `op!` e `base fix` que não escreve pela metade (2026-12-17)
- **Dúvida:** um `use` dentro do `do` (`use crate::{Invoice as Order, ...}`) fazia o `op!` chamar outro tipo que o conferido no módulo. Como amarrar os dois? E onde um `op!` sem `?` pode ficar sem engolir o `Result`?
- **Escolha:**
  - O `define_handler!` grava, no nível do módulo, `__aprumo_calls_<handler>` com o caminho do tipo de cada `op!`; cada `op!` tem uma asserção constante de que o tipo que ele resolve no `do` é o mesmo. Nomes `__aprumo*` são recusados no `do` (sem distinguir maiúsculas), então ninguém sombreia essa constante.
  - Todos os locais gerados (`__aprumo_cx`, `__aprumo_calls`, `__aprumo_scope`, `'__aprumo_b`) têm span `mixed_site`; atributos (`#[...]`) no `do` não compilam (uma macro de atributo escreveria código não visto). `Scope::{one, all, call, field}` ficam `#[doc(hidden)]`, e `one`/`all` conferem nome e tipo do alvo contra o `uses` declarado (`HandlerContext::enter` recebe os `Target`s; erro `HandlerStop::WrongTarget`).
  - `op!` sem `?` só fecha um bloco `{}` do `do` (o corpo da closure, ou um bloco que não é valor): dentro de `()`/`[]` e em `let _ = { .. }` não compila. Isso é só ajuda; a garantia vem da falha que gruda (revisão 3, abaixo), que não depende da sintaxe (`if`/`match` como valor, bloco rotulado, closure).
  - `enter` descarta as chamadas registradas quando o `do` termina em erro: uma execução pede todas ou nenhuma.
  - `OperationMeta.structural` passa a `Option<Structural>` (`Link`, `Access { ty, attr }`, `Nested`), e a mensagem do `system` nomeia o Link, o atributo ou a Operation.
  - `base fix` não escreve nada quando não lê um arquivo ou uma declaração (`define_operation!`/`define_handler!` que não entende, com arquivo e nome), e sai com erro.
- **Por quê:** R1 (o compilador amarra o que roda ao que foi conferido); localidade (a mensagem diz o porquê).
- **Prova por mutação:** ver o diário; a higiene sozinha continua coberta pela recusa de `__aprumo*` antes dela.
- **Muda:** `handler.rs`, `decl.rs`, `define_handler.rs`, `define_operation.rs`, `fix.rs`; plano (pendências do R1b).

## D-0050 — Revisão 3 do R1a: `op!` dentro de `op!`, falha que gruda e o `catalog!` sem `handlers` (2026-12-17)
- **Dúvida:** o índice de um `op!` era tomado antes de reescrever seus argumentos; um `op!` dentro do alvo ou de um campo da entrada ganhava o mesmo índice, e a asserção do de fora conferia o tipo do de dentro (com `use crate::{Invoice as Order, ..}`, rodava `Invoice.purge`, sensível). E o `Result` de `op!`/`guard!` ainda podia ser descartado por sintaxe que a macro não segue (bloco rotulado, closure, `if`/`match` como valor). Por fim, `base fix` lia um `catalog!` sem `handlers` como "todos os handlers" e escrevia o `triggers` que o `catalog!` recusa.
- **Escolha (a mais restritiva, R1):**
  - Nenhum `op!` nem `guard!` dentro dos argumentos de `op!` nem de `guard!` (erro de compilação); o índice é a posição em que o `op!` entra na lista, depois de lidos seus argumentos.
  - Falha que gruda: `guard!` passa pelo `Scope` (`scope.guard(cond)`), e `guard`, `call`, `one` e `all` gravam o primeiro erro da execução; `enter` devolve esse erro e descarta todas as chamadas mesmo quando o `do` devolve `Ok`. `async` no `do` não compila (um `op!` num futuro que nunca roda). Closures continuam aceitas: chamadas, contam; com erro, a falha gruda.
  - `one`/`all` conferem também o modo (`read` só quando o `uses` diz `read`), e `HandlerStop::WrongTarget` diz tipo e modo declarados e pedidos.
  - `base fix`: `catalog!` sem `handlers` ⇒ nenhum handler; `handlers` que não é lista, `catalog!` ilegível ou mais de um `catalog!` ⇒ ilegível (não escreve nada); `triggers` que não é lista ⇒ ilegível; cada motivo diz o que faltou (sem `on`, `on` com três partes, cabeçalho) e nunca mostra nome vazio; quando falha, não imprime as listas.
- **Por quê:** R1; a garantia não depende de a macro reconhecer toda forma de descartar um valor.
- **Prova por mutação:** ver o diário.
- **Muda:** `handler.rs`, `define_handler.rs`, `fix.rs`; plano (pendência do `if` como valor removida).

## D-0051 — O job `perf` mede o build de produção (2026-12-17)
- **Dúvida:** `the_most_forbid_evaluations_stay_fast` passou a falhar às vezes no CI (1 207 a 1 610 ms contra o teto de 1,5 s), inclusive na `main` sem mudança no agregado. Teste instável que persiste é bug (`docs/autonomia.md`).
- **Opções:** (a) subir o teto; (b) otimizar o código do framework no perfil `dev` (`opt-level` por pacote); (c) rodar o job `perf` em `--release`.
- **Escolha:** (c). O teto (R22) existe para ficar bem abaixo do `transaction_timeout` de 5 s em produção, que roda em release; no `dev` o próprio framework fica sem otimização e o tempo medido não é o de produção. Local: 955 ms no `dev`, 261 ms em release, para o mesmo teste. O teto continua 1,5 s; nenhum teto mudou.
- **Por quê:** R22 (teto sobre o que roda), R1 (o teto fica igual, não afrouxa), autonomia ("teste instável: ache a causa").
- **Verificação:** os 10 testes `#[ignore]` de `aprumo-postgres` em release, localmente: todos passam (o maior agregado, 377 ms; a página no teto de varredura, 418 ms).
- **Revisão:** segurança aprovou; DX pediu que a corrida longa não perca guardas. O passo liga `overflow-checks` e `debug_assertions` no perfil `release` padrão do Cargo, de modo que as equivalências de 2 000 casos seguem guardando o que guardavam no `dev`. Custo medido: nenhum relevante (272 ms no teste das 5 000 avaliações).
- **Linha de base em release** (local, para uma regressão grande ficar visível): agregado de 50 000 linhas 245 ms, com `forbid` em cada linha 397 ms, 5 000 avaliações 272 ms, página no teto de varredura 449 ms. A folga até 1,5 s cresceu (antes ~955 ms no `dev`); um teto próprio mais apertado para release fica como pendência da revisão final da 0.3 (R14), não aqui.
- **Muda:** `.github/workflows/ci.yml` (job `perf`).

## D-0052 — R1b: outbox, `work_index` e papéis de worker por partição (2026-12-17)
- **Dúvida:** como ligar a RV-20/RV-21 ao esquema e quanto do worker o banco garante sozinho.
- **Escolha:**
  - Migração 0012: `aprumo.outbox` com as colunas da RV-20 e mais `kind`, `subject` (o Object que vira `self`), `reason` (código, nunca valor) e `finished_at` (para a retenção); `CHECK` de `event_seq` xor `tick_at` e de `finished_at` só fora de `pending`. `aprumo.work_index(root, partition, next_due, pending)`, com `partition` gerada por `aprumo.partition_of(root)` (IMMUTABLE, 8 primeiros bytes de SHA-256 de `uuid_send(root)` sem sinal, big-endian, mod 4), vetor fixo conferido no fim da migração e em teste unitário do Rust.
  - Papéis: `aprumo_worker` (NOLOGIN) membro de `aprumo_app` com `INHERIT TRUE, SET FALSE`; `aprumo_worker_0..3` (LOGIN) membros do grupo do mesmo jeito; nenhum `BYPASSRLS`; os mesmos 5 s por `ALTER ROLE`; `RESET ALL` e limpeza de associações soltas como na 0001. Policy restritiva `worker_partition` em toda tabela de raiz (e em `roots` pelo `id`); `worker_discovery` só `SELECT` na `work_index`, sem `app.root`.
  - A justiça: `run_round` visita as raízes da partição por `next_due` e roda até `batch` (≤ `MAX_BATCH_PER_ROOT`) linhas de cada; o teste de desempenho (`#[ignore]`, release) mede uma linha da raiz C atrás de 10 000 na A, mesma partição, com teto escrito de 10 s.
  - O contador `pending` sobe na `INSERT ... ON CONFLICT DO UPDATE ... WHERE pending + n <= MAX` (a trava da linha da `work_index` serializa as Operations que geram linhas numa raiz) e desce na transação que tira a linha de `pending`.
- **Por quê:** RV-20/21/22; B1 ("fila global só com `(raiz, id)`", agora com `next_due` e contador, escrito no desenho, R30).
- **Prova por mutação:** policy de partição em `objects` desligada derruba o teste de outra partição; `worker_discovery` desligada (`false`) derruba o de leitura sem `app.root`; a restritiva da `work_index` sozinha sobrevive porque a `worker_discovery` já filtra pela partição (duas camadas de propósito; as duas desligadas, o teste cai).
- **Muda:** migração 0012, `lib.rs` (`BASE_GRANTS`, `WORKER_GROUP`), lint (`SANCTIONED` da 0012), harness de testes, desenho v26 B1.

## D-0053 — R1b: o que a Operation grava no outbox e quando a linha nasce morta (2026-12-17)
- **Escolha:**
  - Passo 10 do executor, na mesma transação: uma linha por (Event, handler) cujo `on` casa com o `kind`; o `self` é o Object da Operation, o Object escrito ou a ponta `from` do Link.
  - `depth` = do pai + 1 (1 para quem chama de fora). Nasce `dead`, com o Event `aprumo.handler.dead`, acima de `MAX_HANDLER_DEPTH`, para `causer` cujo causer é `System` (`system_causer`) e com retrato acima de `MAX_SNAPSHOT_GRANTS` (`snapshot_too_large`). Linhas mortas não contam no `pending`.
  - Retrato v1: `{"v":1,"actor":{...},"groups":[...],"grants":[ids],"delegation":null|[...]}`; para `system`, só `v` e `actor`.
  - Acima de `MAX_PENDING_PER_ROOT`, a Operation inteira é recusada (`ExecError::TooManyPending`, 429 `{"error":"too_many_pending"}` fixo, igual byte a byte); dentro de um handler, é falha definitiva.
  - Compilação (S7): o `catalog!` recusa `system` que chama Operation que acorda `causer` (`system_wakes_causer`); o worker repete a recusa (a linha nasce `dead`).
  - **Divergência do plano (revisão 1 do R1b, R1):** o plano pede recusar a ligação "Operation só chamada por `system`"; a recusa do `catalog!` vale para toda Operation chamada por um `system` que acorda um `causer`, mesmo que pessoas também a chamem. É mais larga (recusa catálogos que o plano aceitaria), e fica assim por ser a opção restritiva: a linha que um `system` acordaria nasceria `dead` de qualquer forma, e a recusa na compilação mostra isso antes. Afrouxar fica para quando a 0.4 der autoridade à base (confirmação).
- **Por quê:** RV-22/23/26, S7.
- **Prova por mutação:** teto de profundidade, teto de pendentes e `system_causer` desligados derrubam cada um o seu teste.
- **Muda:** `executor.rs` (`run` → `run` + `run_in`, passo 10), `executor/handler.rs`, `handler.rs`, `catalog.rs`, desenho v26 §5.

## D-0054 — R1b: arrendamento, uma transação por linha e falhas (2026-12-17)
- **Escolha:**
  - `lease` num commit próprio: CTE `FOR UPDATE SKIP LOCKED` da linha mais antiga vencida e sem arrendamento vivo; tentativa +1, `leased_until`, `lease_id` novo e `due_at` já com a espera `RETRY_BASE·2^(n−1)`. Passou de `max_attempts`, morre ali (`max_attempts`) com o Event.
  - `work`: `begin_root`, a trava de associação como primeiro comando (exclusiva só quando alguma Operation de `calls` dá ou tira associação), a linha de novo só com o nosso `lease_id` e arrendamento vivo (`FOR UPDATE`); senão a rodada é `lost`.
  - Falha transitória (40001, 40P01, 57014, 25P04): a linha volta (`leased_until` nulo) e espera o `due_at`. Conexão perdida: o worker para; o arrendamento acaba sozinho. Qualquer outra: rollback de tudo e `dead` numa transação própria, com o Event.
  - `do` numa thread própria com `DO_TIME_LIMIT` (1 s): estouro ⇒ `dead` (`do_timeout`), pânico ⇒ `dead` (`do_panicked`), não transitórios (repetir não ajuda). A thread que não acaba fica contada; com `MAX_STUCK_RUNS` presas o worker para (`TooManyStuck`) para o processo ser reiniciado.
  - `WorkerSettings::new(batch, interval, lease, max_attempts, partition) -> Result`, sem `Default`; `run_pending(client, executor, settings, root)` recebe as configurações (desvio da assinatura da RV-19, que não as tinha; R13) e `run_round` é pública.
- **Prova por mutação:** `max_attempts` desligado e a reconferência do arrendamento (`lease_id`, `FOR UPDATE`) desligada derrubam seus testes.
- **Muda:** `worker.rs`.

## D-0055 — R1b: autoridade na hora do disparo (2026-12-17)
- **Escolha:**
  - `causer`: o principal do retrato; cargos de hoje cujos grupos estão todos no retrato; grants de hoje filtrados pelos ids do retrato (`Authority.grants`); delegação diferente da do retrato ⇒ `dead` (`delegation_changed`). As policies da raiz valem as de agora (o retrato cobre cargos, grants e delegação).
  - `system`: o principal `System` próprio da raiz (`roles::system_principal`, criado no `create_root` e, nas raízes antigas, na primeira execução: `ensure_system`), agindo como agente do cargo `owner` (`on_behalf_of` = o cargo), com os grupos dele e nenhum grant.
  - O `uses` é relido e travado (compartilhado, ordem canônica, ancestrais inclusos) e resolvido de novo; alvo inexistente ou ilegível ⇒ `skipped` (RV-3, um caso só); efeito recusado ⇒ `dead` (`denied`, `invariant`, ...). Alvos só `self` e Links estruturais (RV-36); outro formato num `HandlerRun` escrito à mão ⇒ `dead` (`target_shape`).
- **Prova por mutação:** o teste de quem perdeu o cargo cai quando o efeito não é reautorizado (coberto pelo executor comum).
- **Muda:** `executor/handler.rs`, `roles.rs`, `executor.rs` (`Authority.grants`).

## D-0056 — R1b: reconferência de cada `Call` e chaves da base (2026-12-17)
- **Escolha:**
  - Antes de qualquer efeito, cada `Call` é conferida: índice dentro de `calls` (`call_outside_calls`), mesma Operation de `calls[index]` (`call_swapped`), listada (`call_unlisted`), dentro de `ops` (`call_outside_ops`), não estrutural para `system` (`call_structural`), não `sensitive` (`call_sensitive`), não `creates` (`call_creates`), alvo lido pelo handler (`call_target`) e entrada com exatamente os campos declarados e só ids de alvos lidos (`call_input`). Roda o `Runnable` do catálogo, nunca o da `Call`. Até `MAX_EFFECTS_PER_RUN`; tudo ou nada.
  - Chave: `aprumo/handler/v1:` + hex(SHA-256 de raiz, `seq`, handler, índice, iteração, alvo, cada um com prefixo de tamanho), 82 caracteres; corpo: SHA-256 com domínio `aprumo/handler-input/v1`. O executor recusa chave `aprumo/...` de quem chama (`BadIdempotencyKey`); o HTTP também (400, mesmo corpo da chave malformada).
  - As chaves `aprumo/` duram `OUTBOX_RETENTION` (30 dias): `claim` reusa só depois disso e `sweep_idempotency` só apaga depois disso; `sweep_outbox` (papel de shredding) apaga linhas `done`/`skipped` mais velhas que isso.
  - Testes envelhecem e envenenam linhas pelo papel do app, com `app.root` (`begin_root`), sem nova exceção na lint.
- **Prova por mutação:** (corrigida na revisão 1 do R1b: a primeira versão dizia "cada conferência", mas `call_unlisted`, `call_creates`, `call_target` e `call_input` não tinham teste; ganharam no `more_hand_written_runs_die_with_their_precise_reason`, e cada uma, desligada, derruba esse teste; ver D-0059) as conferências `call_outside_calls`, `call_swapped`, `call_sensitive`, `call_structural` e `call_outside_ops` desligadas derrubam o teste dos `HandlerRun` escritos à mão; a chave desligada (`None`) derruba o da repetição; a recusa de `aprumo/` no executor derruba o seu; a do HTTP sozinha sobrevive porque o executor também recusa (duas camadas; as duas desligadas, cai); a retenção das chaves desligada derruba o teste de retenção.
- **Muda:** `worker.rs`, `executor.rs`, `routes.rs`, `openapi.rs`, desenho v26 §11.

## D-0057 — R1b, parte 2: `aprumo.handler.retry`, o worker do exemplo e a policy de partição por consulta (2026-12-17)
- **Escolha:**
  - `Executor::retry_handler(client, root, caller, row)`: passo estrutural (pessoa no grupo `role_admin`, step-up, trava de associação exclusiva), uma linha `dead` por chamada de volta a `pending` (tentativas do zero, vence agora, contador +1 com o teto, Event `aprumo.handler.retry` com handler e id da linha). Linha nascida morta (`too_deep`, `system_causer`, `snapshot_too_large`, `snapshot_missing`) é recusada (`Conflict`): repetir não muda nada. Sem rota HTTP por enquanto (a API de admin dos handlers vem com o feed da 0.7).
  - A policy restritiva de partição confere a partição do `app.root` (subselects que viram InitPlan, uma vez por consulta), não a de cada linha: a permissiva já exige `root = app.root`, então o efeito é o mesmo, e o SHA-256 por linha lida deixava a rodada de 51 linhas atrás de 10 000 em ~10 s (agora ~2 s em debug). Na `work_index`, a coluna gerada `partition`. Índice `outbox_pending` com `id` (a ordem do arrendamento).
  - `examples/sales/examples/worker.rs`: cria e apaga um banco próprio com `APRUMO_TEST_DATABASE_URL`, migra, dá senha da execução ao app e ao worker da partição da raiz, faz um pedido grande e roda `run_pending`; falha se a linha não terminar `done`. Roda no job `test` da CI (sem segredo novo, sem permissão nova). README ganha o passo "rodar o worker".
- **Prova por mutação:** recusa da linha nascida morta desligada e a conferência de admin trocada por `begin_root` derrubam o teste do `retry`; a policy de partição (forma nova) desligada derruba o teste de outra partição.
- **Muda:** `executor/handler.rs`, migração 0012, `tests/worker.rs`, `examples/sales/examples/worker.rs`, `ci.yml`, README, desenho v26 §5.

## D-0058 — Revisão 1 do R1b: `context.via` e o elo do efeito de um handler com a sua causa (2026-12-17)
- **Dúvida:** a RV-26 pede que uma policy da raiz distinga a execução de um handler de uma chamada direta, e o Event da Operation que um handler roda saía com `origin = direct` e sem causa. O desenho não definia nem o atributo nem o elo.
- **Escolha:**
  - Todo pedido ao Cedar tem `context.via` (`String`, obrigatório no schema de toda action): `"handler"` quando o worker roda a Operation (o `Scope` do executor põe por último, por cima de qualquer atributo declarado), `"direct"` em qualquer outro caso (o `Authorizer` preenche quando falta). Assim uma policy com `context.via` nunca dá erro de avaliação numa chamada direta (D-0037 continua valendo: um erro de avaliação falharia fechado, mas aqui nem há erro). `via` é nome da base: `define_operation!` recusa um atributo de `context` com esse nome (trybuild `operation_context_via`), e `Catalog::check` recusa o mesmo num catálogo feito à mão (`CatalogError::Reserved`).
  - Um `self` recusado por uma policy continua `NotFound` (desenho §12), também para o handler: a linha morre com `not_found`.
  - O elo: a `cause` da cadeia (§B4) precisa apontar para um Event de Operation sem causa, então não serve para o efeito de um handler (que pode estar a vários níveis). O Event da Operation que um handler roda ganha dois campos da base, `aprumo.handler` (o nome) e `aprumo.cause` (o `seq` do Event que acordou a linha). Nenhum input tem ponto no nome, então não há colisão. `origin` continua `direct` (o enum não tem `handler`, e mudar o formato do Event é maior que este marco); fica como pendência do plano.
- **Por quê:** RV-26; R1 (sempre presente e fixo é o mais restritivo: nada de atributo opcional que a policy precise testar com `has`).
- **Prova por mutação:** o executor pondo sempre `"direct"` derruba `a_root_policy_tells_a_handler_run_from_a_direct_call`; o `Authorizer` preenchendo `"handler"` por padrão derruba `a_request_says_how_it_came_and_says_direct_unless_told` (só ele: no executor o `Scope` sempre diz, duas camadas); a recusa do `Catalog::check` desligada derruba `no_operation_declares_the_bases_via`; os campos desligados derrubam `a_handlers_effect_names_its_handler_and_its_cause`.
- **Muda:** `authz.rs`, `catalog.rs`, `define_operation.rs`, `executor.rs`, `executor/handler.rs`, desenho v26 §5 e §7.

## D-0059 — Revisão 1 do R1b: execuções presas, falhas do worker e motivos precisos (2026-12-17)
- **Dúvida:** a revisão mostrou que `TooManyStuck` nunca era devolvido: depois de `MAX_STUCK_RUNS` presas, toda linha seguinte (de qualquer raiz da partição) morria `do_stuck`, uma negação de serviço entre raízes. E várias falhas do worker (no `finish`, no `commit`, linha malformada, handler desconhecido) paravam o worker ou matavam a linha sem motivo preciso.
- **Escolha:**
  - Antes de cada arrendamento, `STUCK >= MAX_STUCK_RUNS` ⇒ `Err(TooManyStuck)`, sem arrendar nem matar nada. Se o teto é atingido no meio de uma linha (outra rodada no mesmo processo), a linha é devolvida (`Release`: `leased_until` nulo, a tentativa já contada) e a rodada segue para a checagem seguinte. O contador e a thread disputam um estado atômico compartilhado (`RUNNING → FINISHED` pela thread, `RUNNING → ABANDONED` pelo worker no estouro, por `compare_exchange`): só quem vence conta ou desconta, sem corrida.
  - Toda falha dentro da transação da linha, inclusive `finish`, `one_less_pending` e `commit`, passa pela mesma classificação: transitória ⇒ devolve; conexão ⇒ o worker para; definitiva ⇒ `dead` com o código dela.
  - Códigos precisos: `storage_<SQLSTATE>`, um por variante de `ExecError`, sem "pega tudo"; `target_missing`, `target_changed`, `target_unreadable` (os três `skipped`) separados de `target_type`, `target_shape` e `too_many_reads` (`dead`); `do_wrong_target`, `do_not_an_operation`, `do_input`, `too_many_effects`. `WrongLogin` e os `SettingsError` dizem o valor recusado.
  - Linha arrendada sem `event_seq` (só um `Tick`, que esta release não grava, ou dado corrompido): `dead` com `malformed_row` na própria transação do arrendamento, com Event e contador, e o worker segue.
  - Handler que este binário não conhece (deploy em andamento) e falha ao criar a thread do `do`: a linha volta (transitório), não morre.
  - Teto de `op!` por execução também no `Scope::call` (`MAX_CALLS_PER_RUN` = 64, `HandlerStop::TooManyCalls`): a 65ª chamada para o `do` na hora, sem acumular. O worker mantém a sua conferência (`MAX_EFFECTS_PER_RUN`, o mesmo número).
- **Por quê:** R1 (a linha alheia nunca paga pela presa); R13 (o que o código faz é o que o relatório diz).
- **Prova por mutação:** a checagem antes do arrendamento desligada derruba `too_many_stuck_runs_stop_the_worker_and_kill_no_other_row`; a do meio da linha sobrevive sozinha (a de antes a cobre) e cai com as duas desligadas; o teto do `op!` e o do worker sobrevivem cada um sozinho (duas camadas) e caem juntos; `call_unlisted`, `call_creates`, `call_target`, `call_input` e as duas formas de `target_shape` (origem e passo) desligadas derrubam `more_hand_written_runs_die_with_their_precise_reason`; a linha malformada aceita derruba `a_malformed_row_dies_alone`. A disputa do estado atômico não tem teste determinístico (precisaria parar a thread num ponto exato): fica justificada no código.
- **Muda:** `worker.rs`, `handler.rs`, `executor/handler.rs`.

## D-0060 — Revisão 1 do R1b: ler as linhas mortas, autoridade do handler e resíduos (2026-12-17)
- **Escolha:**
  - `Executor::dead_handler_rows(client, root, caller)`: as `MAX_DEAD_ROWS` (100) linhas `dead` mais novas (id, handler, `seq` do Event, motivo, tentativas, se nasceu morta), com o mesmo portão do `retry_handler`: pessoa de `role_admin` **com step-up**. A RV-12 dizia `role_admin` "sem `sensitive`"; o step-up é mais estrito (R1): as linhas dizem que handlers de quem falharam, e o `retry` muda o que a base faz por alguém. Sem rota HTTP (feed da 0.7).
  - Alvo que o handler só referencia chega ao `do` sem atributos (`reference` nunca mostra valores), mesmo que a base os tenha lido para autorizar. Pela API tipada do `do` os atributos já não aparecem; isto é defesa em profundidade, sem teste que alcance.
  - Um principal `System` só: o `create_root` passa a assinar como `roles::system_principal()` (o mesmo do handler `system`), não o `System` de id 0. Evita dois "a base" diferentes no histórico de uma raiz (RV-25).
  - Testes novos da autoridade (RV-25/26): grant ganho depois do Event não vale (`authority.grants = Some(..)` trocado por `None` derruba o teste), cargo ganho depois não vale (o `retain` desligado derruba), delegação mudada mata a linha do agente (`delegation_changed`; a conferência desligada derruba), `system` com `owner` sem o grupo morre `denied` (o `owner` com um cargo a mais derruba), e alvo sumido, ilegível ou `guard!` falso dão `skipped`.
  - Resíduos (R7, no plano): `aprumo_worker` herda tudo de `aprumo_app` (inclusive inserir em `identities` e `roots`), limitado só pela policy de partição; linhas que nascem mortas não têm teto próprio nem retenção (só `done`/`skipped` são varridas).
- **Prova por mutação:** o portão trocado por `begin_root` derruba o teste do `retry` (que agora lê as linhas mortas); as demais na lista acima.
- **Muda:** `executor/handler.rs`, `roles.rs`, `tests/worker.rs`, `examples/sales/examples/worker.rs`.

## D-0061 — R2: fusos pelo Postgres, tempo em microssegundos (2026-12-18)
- **Dúvida:** dias úteis "no fuso do calendário" e `Tick(cron, tz:)` (D5, RV-5) pedem dados de fuso (IANA). De onde vêm?
- **Opções:** uma crate de fusos (`chrono-tz`, `jiff`) embutindo a base IANA; os dados do próprio Postgres (`AT TIME ZONE`); só UTC no R2.
- **Escolha:** o Postgres. A aritmética de calendário é Rust puro (`aprumo::schedule`: `Date`, `LocalMinute`, `Calendar::add_business_days`, `Cron::next_after`); o que é "data e hora local num fuso" vem de `aprumo_postgres::schedule` (`business_days_due`, `next_tick`, `check_zones`), por `to_char(... AT TIME ZONE $tz)` e `($local::timestamp AT TIME ZONE $tz)`. Instantes viajam como `i64` de microssegundos desde 1970 (a resolução do `timestamptz`); o "agora" é sempre do banco (`statement_timestamp()`, `now()`, `clock_timestamp()` na semeadura), nunca relógio injetável (R27). Horário de verão: hora local que não existe anda para frente (02:30 vira 03:30); hora repetida é a segunda (padrão). Um `Tick` em UTC não consulta o banco.
- **Por quê:** R9/R24 (nenhuma dependência nova na cadeia de suprimentos; `cargo vet` sem nada a auditar); uma só fonte de fusos para a base inteira, a mesma que o operador atualiza; R27 (tempo do banco).
- **Prova:** `business_days_in_postgres_match_the_pure_model` (256 casos do proptest contra um modelo dia a dia, fusos de deslocamento fixo `Etc/GMT±N`, toda forma de fim de semana, 2025 a 2031), `business_days_across_daylight_saving_keep_the_local_time` e `next_firings_in_a_zone_fire_once_a_day_across_daylight_saving` (America/New_York, as duas viradas de 2026), mais os proptests puros (`crates/aprumo/tests/schedule.rs`: datas, dias úteis contra o modelo, próximo disparo contra força bruta minuto a minuto).
- **Muda:** `aprumo::schedule` (novo), `aprumo_postgres::schedule` (novo).

## D-0062 — R2: `after` (2026-12-18)
- **Escolha:**
  - `after: 30m` (`s`, `m`, `h`, `d`; de 1 s a `MAX_AFTER` = 365 dias; `0` não compila: "não espera nada") ou `after: N business_days(<calendário>)` (1 a `MAX_BUSINESS_DAYS` = 200). Passar do teto é erro de compilação que diz o valor e o teto. O parser comum de duração (`common::duration_secs`) passou a recusar estouro de 64 bits em vez de multiplicar sem conferir.
  - O vencimento (`due_at`) é calculado na gravação da linha do outbox, na transação da Operation: `statement_timestamp()` mais a duração, ou N dias úteis depois na mesma hora local. O `next_due` da `work_index` passa a ser recalculado (o menor `due_at` pendente) depois de gravar, para a rodada não visitar à toa uma raiz cuja linha só vence depois.
  - Contagem que passa de `MAX_AFTER_DAYS` (365) dias corridos, ou `HandlerMeta` escrito à mão acima dos tetos: a linha nasce `dead` com `after_too_far`, que entra em `BORN_DEAD` (o `retry` é recusado: repetir dá o mesmo).
  - Um `causer` com `after` usa a autoridade de quando roda (retrato ∩ agora), como sem `after`.
- **Por quê:** D5; R1 (o que não se consegue cumprir morre com motivo, nunca roda numa data inventada); R13 (todo teto escrito).
- **Prova por mutação:** vencimento ignorado (sempre agora) derruba `after_a_duration_the_row_waits_its_due_time` e `after_business_days_skips_the_weekend_and_the_holidays`; `after_too_far` desligado derruba `business_days_past_the_ceiling_are_born_dead` e `hand_written_afters_past_their_ceilings_are_born_dead`; tirado de `BORN_DEAD`, derruba o primeiro; os tetos de `MAX_AFTER` e de `MAX_BUSINESS_DAYS` no executor, cada um desligado, derrubam o segundo (este com um calendário sem fim de semana, onde o teto de 365 dias não cobre). Nas macros (na rodada conjunta da D-0064): o teto de duração, o de dias úteis e o zero desligados mudam a saída de `handler_after_too_long`, `handler_business_days_too_many` e `handler_after_zero`.
- **Muda:** `define_handler.rs`, `common.rs`, `handler.rs` (`HandlerMeta.after`), `executor/handler.rs`.

## D-0063 — R2: `define_calendar!` (2026-12-18)
- **Escolha:**
  - `define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }`: os três campos são obrigatórios (nenhum padrão escondido, nem `UTC`). O arquivo é lido por `include_str!` (relativo ao arquivo que declara) e conferido ao compilar por `calendar_problem`: uma data `AAAA-MM-DD` por linha, estritamente crescente, até `MAX_HOLIDAYS` (4 096), linha vazia ou `\r` recusada com o número da linha; ao menos um dia útil; fuso com forma de nome IANA (1 a 64 bytes, letras, dígitos, `/_-+`).
  - O nome do fuso é conferido contra `pg_timezone_names` quando o worker começa (`worker::run`, antes de qualquer linha): desconhecido ⇒ `WorkerError::UnknownZone` com calendário e fuso. Fora do worker, um fuso desconhecido falha a Operation que grava a linha (erro do Postgres), nunca uma data errada.
  - Sem checagem de cobertura em execução: depois do último feriado do arquivo todo dia fora do fim de semana é útil. Um alarme em execução viraria bomba-relógio (a base pararia num 1º de janeiro); `base explain <calendário>` mostra o último feriado. Aviso do `base check` fica como pendência.
  - `catalog! { calendars: [...] }`: todo calendário que um handler usa (`after` ou `tz:`) está listado (`calendar_unlisted`), por nome declarado, nomes únicos e fora dos reservados da base.
- **Por quê:** D5, RV-13; R1 (o mais restritivo na dúvida: tudo escrito, formato estrito); R13.
- **Prova por mutação:** fim de semana inteiro, fuso, ordem dos feriados e calendário não listado desligados (na rodada conjunta da D-0064) mudam a saída de `calendar_all_weekend`, `calendar_bad_zone`, `calendar_unsorted`, `handler_calendar_unlisted` e `handler_tick_tz_unlisted`; `check_zones` fora do `run` derruba `an_unknown_zone_is_named_before_the_worker_starts` (o teste tem prazo de 10 s: sem a checagem o worker rodaria para sempre).
- **Muda:** `define_calendar.rs` (novo), `catalog.rs`, `decl.rs` (`Declarations.calendars`), `worker.rs`.

## D-0064 — R2: `Tick(cron)` na declaração (2026-12-18)
- **Escolha:**
  - `on: Tick("<cron>")` ou `on: Tick("<cron>", tz: <calendário>)`. Cron de cinco campos, só números (`*`, `a`, `a-b`, `/passo`, listas com `,`; dia da semana 0–6, domingo 0), lido em compilação por `Cron::parse` (const). Não compila, com o campo e o item na mensagem: seis campos (segundos: abaixo de `MIN_TICK`, um minuto), número de campos errado, valor fora da faixa, faixa vazia ou passo 0, nomes (`mon`), **dia do mês e da semana restritos juntos** (o cron clássico faz OU entre eles, uma armadilha conhecida: recusado, R1) e cron que nunca dispara (`0 0 31 2 *`). Com cinco campos e minutos, `MIN_TICK` = 1 min se cumpre por construção.
  - Um `Tick` não tem causer nem `self` (RV-25): `as: causer`, `uses` e `after` não compilam. Sem alvo não há `op!`, então no R2 um `Tick` não chama Operation (`ops: []`): o que ele lê e com que autoridade fica para o R4 (pendência).
  - `on: Tick.<algo>` não compila ("`Tick` nomeia uma agenda; um tipo chamado `Tick` não pode ser ouvido, renomeie").
  - Tipos: `HandlerMeta.on` vira `On::{Event(EventKind), Tick(TickMeta)}`, `KindSource::Tick`; `HandlerEvent.kind` vira `On` (`ev.kind.event()` dá o `EventKind`), `EventAt::Tick(µs)` (o instante do disparo) e `EventAt` deixa de ser `non_exhaustive` (o `do` pode casar as duas formas). `handler::wakes(ops, i, &On)` (um `Tick` não é acordado por Operation; o `catalog!` e o `base fix` nunca o põem em `triggers`).
- **Por quê:** D5, RV-25; R1; R13 (`MIN_TICK` escrito e citado na mensagem).
- **Prova por mutação:** cada recusa (segundos, dois dias, nunca dispara, causer, `uses`, `after`, `Tick.<algo>`) desligada muda a saída do seu caso trybuild (`handler_tick_seconds`, `handler_tick_dom_and_dow`, `handler_tick_never`, `handler_tick_causer`, `handler_tick_self`, `handler_tick_after`, `handler_on_tick_type`); as 15 mutações de macro e do `Cron` foram aplicadas juntas numa rodada só do trybuild, que mudou exatamente os 15 casos visados e nenhum outro (os de passar continuaram passando).
- **Muda:** `define_handler.rs`, `handler.rs`, `schedule.rs`; trybuild `pass/handler_schedules.rs` e 20 casos `fail`.

## D-0065 — R2: `aprumo.schedules` e o disparo (2026-12-18)
- **Escolha:**
  - Migração 0013: `aprumo.schedules(root, handler, next_at)` com RLS forçada, `root_isolation`, `worker_partition` restritiva (a forma da 0012) e os gatilhos de raiz; `SELECT, INSERT, UPDATE` ao app (sem `DELETE`: agenda de handler que saiu do catálogo fica parada; pendência). `work_index.next_tick` com índice por partição. Índice único `outbox (root, handler, tick_at) WHERE tick_at IS NOT NULL`: um disparo, uma linha (RV-4).
  - Semeadura: `create_root` grava, na sua transação, a agenda de cada `Tick` do catálogo a partir do primeiro disparo depois de agora; `Executor::schedule(client, root)` faz o mesmo nas raízes que já existiam (só as que faltam; uma existente fica como está) e devolve quantas gravou.
  - Disparo (`fire_ticks`, no começo de `run_pending`): numa transação, as agendas vencidas dos handlers que este binário conhece (`FOR UPDATE SKIP LOCKED`), o contador travado (`FOR UPDATE`); para cada uma, enquanto houver vaga em `MAX_PENDING_PER_ROOT`, uma linha do outbox (`tick_at` = o `next_at` vencido, `kind` `Tick`, sem `subject`, `depth` 1, retrato do `System` da raiz, vence agora; `ON CONFLICT DO NOTHING`) e `next_at` = o primeiro disparo **depois de agora**: perdidos viram um. Sem vaga, o disparo espera (`next_at` fica). Cron sem disparo restante: `next_at` = `infinity`. `next_tick` = o menor `next_at` dos handlers conhecidos (agenda de handler desconhecido, num deploy em andamento, espera o binário que o conhece e dispara uma vez). A rodada descobre raízes por `next_due` vencido com pendentes **ou** `next_tick` vencido.
  - Execução da linha: linha de Event para handler `Tick`, ou de `Tick` para handler de Event ⇒ `dead` `malformed_row`; `HandlerRun` de `Tick` com `causer` ⇒ `tick_causer`, com alvos ⇒ `tick_targets` (S1: o worker é o que roda). Age como o `System` da raiz com os grupos do `owner`; `HandlerEvent.at` = `EventAt::Tick(µs)`. A chave de idempotência das chamadas marca `tick` e o instante (no lugar de `seq`), e o campo `aprumo.cause` do Event de um efeito é `tick:<µs>` (inalcançável no R2: um `Tick` não chama Operation). Eventos `aprumo.handler.*` de uma linha de `Tick` levam o campo `tick`. `DeadRow` ganha `tick`; `Report` ganha `ticks`.
- **Por quê:** D5, RV-4, RV-21, RV-22; R1.
- **Prova por mutação:** sem semear no `create_root` caem 8 testes; o disparo contando a partir do `tick_at` (perdidos viram vários) derruba `missed_firings_fire_once`; o teto de pendentes desligado derruba `a_full_root_fires_nothing_until_it_has_room`; a descoberta por `next_tick` desligada derruba `a_round_finds_a_root_by_its_tick_alone`; a policy de partição de `schedules` permissiva derruba `a_worker_sees_no_schedule_of_another_partition_nor_without_app_root`; a `root_isolation` aberta derruba esse e dois de `isolation.rs`; o índice único comum derruba 6 testes (o `ON CONFLICT` precisa dele) e, junto com `ON CONFLICT` e `SKIP LOCKED` fora, `two_workers_fire_one_firing_once`; o `SKIP LOCKED` sozinho sobrevive (o contador travado e o reexame do `FOR UPDATE` cobrem: três camadas); o filtro de conhecidos no SQL sozinho sobrevive (o `executor.tick` devolve nada e a agenda é pulada: duas camadas) e cai com as duas desligadas (`an_unknown_tick_waits_for_a_worker_that_knows_it_then_fires_once`); o filtro de conhecidos no `next_tick` desligado derruba o mesmo teste; `tick_causer`, `tick_targets` e a checagem de forma, cada uma desligada, derrubam `hand_written_ticks_with_a_causer_or_targets_die_with_their_reason`, o mesmo, e `an_event_row_for_a_tick_handler_dies_malformed` mais `a_malformed_row_dies_alone`. A marca `tick` na chave não tem teste: nenhuma chamada de `Tick` existe no R2 (fica com os alvos de `Tick`, R4).
- **Muda:** migração 0013, `lib.rs` (`MIGRATIONS`, `BASE_GRANTS`), `executor.rs`, `executor/handler.rs`, `roles.rs`, `worker.rs`, `tests/common` (`ROOT_TABLES` e a semente de isolamento), snapshot das policies.

## D-0066 — R2: envelhecer pelo papel do app e o `base explain` (2026-12-18; revista na revisão 1)
- **Dúvida:** o plano manda "envelhecer `due_at` e `next_at` pelo papel dono do banco nos testes (R27)"; o R1b (D-0056) envelheceu linhas pelo app com `begin_root`. E o `base explain` de um `Tick` (RV-35) precisa de "agora".
- **Escolha:**
  - Os testes do R2 (`crates/aprumo-postgres/tests/schedule.rs`) movem `due_at`, `next_at`, `next_due`, `next_tick`, `pending` e `waiting` pelo papel do app, numa transação da raiz (`begin_root`), como o R1b (D-0056): o app já tem `UPDATE` em `outbox`, `work_index` e `schedules`. Sem superusuário, sem `set_config` à mão e sem exceção na lint; cada ajuste é um helper com nome (`age_rows`, `age_tick`, `stop_tick`, `set_pending`, `set_waiting`), nenhum roda SQL arbitrário.
  - **Diverge do texto do plano e da R27 do plano** ("envelhecer `due_at` e `next_at` pelo papel dono do banco nos testes, nunca pelo papel do app"): até o dono decidir, essa regra **não está sendo seguida** nos testes do R2. As saídas são do dono: uma exceção nomeada na lint (como a D-0039) para voltar ao texto, ou rever a R27 para aceitar o app com `begin_root` (como já faz o R1b). Pendência registrada no plano e item em "Para o dono" do diário. A primeira versão desta decisão seguia o texto, com uma entrada nova `set_config` sancionada na lint para este arquivo; a revisão 1 apontou que sancionar na lint é relaxar uma guarda, o que pela regra da D-0024 pede o dono (a D-0039 só existe porque o dono a aprovou para `aggregates.rs`). A entrada saiu da lint, e o helper genérico `Office::as_owner(root, sql)` (SQL qualquer como superusuário, usado também para forjar `pending`) foi apagado.
  - O arquivo e `tests/calendars/` continuam no CODEOWNERS e na conferência do `ci.yml`.
  - `base explain` ganha `explain_at(.., now)` (determinístico, para os testes); `explain` usa o relógio do sistema só para o "próximo disparo" de um `Tick` em UTC. Num fuso, diz que o disparo é na hora local daquele fuso, sem o instante (o CLI não tem dados de fuso; pendência). Mostra também o `after` e `base explain <calendário>` (fim de semana, fuso, feriados e o último, quem usa). `base check` acha `define_calendar!` fora do catálogo; `base fix` lê `Tick` (nunca em `triggers`).
- **Por quê:** R1 e D-0024 (nenhuma exceção nova na lint sem o dono); D-0056 (o mesmo caminho já aceito no R1b).
- **Muda:** `tests/schedule.rs`, `tests/lint.rs` (volta a 10 sancionadas), `aprumo-cli` (`explain.rs`, `check.rs`, `fix.rs`, `lib.rs`); desenho §5 e B1.

## D-0067 — Revisão 1 do R2: identidade da agenda, quem alinha e o `Tick` novo em raiz existente (2026-12-18)
- **Dúvida:** (I1) mudar o cron ou o fuso de um `Tick` só valia depois do `next_at` antigo, e uma agenda em `infinity` nunca mais disparava; (I2) um `Tick` novo nunca disparava nas raízes existentes sem chamar `Executor::schedule` raiz a raiz (implícito demais, R13). E dois binários num deploy em andamento não podem se reescrever sem fim.
- **Escolha:**
  - Migração **0014** (a 0013 não muda, R10): `schedules.spec` = identidade do `Tick` (SHA-256 em hex do cron como escrito e do nome do fuso, cada um com o tamanho; domínio `aprumo/tick-spec/v1`, R27); `work_index.ticks_since` = o início (µs desde 1970) do processo que alinhou por último as agendas da raiz, com índice por partição.
  - **Ordem entre binários:** o início do processo (`Executor::new` lê o relógio). `sync_schedules` (no `create_root`, no `Executor::schedule` e no começo de cada `fire_ticks`) só age se o processo começou **depois** do último que alinhou a raiz: grava as agendas que faltam, recalcula a partir de agora as de identidade diferente (inclusive as paradas em `infinity`), não apaga nenhuma e grava o seu `since`. Um processo que começou antes não mexe. Num deploy, o último a começar vence; uma volta atrás (rollback) é um processo novo e vence também; dois binários nunca se reescrevem de volta.
  - Um binário **só dispara** a agenda cuja identidade é a sua (como o handler desconhecido: espera quem a lê igual), e o `next_tick` do índice só conta essas; ele também é recalculado quando nada vence (senão um binário antigo visitaria a raiz à toa).
  - **Descoberta:** a rodada também pega as raízes com `ticks_since` nulo ou anterior ao início do processo; cada uma é visitada uma vez por processo novo (o índice por `(partition, ticks_since)` deixa a faixa vazia depois). Custo aceito: cada reinício de worker revisita uma vez as raízes da partição, `MAX_ROOTS_PER_ROUND` por rodada.
  - Relógio adiantado num processo o faz "mais novo" por mais tempo: o dono do deploy mantém relógios sincronizados (como para `transaction_timeout`).
  - Cron sem disparo restante (não acontece com um `Cron` válido: o `parse` recusa o que nunca dispara e `MAX_CRON_DAYS` cobre 29 de fevereiro) fica em `infinity`, visível na tabela; um Event de "parou" (M7) fica pendência, sem como testar hoje.
  - `On` mostra o `Tick` como se escreve no `on:` (`Tick("0 3 * * *")`; num fuso, `tz: <calendário>`, não o nome do fuso); a mensagem do cron diz `*/passo` ou `a-b/passo` (nunca `a/passo`); `executor::handler::next_tick` virou `refresh_index_tick`.
- **Por quê:** R13 (nada implícito: a base alinha, testado); R1 (o binário que lê diferente não dispara); RV-4 (um disparo por instante continua pelo índice único).
- **Prova por mutação:** sem a guarda de "começou antes" (`since >= set.since`), `a_changed_cron_takes_effect_at_the_next_round_and_an_older_worker_leaves_it` cai; o `ON CONFLICT ... WHERE spec <>` trocado por nunca reescrever derruba esse e `a_changed_calendar_zone_reschedules_too`; a descoberta por `ticks_since` desligada derruba os dois e `a_new_tick_is_scheduled_in_an_existing_root_by_one_round`; o filtro de identidade no `next_tick` do índice e o recálculo do índice sem disparo, cada um desligado, derrubam o primeiro; o filtro de identidade no disparo (SQL) e o `TickSet::find` sobrevivem sozinhos (duas camadas) e, desligados juntos, derrubam o primeiro; o `Display` antigo (`tz: UTC`) derruba `explain_shows_the_next_firing_of_a_tick`.
- **Muda:** migração 0014, `lib.rs`, `executor.rs` (`started`), `executor/handler.rs` (`TickSet`, `tick_spec`, `sync_schedules`, `refresh_index_tick`), `roles.rs`, `worker.rs` (`fire_ticks`, `run_round`), `aprumo::handler` (`Display`), `aprumo::schedule` (mensagem), desenho §5 e B1.

## D-0068 — Revisão 1 do R2, revista na revisão 2: linhas de `after` fora da fila até vencer (2026-12-18)
- **Dúvida:** (I3 da revisão 1) as linhas de `after` contavam em `MAX_PENDING_PER_ROOT` sem isso escrito, e um `after: 30d` por pedido dava 429 `too_many_pending` sem fila nenhuma. A primeira resposta (contar as linhas de `after` só num contador à parte) abria a fila: com `after: 1s`, um membro punha 100 000 linhas vencidas na fila, além do teto de 10 000 da RV-22 (revisão 2, bloqueador de segurança).
- **Escolha (b da revisão 2):**
  - Toda linha **da fila** conta em `pending` (teto `MAX_PENDING_PER_ROOT`, como no desenho v26 §5). Uma linha viva de `after` nasce **fora** da fila, em `work_index.waiting` (`outbox.waits = true`), com teto próprio `MAX_WAITING_PER_ROOT` = 100 000; acima dele a Operation inteira é recusada com `ExecError::TooManyWaiting`, 429 fixo `{"error":"too_many_waiting"}`.
  - Vencida, ela **entra na fila no arrendamento**: a transação do arrendamento trava a linha do índice (`FOR UPDATE`) e só pega uma linha `waits` se `pending < MAX_PENDING_PER_ROOT`; ao pegar, `waits = false`, `pending + 1`, `waiting − 1`, no mesmo commit. Sem vaga, não é arrendada e espera; as linhas da fila seguem sendo arrendadas, e a vaga volta quando uma termina. A fila nunca passa do teto.
  - `one_less_pending` desce o contador que a linha diz (`pending` para a que entrou na fila, `waiting` para a que nunca entrou); `retry` devolve à fila (`waits = false`, com o teto); a rodada acha a raiz por `pending > 0 OR waiting > 0` com `next_due` vencido; `lag` conta as duas. Linha escrita à mão ou de antes da 0014 conta na fila.
- **Por quê:** RV-22 e R1 (a fila tem um teto só, sem porta lateral); R14 (as esperas também têm teto escrito). Cobre também o N5 (DX) da revisão 2: `too_many_pending` é só fila cheia; `too_many_waiting`, só esperas demais. A diferença entre os dois 429 diz algo sobre a própria raiz (resíduo R7, dentro da raiz; pendência).
- **Prova por mutação:** o filtro de vaga no arrendamento (`NOT waits OR room`) desligado e a vaga sempre verdadeira, cada um, derrubam `rows_of_an_after_enter_the_queue_only_when_it_has_room`; sem passar o contador de `waiting` para `pending` no arrendamento caem esse, `rows_that_wait_count_apart_with_their_own_ceiling` e os dois `after_*`. As da revisão 1 continuam: o teto no SQL desligado derruba `rows_that_wait_count_apart_with_their_own_ceiling`; a pré-conferência em Rust sozinha sobrevive (duas camadas) e cai junto com o SQL; o erro trocado, `waits` não gravado, o contador errado e a descoberta sem `waiting` derrubam os testes de espera.
- **Muda:** migração 0014, `executor.rs`, `executor/handler.rs` (`write_outbox`, `retry_handler`), `worker.rs` (`lease`, `one_less_pending`, `run_round`, `lag`), `aprumo-axum` (`routes.rs`, `openapi.rs` e os snapshots), desenho §5 e B1.

## D-0069 — Revisão 1 do R2: calendários conferidos pelo `Executor` e erros que nomeiam o fuso (2026-12-18)
- **Escolha:**
  - `Declarations::check_calendars`, chamada por `Executor::new` (`StartError::Calendar`): cada calendário listado passa por `calendar_problem` (o que o `define_calendar!` confere; um `CalendarMeta` escrito à mão cumpre as mesmas regras), e todo calendário que um handler usa (`after` de dias úteis ou `tz` do `Tick`) é exatamente o listado da sua identidade (como `check_links`). Assim os fusos que o worker confere ao começar (`check_zones` dos listados) são todos os que ele usa.
  - Fuso desconhecido no meio de um cálculo (SQLSTATE 22023 em `create_root`, `after`, disparo) vira `Error::UnknownZone { calendar, zone }`; data ou hora local ilegível vira `Error::LocalTime { calendar, zone, micros, local }` (antes, `Malformed { seq: 0 }`). No worker, a linha que morre por isso tem o motivo `unknown_zone`.
  - `MAX_AFTER_DAYS` é derivado de `MAX_AFTER` (com `assert` de dias inteiros em compilação).
- **Por quê:** R16 (o erro diz o culpado), R1 (o que não se confere não parte).
- **Prova por mutação:** `calendar_problem` desligado e a conferência de "exatamente o listado" trocada por "listado" derrubam `the_executor_refuses_a_calendar_it_cannot_trust`; o mapeamento do 22023 desligado derruba `an_unknown_zone_is_named_when_a_root_is_created`. `LocalTime` não tem teste (o Postgres não devolve data ilegível).
- **Muda:** `aprumo::decl`, `executor.rs`, `lib.rs`, `schedule.rs` (Postgres), `worker.rs`, `aprumo::schedule`.

## D-0070 — Revisão 2 do R2: agenda lida diferente é dita, e relógio adiantado não vale (2026-12-18)
- **Dúvida:** (N1 da revisão 2 e menor 3 de segurança) ordenar binários pelo início do processo (D-0067) erra quando um processo antigo reinicia no meio do deploy: ele vence e, quando sai, nenhum processo vivo dispara o `Tick` mudado, em silêncio; e um relógio adiantado segura o realinhamento sem fim. O preferido seria uma ordem declarada e monotônica (versão de agenda do app); ela pede um campo obrigatório novo no `catalog!` (R13) e muda todo catálogo e caso de `trybuild`, grande demais para a última rodada.
- **Escolha (o mínimo pedido, R1):**
  - Nada mais em silêncio: a agenda vencida de um handler que o binário conhece, mas lê diferente, não é disparada nem reescrita, e conta em `Report::skipped_ticks` a cada visita (fora de `Report::rows`, para o worker não girar sem pausa). O `next_tick` do índice volta a contar todo handler conhecido, qualquer identidade, então a rodada continua achando a raiz e continua dizendo.
  - `MAX_CLOCK_AHEAD` = 60 s: um processo cujo início está mais adiantado que isso em relação ao relógio do banco não alinha nada; um `ticks_since` gravado adiantado assim não segura ninguém (é tratado como velho, e a rodada acha a raiz).
  - CHANGELOG e desenho §5: o deploy que muda um `Tick` reinicia os processos novos depois que o último antigo saiu.
  - Pendência: a ordem declarada (versão de agenda). (O pulo ganhou leitura própria na D-0072.)
- **Por quê:** R1 e R13 (nada silencioso); R29 (a versão declarada é maior que esta rodada).
- **Prova por mutação:** sem contar o pulo, `a_changed_cron_takes_effect_at_the_next_round_and_an_older_worker_leaves_it` e `an_older_process_that_wins_and_exits_leaves_the_skip_visible` caem; o índice voltando a filtrar por identidade derruba os mesmos dois; o `ticks_since` adiantado aceito (na conferência do alinhamento ou na descoberta) derruba `a_since_ahead_of_the_database_clock_is_ignored`. O lado do próprio processo adiantado não tem teste (o relógio do processo e o do banco são o mesmo na máquina de teste) e sobrevive à mutação: registrado como não provado.
- **Muda:** `worker.rs` (`MAX_CLOCK_AHEAD`, `Report::skipped_ticks`, `fire_ticks`, `run_round`), `executor/handler.rs` (`sync_schedules`, `refresh_index_tick`), desenho §5, CHANGELOG.

## D-0071 — Revisão 2 do R2: raízes de antes da 0.3 e o worker sem `Tick` (2026-12-18)
- **Dúvida:** (N2) raiz sem linha no índice do worker (toda raiz da 0.2 ou do R1b que nunca acordou handler) é invisível ao worker, e o CHANGELOG dizia que o worker agenda `Tick` novo em toda raiz existente. (N4) `fire_ticks` abria transação e travava o índice a cada visita mesmo num binário sem `Tick`.
- **Escolha:**
  - O `create_root` escreve a linha da raiz no índice (já fazia, pelo alinhamento; agora com teste, mesmo sem `Tick`). Para as raízes de antes, o CHANGELOG e a doc de `Executor::schedule` voltam a mandar chamá-lo uma vez por raiz depois do deploy, e dizem quais raízes o worker não acha. Sem preenchimento na migração (pediria exceção do dono).
  - Binário sem `Tick`: `fire_ticks` sai antes de abrir transação, e a rodada não procura raízes para alinhar.
- **Por quê:** R13 (o que a base não faz sozinha está escrito); R1.
- **Prova por mutação:** sem a linha do índice no alinhamento caem 23 testes, entre eles `a_root_from_before_0_3_is_scheduled_by_executor_schedule_not_by_the_worker` e `create_root_writes_the_index_row_even_without_a_tick`. A saída antecipada sem `Tick` é desempenho (o resultado é o mesmo): sem teste de comportamento, com a pendência de perf do R5.
- **Muda:** `executor/handler.rs` (doc de `Executor::schedule`), `worker.rs`, CHANGELOG, `define_handler.md`, desenho §5.

## D-0072 — Depois da revisão 3 do R2: o pulo chega ao operador e vai para o fim da rodada (2026-12-18)
- **Dúvida:** (P1) `worker::run` descarta o `Report`, então o `skipped_ticks` da D-0070 não chegava a quem roda o worker pela API recomendada; (P2) a agenda pulada prendia o `next_tick` num instante vencido antigo, e com mais de `MAX_ROOTS_PER_ROUND` raízes assim a rodada (ordem por `least(next_due, next_tick)`, com limite) nunca chegava às linhas vencidas da partição (quebra o D4). Sem nova rodada de revisão: R1.
- **Escolha:**
  - Leitura `worker::skipped_ticks(client, executor, root)`: os handlers cujas agendas vencidas este binário lê diferente, para o operador consultar como o `lag` (traz para o R2 a pendência "skipped_ticks no lag"). O `run` **não** para por isso (um processo parado seria reiniciado antigo e venceria de novo). Um observador em `WorkerSettings` mudaria todo `WorkerSettings::new`; fica de fora.
  - `worker::run` recusa partir com o início do processo mais de `MAX_CLOCK_AHEAD` à frente do relógio do banco (`WorkerError::ClockAhead`): o que antes era um alinhamento que não acontecia, em silêncio, vira erro na partida (não há reinício que vença: o relógio é o mesmo).
  - `refresh_index_tick`: a agenda de identidade diferente entra no `next_tick` como `greatest(next_at, now() + SKIPPED_TICK_BACKOFF)`, com `SKIPPED_TICK_BACKOFF` = 10 min (R14): a raiz continua achada e o pulo continua dito, no fim da rodada. A agenda em si não muda (o binário que a lê igual dispara o disparo perdido).
  - "Execução (0.3)" do desenho: "linhas pendentes na fila", sem "que vencem agora" (uma leitura só).
- **Por quê:** R1, R13 (nada em silêncio pela API recomendada), D4.
- **Prova por mutação:** o `greatest` trocado por `least` derruba `a_skipped_schedule_goes_to_the_back_of_the_round` e `a_changed_cron_takes_effect_at_the_next_round_and_an_older_worker_leaves_it`; a leitura sem a condição de identidade derruba o segundo (o binário que lê igual diria que pula); a leitura sem a condição de vencida (nunca devolve nada) derruba esse e `an_older_process_that_wins_and_exits_leaves_the_skip_visible`. A recusa do `ClockAhead` sobrevive à mutação: o relógio do processo e o do banco são o mesmo na máquina de teste (registrado como não provado, como o lado do processo na D-0070).
- **Muda:** `worker.rs` (`SKIPPED_TICK_BACKOFF`, `skipped_ticks`, `run`, `WorkerError::ClockAhead`), `executor/handler.rs` (`refresh_index_tick`), desenho v30 §5, CHANGELOG.

## D-0073 — R4: onde mora a proveniência e como as raízes antigas a recebem (2026-12-18)
- **Dúvida:** o D11 pede `attr_meta` com backfill (`origin = direct`, autores = o ator do último Event de cada atributo, ou `"many"`). Backfill dentro da migração esbarra nas travas de raiz (`one_root_per_transaction`, RLS por raiz): pediria exceção na lint ou papel de dono, que são do dono (parada 5, D-0024). E os Links precisam de proveniência para a RV-31.
- **Opções:** backfill na migração com exceção; backfill lazy na leitura; função da base, por raiz, em lotes, pelo papel do app com `begin_root`.
- **Escolha:**
  - Migração 0015: `objects.attr_meta jsonb` e `links.provenance jsonb`, anuláveis, com `CHECK` de objeto. Nada mais (sem tabela nova, sem grant novo: `BASE_GRANTS`, `ROOT_TABLES` e o snapshot de policies não mudam). `NULL` (ou chave ausente) = proveniência desconhecida, lida como `many`.
  - Formato guardado por atributo: `{"origin", "authors": ["<kind>:<uuid>", ...] | "many", "by": "<kind>:<uuid>" | null}`; `MAX_AUTHORS` = 16 (acima, `many`, que nunca volta a ser lista).
  - `Executor::backfill_provenance(client, raiz) -> Backfill { objects, links, done }`: uma transação curta por chamada, pelo papel do app sob `begin_root`, no máximo `BACKFILL_BATCH` (200) Objects e 200 Links (`FOR NO KEY UPDATE`, ordem por id). Cada atributo sem entrada recebe origem e autores do compromisso do último Event do Object (achado pelo campo `id` do Event do Object), `by` = o ator; atributo cujo Event foi apagado (shredding) fica `many`. O que uma escrita nova já gravou nunca é trocado (`$3 || attr_meta`, a direita vence). Link: origem e ator do último `<Link>.created` com as mesmas pontas; autor = o ator só quando o `to` aparece no input da Operation causadora (ou é o próprio ator), senão `many`. Origem ilegível é erro (`StoredValue`), nunca `direct` por omissão.
  - Objects e Links da base (cargos, membros) ficam sem proveniência.
- **Por quê:** R1 e R13 (desconhecido = `many`, o mais restritivo, e escrito no CHANGELOG como passo de adoção); D-0024 (nenhuma exceção na lint); lotes ≤ 5 s do B1.
- **Prova por mutação:** ver D-0079.
- **Muda:** migração 0015, `executor.rs`, `executor/backfill.rs` (novo), desenho v31 §B4, CHANGELOG.
- **Divergência da RV-31 (registrada na revisão 1, D-0086):** a RV-31 pede colunas `created_by` e `origin` em `links`; ficou uma coluna `links.provenance jsonb` no mesmo formato de `attr_meta` (`by` é o `created_by`, `origin` a origem, mais os autores do `to`), para um só leitor e um só formato. Nada da RV-31 se perde: a consulta de `many`/`by_agent` está escrita na migração.

## D-0074 — R4: o que um setter grava como autores (2026-12-18)
- **Dúvida:** a RV-30 pede `Authored<T>` sem `From`, `clone` que mantém, setter que aceita `T`, `Input<T>` e `Authored<T>`, e `T` como a união de quem chama com todos os autores lidos, inclusive literais (o que diverge do §4.1).
- **Escolha:**
  - `aprumo::provenance`: `Input<T>` (o campo do input; `Deref`, compara com `T`, `Copy` quando `T` é), `Authored<T>` (só a base constrói: `__aprumo_read`; `Clone` mantém os autores; `to_string`/`format!` dão `T` comum) e o traço selado `Given<T>`, implementado para `T`, `Input<T>`, `Authored<T>` (e `&str` para `Text`). O setter é `set_x(value: impl Given<T>)`; o `apply`/`check` recebe `<Marker>Given` com campos `Input<T>`; `view().with_authors()` dá getters que devolvem `Authored<T>`. Escrita nomeada (`alvo.close(arg)`) recebe `impl WriteArg<Input>` (o input inteiro é derivado). Os efeitos levam `Source { Derived, Input, Authored(Authors) }`.
  - Autores gravados: `Input` = os de quem chama (no `op!` de handler: quem age ∪ os autores de tudo o que o `do` leu); `Authored` = os dele; `Derived` = os do input ∪ todos os atributos de todo Object lido (`read`) pela Operation. `init` de atributo é derivado. Uma `action` grava os autores do valor antigo ∪ os da fonte do delta. Operation aninhada grava derivados (`Input` dela vira `Derived`). Link criado leva os autores do input; origem `by_agent` quando um agente escreve (RV-6), `system` para handler `system`.
  - O §4 do desenho (v31) diz que o literal também é derivado, mais restritivo que o §4.1, que segue valendo só para a autoridade do agente.
  - Um atributo de view chamado `id` ou `with_authors` não compila (o erro nomeia o atributo).
- **Por quê:** RV-30, R1 (nunca mais limpo do que o lido).
- **Muda:** `aprumo::provenance` (novo), `run.rs` (`Loaded.provenance`, `Effect::*::source`), `decl.rs` (`Write::effect`), macros `define_type!`/`define_operation!`, `executor.rs`; CHANGELOG (quebras com antes/depois).

## D-0075 — R4: o que a leitura mostra (2026-12-18)
- **Dúvida:** a resposta de leitura precisa mostrar proveniência (D11) sem nunca revelar id de autor (oráculo).
- **Escolha:** `provenance` ao lado de `attrs`, só para atributos cuja origem não é `direct` ou cujos autores não são exatamente quem gravou; cada um `{"origin", "authors": "<n>" | "many"}` (contagem em texto, RV-6). Chave ausente quando nada a mostrar; desconhecido aparece como `many`. Vale para `read` e linhas de read model (mesmo `encode_object`, que passa a receber o `&Loaded`). O OpenAPI descreve a chave no `read`. Um `read` de Object inexistente continua `NotFound` (nenhuma diferença de forma).
- **Por quê:** R7 (nada de id nem de ordem que o denuncie: só contagem); D11.
- **Muda:** `aprumo::wire`, `aprumo-axum` (rotas e OpenAPI), snapshots OpenAPI de `bank` e `sales`.

## D-0076 — R4: `Tainted` nos alvos de handler (2026-12-18)
- **Dúvida:** a RV-29 pede `Tainted` estático: `self` e Links estruturais limpos, o resto `Tainted`, com `if_authored_by_causer()?`/`if_trusted()?` terminando como `skipped`.
- **Escolha:**
  - `define_handler!` liga cada alvo por Link com `Scope::all_along::<T, M, { L::META.structural }>`: estrutural chega como `Handles`, `ref` como `Tainted<Handles>` (`iter`, `len`, `view()` em cada um; sem `.id()`, não serve de alvo de `op!`). O R1b recusava Link `ref` na compilação; agora aceita.
  - Confiança por alvo (`TargetTrust`) vem da proveniência do Link lida no worker: `by_causer` = origem `direct`/`system` e autores exatamente {causer}; `trusted` = `by_causer` para `causer`, e para `system` origem `direct`/`system` e todo autor é o `System` da raiz ou pessoa que tem hoje o cargo `owner` (RV-7). `if_*` devolvem o handle limpo ou `HandlerStop::Untrusted`, que termina a execução `skipped` (`untrusted`) e fica registrado como falha de `guard!`.
  - Link **estrutural** escrito por agente, importado ou sem proveniência: a execução fica `skipped` (`untrusted`) antes do `do` (RV-16). Estrutural com autores `many` mas origem humana continua limpo (§5: estrutural é limpo).
  - Um `Tick` continua sem ler Objects na 0.3 (decide a pendência do R2: ler por consulta pede autoridade e `Tainted` próprios; fica para depois da 0.3).
- **Por quê:** RV-7, RV-16, RV-29; R1.
- **Muda:** `aprumo::handler` (`Tainted`, `ByStructural`, `Taint`, `TargetTrust`, `HandlerContext::with_trust`), `define_handler!`, `executor/handler.rs` (`TrustBy`), `worker.rs`.

## D-0077 — R4: chaves de busca, `.trust` e a reconferência no worker (2026-12-18)
- **Dúvida:** "usá-lo como alvo, destinatário ou chave de busca exige `.trust`" (§5). Quais campos de input são chave, e o que o worker confere de novo?
- **Escolha:**
  - Chave = campo de input que acha um alvo da Operation chamada (`input.x`, `root.T[attr == input.x]`, `input.xs[] in ...`): `define_operation!` exporta `__APRUMO_KEYS`, e `define_handler!` expande cada campo como `Scope::field::<_, _, { contains(KEYS, "x") }>`. Campo chave só aceita id de handle limpo, `Trusted` (de `.trust`) ou `Option`/`Vec` deles; **literal não** (precisa de `.trust`); campo comum aceita qualquer valor.
  - `.trust("motivo")` só no argumento inteiro de um `op!` (alvo ou valor de campo), motivo literal não vazio; em qualquer outro lugar não compila (para o `base check` ver todos). Em `Tainted<Handle>` devolve o handle e marca o id como limpo.
  - O worker confere cada `Call`: alvo e todo id de input estão entre os limpos (self, alvos estruturais) ou liberados nesta execução (`if_*`, `.trust`); senão a linha morre `call_untrusted`, sem efeito (contra `do` escrito à mão, como as conferências do R1b).
- **Por quê:** §5, RV-29, R1 (literal é o caso que mais facilmente aponta para o destinatário errado).
- **Muda:** `define_operation!`, `define_handler!`, `aprumo::handler` (`IntoField`, `Trust`, `Calls::cleared`), `worker.rs`.

## D-0078 — R4: `trust.lock` e `base check` (2026-12-18)
- **Dúvida:** a RV-32 pede a chave da entrada: handler + índice do op + argumento + ocorrência + hash da expressão + motivo.
- **Escolha:** `base check --trust-lock <arquivo>`; uma linha por `.trust`: `<handler> op<i>.<argumento> #<k> <hash> <motivo>`, `<i>` a ordem do `op!` no `do`, `<k>` a ordem do `.trust` no handler, `<hash>` 16 hex do SHA-256 (domínio `aprumo/trust-expr/v1`) dos tokens da expressão. Arquivo e linha aparecem no relatório, nunca na chave (mover código noutro lugar do arquivo não pede entrada nova). Falha: `.trust` sem entrada, entrada que não casa com nenhum, fontes com `.trust` e nenhum lock dado. A leitura é por tokens (o CLI não depende de o app compilar). `**/trust.lock` e os testes novos entram no CODEOWNERS e na conferência do CI.
- **Por quê:** RV-32; R13 (nenhum `.trust` sem dono).
- **Muda:** `aprumo-cli` (`trust.rs` novo, `check.rs`, `lib.rs`, dependência `sha2`, já na cadeia), CODEOWNERS, `ci.yml`.

## D-0079 — R4: testes de ataque e prova por mutação (2026-12-18)
- **Testes de ataque (antes da implementação, R19):** `crates/aprumo-postgres/tests/provenance.rs` (texto do Contact copiado mantém o Contact; `clone`/`to_string`/`format!` nunca saem limpos; agente escreve `by_agent`; teto vira `many`; leitura sem ids, nem em uuid, hex ou decimal; linha antiga lê `many`; backfill pelo último Event, em lotes e retomável; handler `causer` só age no que o causer citou; `system` só confia em Link de membro do `owner`; Link antigo não é confiável; cópia por handler mantém autores; proptest contra modelo puro de cópias), `crates/aprumo/tests/provenance.rs` (proptest de união e teto, formato guardado), `crates/aprumo-cli/tests/trust.rs` (`.trust` sem entrada, entrada velha, lock ausente, mover ou mudar pede entrada nova) e os casos `trybuild` (`handler_tainted_id_input`, `handler_key_input_untrusted`, `handler_system_ref_target`, `handler_trust_outside_op`, `handler_trust_no_reason`, `attr_named_with_authors`, `apply_authored_forged`, `apply_setter_foreign`, e `pass/handler_tainted.rs`). Os da lista do plano estão todos lá.
- **Prova por mutação (R20), uma de cada vez, arquivo restaurado depois:** 17 mutações, todas derrubam testes. A primeira rodada achou cinco que sobreviviam, e cada uma ganhou teste em commit próprio antes de ser provada de novo: ação que perde os autores do valor antigo (`an_action_keeps_the_authors_of_the_old_value`), backfill que sobrescreve escrita nova (`a_write_before_the_backfill_keeps_what_it_was_given`), backfill de Link que dá o ator como autor sem o `to` no input (`a_link_whose_target_was_not_in_the_input_is_backfilled_as_many`), Link estrutural de proveniência desconhecida aceito (`a_structural_link_of_unknown_provenance_is_not_clean`) e `clean_call` do worker desligado (`a_hand_written_call_on_a_tainted_target_dies_with_no_effect`). As demais: `Authored` gravado como de quem copia (5 testes caem); derivado sem os autores lidos (3); sem teto de autores (`authors_past_the_ceiling_are_many`); leitura com ids (`a_read_never_shows_author_ids`); `by_causer` sem olhar autores; `owner_wrote` sempre verdadeiro; campo chave tratado como comum (`handler_key_input_untrusted`, `handler_forged_id`); `.trust` fora do `op!` aceito; motivo vazio aceito; Link `ref` sem `Tainted` (`handler_target_ref_link`, `handler_tainted_id_input`, `handler_system_ref_target`, `pass/handler_tainted`); `trust.lock` sem acusar `.trust` sem entrada (2 testes); atributo `with_authors` aceito.
- **Não provado:** a origem ilegível no backfill (o `CHECK` da coluna impede o caso); o falso positivo do backfill de Link (pendência no plano).

## D-0080 — Revisão 1 do R4: autoria que passa por Links (2026-12-18)
- **Achado:** um Link criado levava sempre os autores do input, mesmo com o `to` vindo de outro lugar; um handler `system` que confiou (`.trust`) num Link de Bruno criava um Link novo "limpo" para o próximo handler (lavagem); o `System` da raiz era aceito por todo `owner`, então o que um handler de `clerk` gravava valia para os de `lead`.
- **Opções:** marcar Links criados por handler sempre como `many`; seguir os autores pelo id; um autor da base por `owner`.
- **Escolha:**
  - O `to` de um Link criado leva os autores de quem o escolheu: input, lookup, lista ou `actor`, sem passo depois, = os autores do input; alcançado por caminho = `many` (a regra do backfill, RV-31).
  - No worker, cada id que um `op!` passa (alvo e ids do input) leva os autores do Link por onde o handler o alcançou (`Found::link_authors`, `many` se a proveniência não está gravada), somados aos do input do `op!`.
  - Handler `system` escreve como `system_author(owner)` (SHA-256 de domínio `aprumo/system-author/v1` sobre o nome do cargo, tipo `System`); `owner_wrote` só aceita esse autor (e pessoas que têm o cargo hoje). Link escrito antes como o `System` da raiz não vale para nenhum handler `system` (mais restritivo; quem precisar escreve de novo ou usa `.trust`).
  - `if_authored_by_causer`/`authored_by_causer` não compilam em `as: system`; no worker, `by_causer` é sempre falso para `system` (defesa contra `do` escrito à mão).
- **Por quê:** RV-7, R1 (nunca mais limpo do que a fonte).
- **Muda:** `executor.rs` (`link_meta`), `executor/handler.rs` (`owner_wrote`, `link_authors`), `worker.rs` (`call_authors`), `aprumo::provenance::system_author`, `define_handler!`; desenho v32 §5; CHANGELOG.

## D-0081 — Revisão 1 do R4: `.trust` só pelo `op!` (2026-12-18)
- **Achado:** `Trust::clean(x, &Calls::new())` compilava no `do`; um campo chave com valor (não id) passava no worker sem `.trust`.
- **Escolha:**
  - `Trust::clean` recebe `TrustKey<'b>` (campos privados, marcado com a execução); só `Scope::trust` o faz. `Scope::trust(valor, op, argumento, ocorrência)` registra o lugar em `Calls::trusted()`. `Calls::new` segue público (o worker, de outro crate, o usa), sem efeito: sem `TrustKey` nada se limpa.
  - `define_handler!` lista cada `.trust` em `HandlerMeta::trusts` (`TrustSite { at: TrustAt { op, argument, occurrence }, expr, reason }`).
  - Worker: `.trust` registrado fora de `trusts` mata a linha (`trust_undeclared`); campo chave (o `input` de um alvo `Lookup` da Operation chamada) com valor que não seja id, lista de ids ou ausente precisa de um `TrustAt` daquele `op!` e campo (`call_untrusted`).
- **Por quê:** S1 (o worker não confia no `do`), RV-32.
- **Muda:** `aprumo::handler`, `define_handler!`, `worker.rs`; trybuild `handler_trust_ufcs`.

## D-0082 — Revisão 1 do R4: desconhecido não é limpo nem perdido (2026-12-18)
- **Achado:** o backfill grava `by: null` quando o Event foi apagado, e o handler tratava esse Link estrutural como limpo; e uma execução antes do backfill virava `skipped` para sempre.
- **Escolha:**
  - Limpo exige origem `direct`/`system` **e** `by` conhecido. Link estrutural sem isso: `skipped` (`untrusted`), o Event `aprumo.handler.skipped` ganha o campo `target`.
  - Proveniência não gravada (NULL, antes do backfill): Link estrutural mata a linha `dead` (`provenance_unknown`) antes do `do`; Link `ref` chega com `TargetTrust { known: false }`, e qualquer `if_*`/`trusted()`/`authored_by_causer()` sobre ele mata a linha do mesmo jeito (`HandlerStop::ProvenanceUnknown`). `provenance_unknown` não é `BORN_DEAD`: `Executor::retry_handler` a devolve depois do backfill.
  - Proveniência gravada e ilegível é erro que nomeia o Object (ou Link) e o atributo (`StoredProvenance`, linha `dead`, `stored_provenance`), nunca `many` em silêncio; origem ilegível no backfill nomeia o Event (`StoredOrigin`).
  - Cada lote do backfill que preenche algo grava `aprumo.provenance.backfill` (contagens de Objects e Links).
- **Por quê:** R1, R13 (o passo de adoção não pode perder execuções em silêncio).
- **Muda:** `executor/handler.rs`, `worker.rs`, `executor/backfill.rs`, `executor.rs`; CHANGELOG (passo de adoção: re-tentar as linhas `provenance_unknown`).

## D-0083 — Revisão 1 do R4: `trust.lock` pelo catálogo (2026-12-18)
- **Achado:** o `base check` só via `.trust` escrito no fonte, não o de um `macro_rules!` (de outro crate).
- **Escolha:** `aprumo_cli::trust::from_handlers(handlers, usos_do_fonte)`: a lista é a do catálogo (`HandlerMeta::trusts`), com hash do `expr` que a macro guarda (mesma junção de tokens); o fonte só dá arquivo e linha (`(written by a macro)`, linha 0, quando não acha). `define_handler!` dentro de `macro_rules!` do próprio fonte continua recusado pelo check.
- **Por quê:** RV-32 (nenhum `.trust` sem entrada).
- **Muda:** `aprumo-cli` (`trust.rs`, `lib.rs`), testes `trust.rs` (fixture `trust_app`, ponta a ponta com `run(["check", "--trust-lock", ...])`).

## D-0084 — Revisão 1 do R4: erros de compilação (2026-12-18)
- **Escolha:** `on_unimplemented` de `AsHandle` e `IntoField` nomeia `Tainted` e as três saídas (`if_trusted()?`, `trusted()`, `.trust("motivo")`); o valor de cada campo do `op!` sai com `quote_spanned!` no próprio valor, então o erro aponta a linha do campo. Nomear campo e Operation no texto não dá no Rust estável (os atributos de diagnóstico não recebem nomes); a linha apontada mostra os dois.
- **Muda:** `aprumo::handler`, `define_handler!`, `.stderr` do trybuild.

## D-0085 — Revisão 1 do R4: `if_*` que para a execução inteira (2026-12-18)
- **Achado:** um Object não confiável entre vários encerrava a execução: quem escreve um Link `ref` pode impedir o handler de agir nos outros.
- **Escolha:** formas sem parada, `authored_by_causer()`/`trusted()` → `Option<Handle>`: o `do` pula aquele Object e segue. `if_*()?` segue parando (é o que o autor pediu). Fica como resíduo R7 documentado (plano): com `if_*()?`, um membro da raiz que escreve um Link `ref` adia o efeito do handler para os demais Objects daquela execução.
- **Muda:** `aprumo::handler`, `pass/handler_tainted_optional.rs`, plano (pendências).

## D-0086 — Revisão 1 do R4: menores (2026-12-18)
- `apply`/`check` recusam nomes `__aprumo*` escritos dentro deles (corrigido na revisão 2: uma função auxiliar do app, fora da macro, ainda chama `Authored::__aprumo_read` e forja autoria; é o mesmo buraco do `impl WriteArg` local, na pendência abaixo); motivo do `.trust` numa linha, sem espaço nas pontas; `Input<T>` com `Display` (sem `Default`, no CHANGELOG); OpenAPI da lista descreve `provenance` por linha (só os `fields`); README e doc do `aprumo-cli` com `--trust-lock`; D-0073 registra a divergência da RV-31.
- Desenho §5 e D11: "copiar pela UI" passa a ser "por uma Operation que lê a fonte"; texto colado no input é de quem chama (a base não vê a área de transferência): resíduo escrito no §5.
- Resíduo R7 escrito no desenho: a contagem de autores de um valor derivado muda conforme o que se leu (nunca quem).
- Ficam como pendência (plano, **bloqueia a tag 0.3**, R5): selar `WriteArg`, fechar `Authored::__aprumo_read`/`Input::__aprumo_given` por função auxiliar e tornar `Authors`/`Source` opacos (o código do app pode hoje implementar `WriteArg` e declarar autores; o selo fecharia também o `impl` que o `define_operation!` gera no crate do app, então pede outro desenho).
- O teste `a_read_never_shows_author_ids` procurava os ids curtos dos testes em decimal (`256`) como substring; passou a procurar como token (falhava ao acaso quando outro id continha os dígitos).

## D-0087 — Revisão 1 do R4: testes de ataque e prova por mutação (2026-12-18)
- **Testes de ataque (antes, commit próprio `edaa2fd`):** `a_system_handler_cannot_launder_what_it_was_told_to_trust`, `a_link_written_for_one_owner_is_not_trusted_by_another`, `a_link_made_along_a_path_has_many_authors`, `a_handler_can_pass_over_what_it_cannot_trust`, `a_run_before_the_backfill_dies_and_comes_back_after_it`, `a_backfilled_structural_link_without_its_event_is_not_clean`, `the_backfill_leaves_an_event_with_its_counts`, `a_stored_provenance_that_does_not_read_is_an_error`, `a_hand_written_key_that_was_never_trusted_dies` (Postgres); `the_base_writes_as_a_different_author_for_each_owner`, `input_shows_and_compares_as_its_value`; CLI `a_trust_a_macro_writes_is_read_from_the_catalog`, `base_check_reads_the_lock_end_to_end`; trybuild `handler_trust_ufcs`, `handler_system_authored_by_causer`, `handler_trust_reason_padded`, `apply_authored_read_forged`, `pass/handler_tainted_optional`.
- **Prova por mutação (R20), uma de cada vez, arquivo restaurado:** 21 mutações, todas derrubam testes. Duas sobreviveram na primeira passada e ganharam teste em commit próprio antes de serem provadas de novo: `by_causer` dado a handler `system` (`a_system_handler_never_trusts_the_causer_alone`) e proveniência de Link ilegível lida como desconhecida (`a_stored_link_provenance_that_does_not_read_is_an_error`). As demais: `owner_wrote` aceitando o `System` único; input de handler sem os autores do Link; `system` escrevendo como o `System` único; `to` de Link sempre com os autores do input; estrutural com `by: null` limpo; estrutural NULL `skipped` em vez de `dead`; forma opcional sobre desconhecido seguindo; `trust_undeclared` desligado; `keys_trusted` desligado; `if_authored_by_causer` aceito em `system` (trybuild); motivo com espaço aceito (trybuild); `__aprumo` aceito no `apply` (trybuild); atributo ilegível pulado; backfill sem Event; check lendo só o fonte; Event `untrusted` sem `target`; forma opcional parando a execução; `handler_targets` sem os autores do Link; `Trust::clean` com `&Calls` (trybuild UFCS).

## D-0088 — R3: a mensagem é Object da base, sem tabela nova (2026-12-18)
- **Contexto:** D9 e RV-33 pedem `aprumo.Message`, `aprumo.MessageTo`, o read model `inbox` e as Operations `message.read`/`message.archive`; o plano não diz onde guardar.
- **Escolha:** a mensagem é um Object `aprumo.Message` em `aprumo.objects` (sem pai; `kind` = handler, `fields` = os nomes, `read`, `archived`), com dois Links da base em `aprumo.links`: `aprumo.MessageTo` (para a pessoa) e `aprumo.MessageAbout` (para `self`). **Nenhum valor é copiado:** a leitura busca de novo os `fields` no Object, com a autorização de quem lê agora. Sem tabela nova, então `BASE_GRANTS`, `ROOT_TABLES` e a lint ficam como estão (RLS, partição e FK `(root, id)` já valem; destinatário de outra raiz é impossível pela FK). A migração 0016 (nova, R10) só põe gatilhos de defesa em profundidade: só o worker (`aprumo.worker_partition()` não nulo) cria mensagem e seus Links; nasce não lida, não arquivada, sem pai; depois só `read`/`archived` mudam, de false para true (AP010); os dois Links saem de uma mensagem, um de cada, `MessageTo` para pessoa, e nunca mudam nem somem (AP011). Sem backfill.
- **Por quê:** R1 (menos superfície: nada novo para isolar), localidade (a mensagem segue as regras de qualquer Object), e o resíduo do RV-33 (o corpo lido na hora) já é o desenho.
- **Muda:** `migrations/0016_messages.sql`, `executor/inbox.rs`, desenho §5.1 e B1.

## D-0089 — R3: o que o destinatário precisa ler (RV-33) (2026-12-18; reescrita na revisão 1, D-0093)
- **Escolha:** o worker confere cada destinatário com os grupos dele agora (cargos, grants, policies da raiz; nunca os do causer): `read` em todo Object de alvo com `read` no `uses` e, em `self`, `read` (ou `reference` quando `fields: []`). **Cada destinatário por si (D-0093):** quem lê recebe; quem não lê fica de fora sem rastro; os `op!`, as outras mensagens e o estado da linha não dependem disso. `fields` pede `self => read` (erro de compilação); `Tick` não entrega (não tem `self`). Destinatário só `Person`: o `Recipient` é selado e só existe para handle limpo de `Person` (`define_link!` com `-> Person` dá `PersonPrincipal`); `Contact` e `Tainted` não compilam; `channel: email` não compila até a 0.8.
- **Antes (texto original, recusado na revisão 1):** "tudo ou nada": um destinatário sem leitura deixava a execução inteira `skipped` (`recipient_unreadable`). Era um oráculo sobre a permissão de terceiros (o causer via na própria caixa e no efeito do `op!` se o co-destinatário lia) e deixava qualquer membro suprimir um handler mencionando quem não lê; e `skipped` é final, não "adia".
- **Por quê:** RV-33 ("só entrega se o destinatário tem `read` em todo valor que o handler leu"), R1, R7.
- **Muda:** `worker.rs`, `executor/inbox.rs` (`recipient_reads`), `define_handler!`, `aprumo::handler`.

## D-0090 — R3: grupos da caixa (2026-12-18)
- **Contexto:** RV-33 pede `aprumo.inbox_own` e `aprumo.inbox` em algum cargo quando há `deliver`; D9 diz que cada pessoa lê só as próprias.
- **Escolha:** na 0.3 só existe `aprumo.inbox_own` (ler, marcar lida e arquivar as próprias). O gestor `aprumo.inbox` (ler a caixa dos outros) **não** é implementado nem exigido: abriria leitura de mensagens alheias sem caso de uso no plano (mais restritivo, R1). O `catalog!` recusa handler com `deliver` sem nenhum cargo com `aprumo.inbox_own` (`inbox_unheld`); `define_role!` aceita esse único nome com ponto; `aprumo.inbox_own` não é declarado pelo app (a base o põe na lista de grupos quando um cargo o nomeia). Agente (de pessoa ou de cargo): 403 na 0.3 (RV-33, até a 0.4).
- **Por quê:** R1, R13 (a base não dá o grupo a toda Person em silêncio).
- **Muda:** `define_role!`, `catalog!`, `decl.rs` (`role_group_unknown`, `base_name_taken`), `aprumo::handler::INBOX_OWN_GROUP`; desenho §5.1.

## D-0091 — R3: API, rotas, códigos e quebras (2026-12-18)
- **Rotas:** `GET /r/<raiz>/views/aprumo.inbox` (não arquivadas, mais nova primeiro, `INBOX_MAX_PAGE` = 50, só `cursor`, cifrado como os outros com o read model `aprumo.inbox` e a ordem `id_desc`; outro parâmetro: 400), `GET /r/<raiz>/messages/<id>`, `POST .../read` e `.../archive`. Sem `aprumo.inbox_own`, ou agente: 403 antes de olhar qualquer mensagem; de outra pessoa ou inexistente: o mesmo 404; repetir `read`/`archive`: 409. Events `aprumo.message.delivered`/`read`/`archive` (só ids e nomes). `RESERVED_PREFIXES` ganha `messages` e `handlers` (RV-33).
- **Códigos (sem genérico):** `recipient_unreadable` (`skipped`); `deliver_undeclared`, `deliver_untrusted`, `deliver_not_a_person`, `deliver_without_self`, `too_many_deliveries` (`dead`). Tetos nomeados: `MAX_DELIVER_FIELDS` (16), `MAX_DELIVERIES_PER_RUN` (64).
- **Autoria pelo `deliver` (sem lavagem):** a mensagem leva como autores quem age e os autores do que o `do` leu; o `MessageTo` leva também os autores do Link por onde o destinatário chegou (quem o escolheu). A chave de idempotência de cada entrega é da base (domínio `aprumo/deliver/v1`: raiz, Event ou disparo, handler, índice do `deliver`, volta e pessoa), como a das `Call`s.
- **`.trust` no destino:** a entrada do `trust.lock` é `<handler> deliver<i>.to #<k> <hash> <motivo>`; `TrustAt` troca `op: usize` por `call: TrustCall` (`Op(i)`/`Deliver(i)`), `TrustUse` ganha `deliver`.
- **Quebras (CHANGELOG):** `HandlerMeta` ganha `delivers` (`DeliverMeta`, `Channel`); `TrustAt.op` vira `TrustAt.call`; `HandlerStop::TooManyDeliveries`; `LinkTo::To` de um Link `-> Person` passa a ser `PersonPrincipal`; nomes de cargo com ponto só `aprumo.inbox_own`; prefixos `messages`/`handlers` reservados.
- **Muda:** `aprumo-axum` (`routes.rs`, `openapi.rs`), `executor/inbox.rs`, `worker.rs`, `aprumo-cli` (`trust.rs`), `decl.rs`, CHANGELOG.

## D-0092 — R3: testes de ataque e prova por mutação (2026-12-18)
- **Testes de ataque (antes, commit próprio `52d3ca2`):** os quatro do plano: payload só com os campos listados e que o destinatário lê (`a_mention_reaches_the_inbox_with_the_listed_fields_only`, `a_recipient_who_cannot_read_what_the_handler_read_gets_nothing`, `what_a_message_shows_is_read_again_at_each_read`); outra raiz impossível (`a_message_stays_in_its_root`); A não lê a caixa de B (`nobody_reads_another_persons_inbox`); destino `Tainted` sem `.trust` não compila (trybuild `handler_deliver_tainted`). Mais: `a_message_is_read_and_archived_once`, `the_app_cannot_forge_or_change_a_message`, `a_message_keeps_who_chose_its_recipient`, `a_hand_written_deliver_the_macro_refuses_dies_with_no_message`; trybuild `handler_deliver_{contact,unknown_field,email,no_inbox_role,self_unread,macro}` e `pass/handler_deliver_trust`; CLI `a_trusted_recipient_of_deliver_needs_its_entry`; receita `notify_mention` sem `#[ignore]`. O teste HTTP `messages_over_http_tell_nothing_of_anothers_inbox` veio com a implementação (as rotas não existiam). O teste do CLI esperava a linha 10 do fonte de exemplo; a linha certa é a 9 (contagem errada no teste, corrigida na implementação).
- **Prova por mutação (R20), uma de cada vez, arquivo restaurado (`git checkout`), 36 mutações rodadas, 32 derrubam testes ao fim.** Derrubam desde a primeira passada: `deliver_untrusted` desligado, e só o lado "não limpo" dele; `deliver_undeclared` (índice fora caindo no primeiro); `recipient_unreadable` entregando; filtro de `fields` na leitura; portão do grupo `aprumo.inbox_own`; portão de pessoa sem agente inteiro; `own_message` sem o destinatário; lista sem o destinatário; assunto sem `reference` mostrado; 409 de repetir `read`/`archive`; gatilho "só o worker cria mensagem"; gatilho dos atributos fixos; Links mudando aceitos (gatilho devolvendo a linha); trybuild: `Recipient` para `Tainted`, `inbox_unheld` desligado, `fields` sem `self => read`, `channel: email` aceito como `inbox`, campo inexistente aceito.
  - **Sobreviveram na primeira passada e ganharam teste em commit próprio** antes de serem provadas de novo (todas derrubam agora): nascer lida ou com pai, tipo e `attr_meta` mudando, lida voltando a não lida, Link da base de quem não é mensagem, segundo Link, `MessageTo` para quem não é pessoa, Link escrito pelo app (`338d182`, `the_database_keeps_a_message_as_the_worker_wrote_it`: cada regra exercida pelo papel que passa das anteriores); autores de quem escolheu o destino fora do `MessageTo`, no executor e no worker, e destinatário que só referencia `self` recebendo (`95556c8`, `a_trusted_recipient_keeps_who_chose_it`, `a_recipient_who_only_references_what_the_handler_read_gets_nothing`); `TrustCall::Deliver` lido como `op!` pelo `from_handlers` (`83a9afe`, `the_catalog_tells_a_deliver_from_an_op`).
  - **O "Links nunca mudam" desligado (`IF false`)** sobrevive porque as regras seguintes da mesma função recusam por acaso (`DELETE` cai em "sai de uma mensagem" com `NEW` nulo; `UPDATE` em "um por mensagem"); a mutação que aceita a mudança (`RETURN COALESCE(NEW, OLD)`) derruba os dois testes do banco.
  - **Não provadas, ficam como defesa (plano, pendências):** o lado "não carregado" de `deliver_untrusted` e a metade `on_behalf_of` do portão de pessoa (cada uma coberta pela outra metade: todo limpo foi carregado; só agente tem `on_behalf_of`); `deliver_not_a_person` (um Link `-> Person` não alcança agente: a Operation que o tentaria é recusada, 409); a chave de idempotência da entrega (a linha do outbox muda na mesma transação, então nenhuma execução repete uma entrega gravada); o teto `MAX_DELIVERIES_PER_RUN` (sem teste com 65 menções; a lista de menções tem teto 20 no exemplo).

## D-0093 — Revisão 1 do R3: entrega por destinatário, sem sinal (2026-12-18)
- **Achado (segurança, provado em Postgres):** com o "tudo ou nada" da D-0089 original, a caixa do causer e os efeitos dos `op!` dependiam de um co-destinatário ler ou não (oráculo sobre a permissão de terceiros, e supressão de um handler mencionando quem não lê).
- **Escolha:** cada destinatário por si. Quem não lê é pulado sem Event e sem motivo na linha (nem para administradores: não há o que registrar sem nomear a pessoa; a linha fica `done`). Resíduo (revisão 2): o Event `aprumo.message.delivered` de cada entrega nomeia `to`, e a falta dele indica quem ficou de fora a quem lê os Events da raiz; nenhuma rota lê Events hoje, e o feed da 0.7 não pode mostrar o `to` de uma entrega a quem não é o destinatário ou admin (pendência no plano). Os `op!` nunca dependem da leitura dos destinatários. O código `recipient_unreadable` deixa de existir. Teste de ataque: `a_co_recipient_who_cannot_read_changes_nothing_for_the_others` (o que Ana vê, caixa com o assunto, carimbo do `op!` e linha, é igual com Bruno, que lê, e com Carla, que não lê; nenhum Event `skipped`).
- **Resíduo:** quem pode ler a caixa do destinatário (só ele) vê que recebeu; quem não recebeu não sabe que havia mensagem. O causer não aprende nada sobre os outros.
- **Por quê:** R1, R7, RV-33.
- **Muda:** `worker.rs`, desenho §5.1, D-0089, plano (pendência reescrita), CHANGELOG.

## D-0094 — Revisão 1 do R3: portão, paginação e raiz (2026-12-18)
- **Portão antes de tudo:** nas quatro rotas da caixa, o 403 (sem `aprumo.inbox_own`, ou agente) vem antes de qualquer 400 ou 404: parâmetro que a rota não aceita vira o 400 que o executor dá depois do portão (`inbox` com `ListFrom::BadCursor`), e um id que não é id é procurado como `NO_MESSAGE` (o UUID nulo, que nenhuma mensagem tem: ids são UUIDv7), com o mesmo 404 de uma mensagem que não existe.
- **Paginação:** testada com 51 mensagens (50 e `next`, depois a que falta, sem repetir nem pular); cursor de outro read model ou de outro chamador: 400 (HTTP).
- **Raiz:** o teste de outra raiz passou a usar uma mensagem sem Links e conferir o SQLSTATE exato: `aprumo.MessageTo` para pessoa de outra raiz é recusado pelo gatilho da 0016 (AP011, antes da FK); `aprumo.MessageAbout` para um Object de outra raiz, pela FK composta `(root, to_id)` (23503). Pelo executor, um destinatário de outra raiz não existe: o destino é um handle carregado na transação da raiz (`app.root`), e um handle não se constrói fora do `Scope`; não há caminho a testar.
- **OpenAPI:** `read`/`archive` com respostas próprias (200 com o Event, 400 de parâmetro, 403, 404, 409 "já lida/arquivada", 500; sem `Idempotency-Key`, 422 e 429); a lista e o GET documentam o 400; `subject` com esquema (`type`, `id`, `attrs`, `provenance`).
- **Muda:** `aprumo-axum` (`routes.rs`, `openapi.rs`), testes `inbox.rs` e `http.rs`.

## D-0095 — Revisão 1 do R3: tetos, forma da mensagem e menores (2026-12-18)
- **Um teto só (RV-22):** `op!` e `deliver` contam juntos em `MAX_CALLS_PER_RUN` (64), no `Scope` e de novo no worker (`too_many_effects`). Somem `MAX_DELIVERIES_PER_RUN`, `HandlerStop::TooManyDeliveries` e o código `too_many_deliveries` (mais restritivo; nada publicado).
- **Migração 0016 (ainda não publicada, editada neste PR):** ao nascer, `kind` texto e `fields` lista de textos; numa mudança, `id`, `parent` e `root` não mudam (AP010). Índice parcial `message_to (root, to_id, from_id) WHERE type = 'aprumo.MessageTo'`: a caixa lê em ordem pelo índice, sem ordenar todas as mensagens da pessoa. Resíduo escrito: as arquivadas mais novas que a página entram na varredura (custo só da própria caixa; um teto de varredura fica para quando houver arquivamento em massa).
- **Ordem:** a do id da mensagem (UUIDv7: milissegundo, depois bits ao acaso); duas do mesmo milissegundo vêm numa ordem fixa qualquer. Documentado no `Executor::inbox` e no desenho.
- **Valor gravado ilegível:** `shown()` devolve `StoredValue` (`kind`, `fields`, `read`, `archived`, `about`), nunca um padrão (R13).
- **Macro:** o erro de mais de 16 `fields` diz o número escrito e o teto, no `[...]`. trybuild novos: 17 campos, campo repetido, `deliver` num `Tick`.
- **CLI:** `TrustUse` guarda `call: TrustCall` (no lugar de `op` + `deliver: bool`, **quebra**); `deliver` depois de `.` ou `:` não conta, a mesma regra do `mark_deliver` da macro.
- **Receita `notify_mention`:** escuta `comment.post` (uma execução por comentário). Em `Mention.created` cada execução alcançava todas as menções do comentário: N menções davam N² mensagens. Teste: duas menções num post, uma mensagem por pessoa. Pendência: um handler de `<Link>.created` não alcança só o Link do seu Event.
- **Docs das macros:** `define_handler.md` (sintaxe do `deliver`, `?`, `fields` com `self => read`, sem `Tick`, tetos, `.trust` e `deliver<i>.to`, por destinatário), `define_role.md` (`aprumo.inbox_own`, o único nome com ponto), `catalog.md` (`inbox_unheld`, prefixos), `define_link.md` (`-> Person` dá `PersonPrincipal`); desenho §5 sem a contradição do `do`.

## D-0096 — Revisão 1 do R3: caixa fora do Cedar; RV-33 revista (2026-12-18)
- **Contexto:** a D9 pede o read model `inbox` com `scope: owner(aprumo.MessageTo)`, isto é, a caixa no Cedar (os `forbid` da raiz valeriam). A implementação decide o envelope na base: dono (o `MessageTo`) e o grupo `aprumo.inbox_own` por cargo.
- **Escolha:** registrar a divergência e deixar como pendência (bloqueia a 0.4, quando agentes chegam à caixa). Modelar `aprumo.Message` como entidade Cedar pede tipo da base no esquema, actions novas e snapshots de autorização sob CODEOWNERS; é maior que esta rodada. O que fica fora do Cedar é só o envelope das próprias mensagens (existência, `kind`, nomes dos `fields`, `read`/`archived`); o assunto é sempre relido no Cedar (`<tipo>.read`/`reference`, com os `forbid` da base e da raiz). Um `forbid` da raiz não esconde de uma pessoa o envelope das suas mensagens; não mostra a ninguém mais nada.
- **Rotas em todo app:** as rotas e o OpenAPI da caixa saem mesmo sem cargo com `aprumo.inbox_own` (respondem 403): o roteador é o mesmo para todo app, e um app sem `deliver` não tem mensagens. Mais simples que condicionar; nada a mais é exposto.
- **RV-33 revista:** o plano marca a RV-33 como revista (sem o grupo de gestor `aprumo.inbox`, D-0090; por destinatário, D-0093).
- **Muda:** desenho §5.1 e B1, plano.

## D-0097 — Revisão 1 do R3: prova por mutação e desempenho (2026-12-18)
- **Testes antes:** `814d610` (Postgres, HTTP, trybuild, CLI), depois `fcf4d82` (correção) e o teste de `op!` e `deliver` no mesmo teto.
- **Mutações (uma por vez, restauradas):** derrubam teste: pular a execução inteira por quem não lê; entregar a quem não lê; 400 de parâmetro antes do portão; 404 de id malformado antes do portão; checagem de `kind`/`fields` na 0016 desligada; checagem de `id`/`parent`/`root` desligada (AP010 exato); `:` fora do `after_dot` da CLI; `<=` na paginação; teto de `fields` +1 (trybuild); contagens separadas de `op!` e `deliver` (no `Scope` e no worker); teto do `Scope` desligado com o worker só contando `op!`; checagem de `Tick` desligada; checagem de campo repetido desligada.
- **Sobrevivem sozinhas (defesa em camadas, ficam):** tirar só o teto do `Scope` (o worker pega, `too_many_effects`) e fazer o worker contar só `op!` (o `Scope` pega). Tirar as duas derruba.
- **Inalcançáveis por dado:** o `StoredValue` do `shown()` (os gatilhos garantem a forma) e o destinatário de outra raiz pelo executor (D-0094).
- **Desempenho (job `perf` local, release com `overflow-checks` e `debug-assertions`, uma thread):** a rodada anterior levou 2 345 s; havia 295 bancos de teste esquecidos por mutações interrompidas (2,5 GB), removidos. Depois disso: 1 796 s. O teste de propriedade de agregados leva 589 s no fim do R4 (`7ee3c2d`) e 597 s com o R3, medidos em seguida na mesma máquina: o R3 não pesa (gatilhos da 0016 com `WHEN`, índice parcial). A diferença para os 1 156 s da medição da D-0030 vem de antes do R3 (R1a a R4) e da máquina; nenhum teste novo do R3 é `#[ignore]` nem lento (os da caixa levam de 1 a 3 s).

## D-0098 — R5: autoria que o app não forja (2026-12-18)
- **Contexto (bloqueia a tag 0.3):** depois do R4 sobravam dois caminhos para forjar autoria fora do `define_operation!`: (a) o app implementar `WriteArg` para um tipo seu e devolver `Source::Authored(qualquer)`; (b) uma função auxiliar fora do `apply`/`check` chamar `Authored::__aprumo_read(v, Authors::Listed(..))` ou `Input::__aprumo_given`.
- **Opções:** (1) só selar (fichas de tipo, `__aprumo_*` privados); (2) selar `WriteArg` por argumento e tornar `Source` opaco; (3) a (2) mais o executor conferir cada alegação contra o valor que ele mesmo carregou.
- **Escolha: (3).** Só selar não fecha: `Loaded` e `Viewable` são públicos porque o `aprumo-postgres` (outro crate) os usa, então um `Loaded` falso ainda dá um `Authored` com os autores que quiser. Por isso:
  - `Source` vira `struct` opaca (`Source::derived()`, `claim()`); a alegação (`Claim::Input { field }`, `Claim::Read { object, attr }`; `Claim` é `#[non_exhaustive]`) não leva autores, só aponta de onde o valor veio.
  - `WriteArg<A>` exige `SealedArg<A>` (privado). Implementam: o próprio input de cada Operation (genérico, sempre `derived`) e os tipos dados (`String`, `bool`, `i64`, `Money`, `Qty`, `MoneyDelta`, `QtyDelta`, cada um em si e em `Input<_>`; em `Authored<_>` só os que um atributo guarda, os de `Stored`: um delta nunca é gravado). O `define_operation!` deixa de gerar `impl WriteArg`.
  - `Authored::__aprumo_read` sai; o getter do `define_type!` chama `Loaded::authored::<T>(attr)` (lê o valor gravado com o traço selado `Stored`). `Input::__aprumo_given(campo, valor)` fica (a macro de input o usa, com o nome do campo) e um embrulho inventado vale `derived` salvo o resíduo abaixo.
  - O executor confere: `Input` vale se o valor é o que o input da chamada tem no campo que a alegação nomeia; `Read` vale se um alvo que a Operation lê (com `read`) foi carregado com esse id e o atributo gravado é igual; um delta só vale `Input` se igual ao delta daquele campo do input; o resto (e tudo de uma Operation escrita através) vira `derived`. Os autores de um `Read` são os gravados no banco (`authors_of`), nunca os do embrulho. Nunca mais limpo do que o que foi lido.
- **`Authors` continua público:** é dado, não sumidouro: nada que o app monte com ele chega ao banco.
- **Operation escrita à mão (revisão 1, D-0102):** o executor entrega ao `check`/`apply` só o que a declaração deixa ler; o derivado leva os autores de todo atributo entregue.
- **Resíduo:** um embrulho `Input` feito à mão que nomeia um campo e traz exatamente o valor que o input tem nele vale como esse campo: os autores são os do input (quem chama), não `derived`, ainda que o valor tenha sido calculado do que a Operation leu. É o mesmo valor, com os mesmos autores, que o app gravaria escrevendo `input.<campo>`, que ele sempre pode escrever; não dá ao app nada que o código dele já não pudesse gravar. Desenho §4.
- **Quebras (CHANGELOG):** `Source` deixa de ser `enum`; `WriteArg` selado; `__aprumo_read` some; `__aprumo_given` pede o campo; sem `Authored<MoneyDelta>`/`<QtyDelta>`.
- **Revisão:** "Dúvida nova" de mudança de API pública: a revisão do PR #34 (segurança e DX) faz o papel dos dois revisores; a revisão final de quatro revisores da 0.3 julga de novo.
- **Por quê:** R1, R7, desenho §4.
- **Muda:** `provenance.rs`, `run.rs`, `define_type.rs`, `define_operation.rs`, `executor.rs`, desenho §4, CHANGELOG.

## D-0099 — R5: endurecimento antes da tag (2026-12-18)
- **Cada `.trust` registrado cobre uma chamada:** `keys_trusted` gasta um `.trust` registrado por chamada e por campo de chave (os campos repetidos numa chamada contam uma vez); um `.trust` numa volta do laço não cobre a seguinte. Só importa para `HandlerRun` escrito à mão (a macro exige o `.trust` no argumento). Um `HandlerRun` escrito à mão fica fora do que a macro garante (as entradas do `trust.lock` são as da macro); fechá-lo pediria selar `HandlerRun`, que os testes de ataque usam para escrever o que a macro recusa. O worker só garante que um `.trust` não serve duas vezes.
- **Backfill devolve as linhas:** ao terminar uma raiz, `backfill_provenance` devolve para `pending` até `BACKFILL_BATCH` linhas `dead` com motivo `provenance_unknown`, sem passar do teto `MAX_PENDING_PER_ROOT` (trava a linha de `work_index`), cada uma uma vez só (revisão 1, D-0102); `done` pode vir `true` com linhas ainda `dead` (as que o teto deixou de fora voltam numa chamada seguinte com vaga). O Event `aprumo.provenance.backfill` ganha `requeued` e `rows`. Outras linhas `dead` ficam.
- **Linhas `dead` por página:** `dead_handler_rows_after(cursor)` pagina por `(finished_at, id)` (`DeadCursor`); uma enxurrada de nascidas mortas não esconde uma que pode voltar. `malformed_row` entra em `BORN_DEAD` (`retry_handler` não a devolve; a página diz `born_dead`). Índice parcial `outbox_dead` (migração 0017). A leitura usa o mesmo portão da `structural()` com a trava de associação compartilhada (`admin_read`): não para as Operations da raiz.
- **`STUCK` fica por processo:** as threads presas são do processo; dois workers no mesmo processo as dividem. Mais restritivo (R1). Nota na doc de `MAX_STUCK_RUNS` e no teste; a verificação do `CLAUDE.md` usa `cargo nextest` (um processo por teste).
- **Erros de compilação:** `.id()` num `Tainted` acha um `id()` oculto que exige `ClearedFirst` (selado, sem implementação), e o erro diz as três saídas; o destino do `deliver` passa por `aprumo::handler::recipient`, então o erro aponta o argumento.
- **HTTP:** teste do 429 `too_many_waiting` (handler `after: 1h` no app de teste do `aprumo-axum`).
- **`MAX_DELIVERIES_PER_RUN`:** já coberto: o teto virou `MAX_CALLS_PER_RUN` (D-0095), com testes de 65 efeitos (`a_run_past_the_effects_ceiling_dies_with_no_message`, `an_op_and_the_deliveries_count_together`).
- **Quebras (CHANGELOG):** `Backfill.requeued`, `DeadRow.finished_at`, `DeadCursor`.
- **Muda:** `worker.rs`, `executor/backfill.rs`, `executor/handler.rs`, `executor.rs`, `handler.rs`, `define_handler.rs`, migração 0017, desenho, CHANGELOG.

## D-0100 — R5: pendências adiadas e teto de desempenho (2026-12-18)
- **Dúvida:** as pendências marcadas R5 que não são garantia (nem conserto barato) e o teto de desempenho em release (D-0051): fazer agora ou remarcar?
- **Opções:** (a) fazer todas no R5; (b) remarcar cada uma para a versão onde o tema chega, com o motivo escrito no plano e uma linha no plano da versão; (c) remarcar sem destino.
- **Escolha: (b).** Teto e retenção das linhas que nascem mortas (0.7); aviso do calendário que acaba (0.4); agenda órfã (0.6); recuo do disparo no teto de pendentes (0.7); disputa da trava de `work_index` no arrendamento (0.7: **não medida no R5**; os testes de worker e de justiça em release só mostram que nada piorou, não a disputa); identidade do conjunto de `Tick`s para pular a revisita (0.7); exemplo com `after` e `Tick` (segunda parte do R5, preparo da 0.3); handler de `<Link>.created` que alcance só o seu Link (0.4); filtro e contagem da caixa (0.7); teto de desempenho em release (1.0). Cada uma tem uma linha nas Pendências do plano da versão (`plan-0.4`, `plan-0.6`, `plan-0.7`, `plan-1.0`); a D-0096 (caixa fora do Cedar) também, no `plan-0.4`.
- **Teto de desempenho em release:** fica para a 1.0; o teto de 1,5 s (R22) segue. Medições (job `perf` local, release com `overflow-checks` e `debug-assertions`, uma thread): 12 testes, 12 passam, 2 400 s no total; os de propriedade de 2 000 casos levam 797 s (agregados), 974 s (listas) e 498 s (listas por dono); os de teto, de 1,1 s a 9,1 s cada um no total (cada consulta medida dentro deles fica abaixo de 1,5 s, ou o teste falharia); `backfill_batches_stay_short` 92 s; `a_full_root_never_starves_another_of_its_partition` 4,3 s. O de agregados foi medido de novo na revisão 1 (D-0103): 742 s. Sem número estável do CI, apertar o teto agora seria escolher um valor ao acaso.
- **Por quê:** R1 (nenhuma delas abre brecha), R16b.

## D-0101 — R5: testes de ataque e prova por mutação (2026-12-18)
- **Testes de ataque antes (commit próprio `42db11f`):** trybuild `apply_helper_forges_authored`, `apply_write_arg_forged` (compilavam antes da selagem) e `pass/apply_authorship`; Postgres `a_helper_cannot_make_up_the_authors_of_what_apply_writes` (autores {Carla} gravados antes), `a_trust_in_one_turn_of_a_loop_does_not_cover_the_next` (execução `done` antes), `the_backfill_puts_back_the_runs_that_died_before_it` (linha ficava `dead`), `rows_born_dead_never_hide_one_that_can_be_retried`, `reading_the_dead_rows_does_not_stop_the_roots_operations`.
- **Vieram com a implementação (`bfbd35d`), não antes:** `what_an_operation_written_through_claims_to_have_read_is_derived` e `a_delta_made_up_as_input_is_derived` (caminhos achados ao implementar a conferência), a parte do teto em `the_backfill_puts_back...`, `a_malformed_row_is_born_dead_for_the_admin`, `the_waiting_ceiling_is_answered_fixed` (HTTP), e as mudanças nos `.stderr` de `handler_tainted_id_input` e `handler_deliver_*`.
- **Mutações (uma por vez, arquivo restaurado com `git checkout`):** 15 rodadas, todas derrubam teste. No executor: alegação `Read` não conferida, `Read` sem comparar o valor, `Input` de `Set` não conferida (as três: `a_helper_cannot_make_up...`), `Input` de delta não conferida (`a_delta_made_up_as_input_is_derived`), Operation escrita através rebaixando só `Input` (`what_an_operation_written_through...`). No worker: `.trust` não consumido (`a_trust_in_one_turn...`). No backfill: não devolver (dois testes), devolver qualquer `dead`, ignorar o teto (`the_backfill_puts_back...`). Nas linhas `dead`: página sem cursor (`rows_born_dead_never_hide...`), `malformed_row` fora de `BORN_DEAD` (`a_malformed_row_is_born_dead_for_the_admin`), leitura com a trava exclusiva (`reading_the_dead_rows...`). HTTP: o 429 de espera respondido como `too_many_pending` (`the_waiting_ceiling_is_answered_fixed`). trybuild: `id()` do `Tainted` sem `where Self: ClearedFirst` (`handler_tainted_id_input`); `WriteArg` sem o supertraço `SealedArg` (`apply_write_arg_forged` compila).
  - **Não rodada como mutação:** a remoção de `Authored::__aprumo_read` (o teste `apply_helper_forges_authored` é a prova: o método não existe; devolvê-lo é desfazer a correção, e o caminho de dado equivalente, um `Loaded` falso, é a mutação M1/M2). O selo e a conferência são camadas: com `WriteArg` aberto, o executor ainda rebaixaria uma alegação falsa, e o trybuild é quem pega.
- **Muda:** testes `provenance.rs`, `worker.rs`, `http.rs`, trybuild.

## D-0102 — Revisão 1 do R5: o `apply` recebe só o que pode ler (2026-12-18)
- **Achado (segurança, importante; PoC do revisor):** o derivado e o `readable()` só somavam os autores dos alvos com `read`, mas o executor entregava ao `check`/`apply` o `self`, todos os alvos e o `self` de uma Operation escrita através com atributos e proveniência inteiros. Como `Runnable`, `ApplyContext`, `Operation` e `decl::Write` são públicos e o `catalog!` aceita um `impl Write` escrito à mão, uma Operation sem `read` copiava `self.body` (de um Contact) para `title` com autores só de quem chamou. Também era leitura além do declarado.
- **Opções:** (a) entregar só o que a declaração deixa ler; (b) somar ao derivado os autores de todo `Loaded` entregue, inteiro; (c) as duas.
- **Escolha: (c), começando pela (a), a preferida.** O `self` chega sem atributos (só o id; o handle da macro só usa o id e os setters, e ler `self` pede `self => read`, que o põe entre os alvos); alvo sem `read` chega com o id e só o atributo de que um `reveals` declarado nos seus modos responde (`available`); a Operation escrita através chega sem atributos (não tem alvos). O derivado passa a somar os autores de **todo** atributo entregue, o do `reveals` inclusive: a resposta "cabe/não cabe" vem de `units`, e quem o gravou influi no valor (mais restritivo, R1; antes nem a macro o contava). Nada legítimo quebrou (a suíte inteira passa); o executor segue usando o `Loaded` inteiro para autorizar, conferir invariantes e gravar.
- **Menores da mesma rodada:**
  - **`Input` nomeia o campo** (seg 2): `Claim::Input { field }`; `Input::__aprumo_given(campo, valor)`; o executor só aceita o valor que o input tem naquele campo (antes, qualquer campo igual valia: num domínio pequeno, `bool`, passava por coincidência). Resíduo escrito na D-0098 e no §4.
  - **Backfill devolve cada linha uma vez** (seg 3): coluna `outbox.backfill_requeued` (na 0017, que não foi publicada: editada neste PR, como a 0016 na D-0095); a linha que morre de novo pelo mesmo motivo fica `dead`, só volta com `retry_handler`. O Event do lote lista as linhas devolvidas (`rows`, ids separados por `,`; DX 6).
  - **API (DX 7):** sem `Given`/`WriteArg` para `Authored<MoneyDelta>`/`<QtyDelta>` (um delta nunca é gravado; `Authored<T>` só para os `T: Stored`); `Claim` é `#[non_exhaustive]` (o executor trata uma alegação que não conhece como derivada).
  - **Textos (DX 3, 4, 5, 8):** doc de `Backfill.done` (pode vir `true` com linhas `provenance_unknown` ainda `dead`) e do módulo; "cada `.trust` registrado cobre uma chamada" e o `HandlerRun` escrito à mão fora da garantia (D-0099, §5); resíduo do `Input` reescrito (D-0098, §4); D-0100 no formato Dúvida/Opções/Escolha; diário com o PR; comentário do teste de `STUCK` cita a D-0099.
  - **Planos (DX 1):** uma linha por pendência remarcada pela D-0100 nas Pendências dos planos 0.4, 0.6, 0.7 e 1.0 (o 0.7 e o 1.0 ganharam a seção), e a D-0096 no 0.4.
- **Por quê:** R1, R7, desenho §4.
- **Quebras (CHANGELOG):** `Claim::Input { field }`, `__aprumo_given` com o campo, sem `Authored<MoneyDelta>`/`<QtyDelta>`, Event do backfill com `rows`.
- **Muda:** `executor.rs`, `executor/backfill.rs`, migração 0017, `provenance.rs`, `define_operation.rs`, desenho v35, CHANGELOG, planos, diário.
- **Revisão (revisão final da 0.3, sobre o PR #34):** a regra vale pelo tipo da linha: o atributo de um `reveals` só é entregue quando a action do modo é do tipo do Object carregado (antes, um modo `Stock.reserve` num alvo `Ticket` entregava o `units` do Ticket, porque se buscava pela action do modo e se filtrava pelo nome do atributo); os textos que diziam o contrário foram corrigidos (doc de `ApplyContext`, receita "Aprovação com SLA" do §14, `define_operation.md`, doc de `requeue_unknown`). D-0108.

## D-0103 — Revisão 1 do R5: testes de ataque, mutações e medição (2026-12-18)
- **Testes de ataque antes (commit próprio `b00650e`), cada um falhando pelo motivo certo:** `a_hand_written_operation_cannot_launder_what_self_holds` (o PoC: `title` com {Bruno} e o corpo de {Contact}), `a_hand_written_operation_cannot_launder_what_it_only_references` (o mesmo por um alvo só `reference`), `a_made_up_input_holds_only_for_the_field_it_names` (`true` alegado como `quiet`, igual ao `urgent`), `the_backfill_puts_back_a_run_once` (a linha voltava a `pending`). As duas primeiras afirmam a regra, não a forma da correção: se `title` tem o corpo, tem todos os autores dele.
- **Vieram com a correção, não antes:** `a_hand_written_operation_written_through_reads_nothing` e as asserções de `title` sem mudança nos dois testes à mão (achados pela mutação), `what_a_reveals_answers_from_counts_among_the_authors` (a soma do atributo do `reveals` ao derivado é regra nova, mais restritiva) e a conferência das linhas no Event em `the_backfill_puts_back_a_run_once`. O auxiliar `as_typed_bool` (e os outros do teste) passou a nomear o campo, porque a assinatura de `__aprumo_given` mudou; o corpo dos testes não mudou.
- **Mutações (uma por vez, arquivo restaurado):** 8 rodadas, todas derrubam teste ao fim. Derrubam: `self` entregue inteiro (`..._what_self_holds`); derivado só dos alvos com `read` e o atributo do `reveals` não entregue (`what_a_reveals_answers_from...`); `Input` conferido contra qualquer campo (`a_made_up_input_holds_only...`); backfill devolvendo de novo e Event sem as linhas (`the_backfill_puts_back_a_run_once`). **Sobreviveram na primeira passada e ganharam teste ou asserção em commit próprio (`996bafa`), depois derrubam:** alvo sem `read` entregue inteiro (a asserção neutra passava porque a segunda camada, o derivado com tudo o que foi entregue, cobria; ganhou a asserção de que o `title` não muda, `..._what_it_only_references`); `self` da Operation escrita através entregue inteiro (o executor não exige `read` num alvo `Mode::Operation` de uma Operation escrita à mão; ganhou `a_hand_written_operation_written_through_reads_nothing`, com `ticket.relay` e `ticket.unread` à mão).
- **Medição (DX 2):** sem nenhum banco de teste esquecido (removidos antes), o teste de propriedade de agregados em release (`overflow-checks`, `debug-assertions`, uma thread) leva **742 s** no `r5-final` (`996bafa`) e **712 s** no `main` do R3 (`e4d87ef`, a base da D-0097), medidos em seguida, na mesma máquina, nas mesmas condições. O R5 custa uns 30 s (4 %) nele, dentro do que se espera da conferência das alegações e da entrega filtrada nas escritas que montam os casos; os 597 s da D-0097 vêm de outra hora da máquina (a mesma base mede 712 s agora), não do R5. Os 797 s da primeira medição da D-0100 vieram depois de horas de mutações. A trava de `work_index` no arrendamento **não foi medida no R5** (D-0100; pendência no plano da 0.7).
- **Muda:** testes `provenance.rs` e `worker.rs`, trybuild (`apply_setter_foreign`, `apply_write_arg_forged`: a lista de tipos sem `Authored<MoneyDelta>`).

## D-0104 — Revisão final da 0.3, B1: o `seq` não conta quem lê (2026-12-18)
- **Dúvida (bloqueador da revisão final):** o worker gravava um Event `aprumo.message.delivered` por mensagem escrita; quem lia não recebia e não deixava Event. Toda resposta traz o `seq` da raiz, então o causer (ou qualquer membro que fizesse duas chamadas em volta da execução) via, pela diferença dos `seq`, quantas pessoas puderam ler o Object: o oráculo que a D-0093 fechou na caixa voltava pelo contador.
- **Opções:** (a) um Event por `deliver` pedido, com ou sem mensagem (o Event de quem não recebeu diria "não recebeu", o próprio oráculo para quem lê os Events); (b) um Event só por execução que pediu entregas, recebam todos, alguns ou ninguém; (c) `seq` opaco nas respostas (muda a API HTTP e o protocolo de idempotência, que guarda o `seq`); (d) nenhum Event de entrega (perde a auditoria).
- **Escolha: (b).** `write_message` só grava a mensagem e seus Links; o worker grava, uma vez por execução que pediu `deliver`, `aprumo.message.delivered` com `handler`, `subject`, `messages` e `to` (listas de ids na mesma ordem, vazias se ninguém pôde ler), e guarda o `seq` desse Event na chave de idempotência de cada mensagem. O número de Events da execução depende só do que o `do` pediu.
- **Auditoria dos outros lugares (pedida pela revisão):** nenhuma outra escrita da base faz o número de Events de uma execução de handler depender da permissão de um terceiro. `skipped` (alvo ilegível) e `dead` dependem da autoridade do próprio handler (causer ou dono), não de um destinatário; os `op!` não dependem de destinatário; o `Tick` não entrega. O resíduo geral do contador (a diferença de `seq` diz quantos Events a raiz ganhou entre duas respostas, de qualquer membro, e o de um handler depende das decisões do próprio handler) foi escrito no §5 do desenho (v36).
- **Por quê:** R1 (o mais restritivo que não muda a API), R7 (resíduo escrito), desenho §5.1 (D-0093: o número de Events não pode depender de quem lê).
- **Quebra (CHANGELOG):** a forma do Event `aprumo.message.delivered` (uma por execução, listas).
- **Muda:** `executor/inbox.rs`, `worker.rs`, desenho v36 (§5, §5.1), CHANGELOG.

## D-0105 — Revisão final da 0.3, I1: agente não entrega até a confirmação (2026-12-18)
- **Dúvida (importante):** o §4.1 pede confirmação humana quando um agente põe em marcha um `deliver`, e a confirmação só chega na 0.4. Na 0.3, um handler `causer` de agente (ou um `system` acordado pela Operation de um agente) entregava sem confirmação.
- **Opções:** (a) recusar no worker, antes de qualquer efeito, a execução que um agente pôs em marcha e que pede `deliver` (`dead`, `deliver_by_agent`); (b) recusar na compilação todo handler com `deliver` acordável por Operation com `agents: allow` (fecha demais: a mesma Operation feita por pessoa deixaria de entregar); (c) deixar entregar e documentar (relaxa o desenho, parada 5).
- **Escolha: (a).** A linha do outbox leva `by_agent` no retrato de autoridade (`Snapshot.by_agent`, também no retrato `system`), verdadeiro quando quem age é agente, ou pessoa por um agente dela, ou quando a linha que escreveu a Operation já era `by_agent`: vale por toda a cadeia de handlers (`HandlerOrigin.by_agent`, `handler::Chain`). No worker, logo depois das conferências da declaração e antes de qualquer `op!`, `by_agent` com alguma entrega pedida = `dead` com `deliver_by_agent`. Vale **até a confirmação da 0.4**, que troca a recusa pelo rascunho (pendência no plano da 0.4, que o bloqueia).
- **Por quê:** R1 (mais restritivo; a entrega por pessoa segue igual, teste de controle), desenho §4.1.
- **Muda:** `executor/handler.rs`, `executor.rs`, `worker.rs`, desenho v36 (§4.1), plano 0.4, CHANGELOG.

## D-0106 — Revisão final da 0.3, isolamento do worker (2026-12-18)
- **Dúvida (importante, isolamento 1):** `run_round` parava a volta inteira no primeiro erro de uma raiz. Bastava a linha de uma raiz em `work_index` ficar travada (uma Operation longa dela, um `lock` qualquer) para o arrendamento esperar até o `transaction_timeout` (25P04) e a partição inteira parar a cada volta: uma raiz negava serviço às outras da partição.
- **Opções:** (a) `SKIP LOCKED` na linha de `work_index` (o arrendamento passaria pela raiz em silêncio, sem contar); (b) `NOWAIT` (falha na hora, mesmo numa disputa de microssegundos com a Operation que grava a fila); (c) `SET LOCAL lock_timeout` curto e nomeado nas transações curtas e erro por raiz contado no `Report`.
- **Escolha: (c).** `WORK_INDEX_LOCK_TIMEOUT` = 500 ms (`begin_short`: arrendamento, disparo de `Tick`, marcar `dead`); `run_round` conta a falha de uma raiz em `Report::failed_roots` (contador novo, visível) e segue; só `Error::Client` (conexão), `TooManyStuck`, login errado e relógio adiantado encerram a volta (`ends_the_round`). A espera curta deixa a disputa normal com uma Operation passar; a raiz travada perde a volta e volta na seguinte.
- **Isolamento 2:** `begin_root` passa a recusar o login membro de `aprumo_worker` que pode trocar de papel (`pg_has_role(..., 'SET')`) para `aprumo_app`, `aprumo_worker` ou outro `aprumo_worker_<n>`, ou cujo `current_user` não é o login (a partição vem do `current_user`). Culpados novos em `UnsafeReason::PrivilegedLogin`: `can switch to <papel>` e `current role <papel> is not the login` (o texto evita "SET ROLE", que a lint proíbe no código; o teste de ataque foi ajustado só nesse texto).
- **Isolamento 3:** testes novos em `isolation.rs` (só acrescentados): escrita de uma raiz em `outbox`, `work_index` e `schedules` de outra; `SET ROLE` a partir de um login de worker; e, em `schema.rs`, a 0012 limpando um papel de worker sujo. Passavam já antes: são regressão, não achado.
- **Isolamento 4:** o resíduo de tempo entre raízes da mesma partição (dividem o processo; uma raiz cheia atrasa as outras em até uma volta; quem mede o próprio atraso infere carga de outra) foi escrito no B1 do desenho (v36).
- **Por quê:** R1, R7, desenho B1 (workers particionados limitam o impacto; uma raiz não pode parar as outras).
- **Muda:** `worker.rs`, `lib.rs`, testes `worker.rs`, `isolation.rs`, `schema.rs`, `.config/nextest.toml` (os dois testes de papéis do cluster rodam sozinhos), desenho v36 (B1), CHANGELOG.

## D-0107 — Revisão final da 0.3, I4: nenhuma migração da 0.3 lê tabela da 0.2 (2026-12-18)
- **Dúvida (importante, DX):** a 0016 criava o índice `message_to` sobre todo `aprumo.links` dentro da transação única das migrações (que segura as escritas da tabela enquanto lê cada linha), e a 0015 acrescentava colunas com `CHECK` validado na hora (lê a tabela inteira). Medido no Postgres 17 local, com 3 milhões de linhas: `ADD COLUMN ... CHECK` 415 ms, `ADD CONSTRAINT ... NOT VALID` 1 ms, `CREATE INDEX` parcial 173 ms (cresce com a tabela). O CHANGELOG dizia "só gatilhos, sem backfill". A revisão pede corrigir sem pedir exceção ao dono.
- **Opções:** (a) pedir exceção nomeada (como a D-0001 da 0009): parada, e a revisão pede que não; (b) `CREATE INDEX CONCURRENTLY` e `VALIDATE CONSTRAINT` fora da transação, feitos por `migrate()` depois do commit; (c) índice criado pelo app, à mão (DX pior, e a caixa ficaria lenta em silêncio).
- **Escolha: (b).** A 0016 não cria mais o índice; a 0015 acrescenta as colunas sem `CHECK` e os `CHECK`s `NOT VALID` (mesmos nomes, `objects_attr_meta_check`, `links_provenance_check`), que valem para toda escrita nova. `migrate()` agora: (1) as migrações numa transação, como antes; (2) `CREATE INDEX CONCURRENTLY IF NOT EXISTS` de cada item de `CONCURRENT_INDEXES`; se o índice ficou inválido (construção interrompida) e nenhuma outra sessão o está construindo (`pg_stat_progress_create_index`), `DROP INDEX CONCURRENTLY` e de novo; ainda inválido, `Error::IndexNotBuilt` (novo); (3) `VALIDATE CONSTRAINT` dos `LATE_CHECKS` ainda não validados (não segura escritas). Enquanto outra chamada constrói o índice, esta volta sem esperar (a caixa lê sem o índice até ele ficar pronto). A 0015 e a 0016 não foram publicadas (0.3 ainda sem tag): editadas, como a D-0095 fez com a 0016.
- **Teste:** `no_migration_after_0_2_scans_a_table_of_0_2` lê as migrações 0012–0017 (sem comentários) e recusa índice em tabela da 0.2 e `CHECK` sem `NOT VALID` nela; confere que `message_to` existe e é válido e que os dois `CHECK`s estão validados. `migrate_builds_again_an_index_left_invalid` marca o índice inválido e confere que o `migrate()` seguinte o refaz.
- **Por quê:** desenho B1 ("nenhuma transação longa"; a exceção da 0009 vale só para ela), R1, R7.
- **Muda:** migrações 0015 e 0016, `lib.rs` (`migrate`, `Error::IndexNotBuilt`), `schema.rs`, desenho v36 (B1), CHANGELOG (inclusive a linha "triggers only, no new table, no backfill").

## D-0108 — Revisão final da 0.3, menores e sobras do PR #34 (2026-12-18)
- **Dúvida:** os menores da revisão final e as sobras da revisão do PR #34.
- **Escolhas:**
  - **M1:** um causer sem identidade ligada quando a linha roda não age: `causer_as` confere `roles::has_identity` depois da autoridade, e a linha morre `causer_unauthenticated` (desenho §12.1: sem identidade = não autenticado). Os testes que montavam causers sem identidade ganharam a identidade no preparo (`worker.rs`, `schedule.rs`, `provenance.rs`, `inbox.rs`); o corpo dos testes não mudou, salvo `worker.rs`, onde a identidade de Bruno que um teste ligava passou para o preparo.
  - **M2:** o destinatário precisa de `reference` (ou `read`) em todo Object que o handler tomou, não só nos que leu (`recipient_reads` com `taken`). Exceção: uma pessoa (`aprumo.Principal`) que o handler tomou não pede `reference` (não há action de tipo para ela, e a mensagem nunca a mostra); escrita no §5.1.
  - **(f) `handed()`** segue o tipo da linha (D-0102, linha "Revisão").
  - **(a)–(e):** doc de `ApplyContext` (o `this` sem atributos; alvo sem `read` só com o atributo do `reveals`), receita "Aprovação com SLA" do §14 com `self => read`, `define_operation.md`, doc de `requeue_unknown` (ordem por id), linha "Revisão" na D-0102.
  - **(g):** selar `HandlerRun` ou o aviso do `base check` para handler cujo `RUN` não veio da macro fica como pendência da 0.4 (antes de agentes executarem handlers).
  - **Supply chain:** CODEOWNERS e a conferência do `ci.yml` ganham, só acrescentando, `crates/aprumo/tests/provenance.rs`, `crates/aprumo/tests/handler_run.rs` e `crates/aprumo/tests/macros/fail/`; os testes de ataque deste PR estão em arquivos de `crates/aprumo-postgres/tests/` que já estavam cobertos. O R5 do plano 0.3 dizia "crate `aprumo-worker`": corrigido para o módulo `aprumo_postgres::worker` (RV-11/RV-19). Comentário em `lint.rs` junto das entradas da 0012 com `[0-3]` citando `PARTITION_COUNT` (só comentário; as entradas não mudaram; nenhuma entrada nova em `SANCTIONED`/`EXEMPT_FILES`).
- **Por quê:** R1, R7, desenho §5.1, §12.1, B5.
- **Muda:** `executor/handler.rs`, `executor/inbox.rs`, `executor.rs`, `executor/backfill.rs`, `run.rs`, `define_operation.md`, CODEOWNERS, `ci.yml`, `lint.rs` (comentário), planos 0.3 e 0.4, desenho v36, CHANGELOG.

## D-0109 — Revisão final da 0.3: testes de ataque e mutações (2026-12-18)
- **Testes de ataque antes (commit próprio `3479ba7`), cada um falhando pelo motivo certo antes da correção:** `the_event_seq_tells_nothing_of_what_a_third_party_reads` (diferenças de `seq` 3 e 2 conforme quem lia), `a_causer_with_no_identity_left_acts_for_nobody` (`done` em vez de `dead`), `a_recipient_must_reference_every_object_the_handler_took` (a mensagem chegava), `a_deliver_an_agent_set_off_as_its_causer_dies` e `a_deliver_of_a_system_handler_an_agent_woke_dies` (entregavam), `what_is_handed_follows_the_type_of_the_row` (o `units` do Ticket chegava por um modo de `Stock`), `a_root_held_locked_never_stops_its_partitions_round` (a volta parava com 25P04), `begin_root_refuses_a_worker_login_that_can_change_role` (nenhum culpado), `no_migration_after_0_2_scans_a_table_of_0_2` (o `CHECK` da 0015). De controle ou regressão, já passavam: `a_deliver_a_person_set_off_still_arrives`, `root_a_cannot_write_root_bs_worker_tables`, `a_worker_login_cannot_set_role`, `migration_cleans_dirty_worker_roles`.
- **Ajustados com a correção (nenhum removido):** em `a_causer_with_no_identity_left_acts_for_nobody`, o causer sem identidade passou a ser Eva, uma pessoa nova, porque o preparo do `inbox.rs` agora liga identidade a Bruno, Carla e Diego (M1 quebraria todo teste com causer sem identidade); em `begin_root_refuses_...`, o texto do culpado virou `can switch to <papel>` (a lint proíbe o texto "SET ROLE" no código da base).
- **Vieram com a correção, não antes:** a asserção `failed_roots == 1` e a de tempo (a volta termina antes do `TRANSACTION_LIMIT_MS`) em `a_root_held_locked_...` (o contador e o `lock_timeout` são a forma da correção); a conferência dos `CHECK`s validados em `no_migration_after_...` e `migrate_builds_again_an_index_left_invalid`; `a_row_that_does_not_say_by_agent_still_knows_its_agent` (commit próprio, achado pela mutação abaixo).
- **Mutações (uma por vez, arquivo restaurado com `git checkout`), 17 rodadas, todas derrubam teste ao fim:** Event só quando alguém recebeu (`the_event_seq_...`); `by_agent` do retrato ignorado (os dois `a_deliver_..._dies`); `by_agent` não passado pela cadeia (os dois); identidade do causer não conferida (`a_causer_with_no_identity...`); `taken` ignorado (`a_recipient_must_reference...`); todo erro de raiz encerrando a volta, falha de raiz não contada, sem `lock_timeout` (a volta esperava os 5 s; `a_root_held_locked_...`); culpado `SET` desligado, culpado `current_user` desligado (`begin_root_refuses_...`); índice de volta na 0016, `migrate()` sem a construção concorrente, `CHECK` da 0015 validado na hora, `CHECK`s não validados depois (`no_migration_after_...`); índice inválido não refeito (`migrate_builds_again...`); `reveals` sem conferir o tipo da linha (`what_is_handed_follows...`). **Sobreviveu na primeira passada e ganhou teste em commit próprio, depois derruba:** o worker sem ler o ator (só o `by_agent` do retrato): toda linha nova já diz `by_agent`, então só uma linha que não o diz (escrita antes) mostrava a falta; `a_row_that_does_not_say_by_agent_still_knows_its_agent`.
- **Muda:** testes `inbox.rs`, `worker.rs`, `isolation.rs`, `schema.rs`, `provenance.rs`, `schedule.rs`.

## D-0110 — Rodada 1 do PR #35: uma raiz não fecha a sessão do worker (2026-12-18)
- **Dúvida (isolamento, importante):** a transação de trabalho de uma linha (`run_row`) abria sem `lock_timeout` e tomava a trava de membros e as linhas dos Objects. Com as travas da raiz A seguras (Operations concorrentes dos membros de A no mesmo Object, handler que dá cargo), ela esperava até o `transaction_timeout` (5 s), que no Postgres 17 é FATAL e fecha a sessão; o `release` usava a conexão fechada (`Error::Client(Closed)`), `ends_the_round` encerrava a volta e C, da mesma partição, ficava `pending`. Prova do revisor: 5,03 s e `Err(Storage(Client(Closed)))`.
- **Opções:** (a) `SET LOCAL lock_timeout` nomeado também na transação de trabalho e no `release`, `55P03` transitório; (b) também `SET LOCAL statement_timeout` abaixo do prazo; (c) reconectar quando a conexão cai.
- **Escolha: (a), sem (b) nem (c).** `ROW_LOCK_TIMEOUT` = 1 s em `begin_row`; `release` usa `begin_short` (`WORK_INDEX_LOCK_TIMEOUT`); `55P03` entra em `TRANSIENT_SQLSTATES`; a raiz cuja execução falha de forma transitória deixa o resto do lote para a volta seguinte (senão um lote de 50 esperaria 50 vezes). `ends_the_round` decide pela conexão de fato fechada (`client.is_closed()`), não pela variante `Error::Client`. **(b) não:** `statement_timeout` é configuração protegida pela lint, e mudar a lista `SANCTIONED` é parada; resíduo escrito no B1 (o trabalho da própria linha que passar de 5 s ainda fecha a sessão, limitado pelos tetos da Operation, não pelas travas de outrem). **(c) não:** como o coordenador pediu, a volta encerra; o que mudou é que uma raiz sozinha não consegue mais fechar a conexão pelas travas.
- **Revisão (rodada 2, D-0114):** o resíduo acima estava errado: `lock_timeout` vale por espera, e as esperas de uma linha (membros, outbox, Objects de cada `op!`) somavam além dos 5 s, cada uma abaixo de 1 s; então as travas de outrem ainda fechavam a sessão. Corrigido com o prazo do lado do cliente (`ROW_DEADLINE`), D-0114.
- **Resíduo (DX 1):** uma raiz muito disputada pode perder a vez em toda volta pelo `lock_timeout`; escrito no B1, a medir na 0.7 (pendência no plano 0.7).
- **Por quê:** R1, R7, desenho B1.
- **Muda:** `worker.rs`, testes `worker.rs`, desenho v37 (B1), CHANGELOG, plano 0.7.

## D-0111 — Rodada 1 do PR #35: a volta encerra nos erros do próprio worker e diz quais raízes falharam (2026-12-18)
- **Dúvida (DX I-1, importante):** com a D-0106, `run_round` contava em `failed_roots` erros que são do worker inteiro (`UnsafeSession`, inclusive os culpados novos; `42501`; classe `28`; fuso desconhecido do catálogo), sem guardar o erro; `run` dormia e repetia para sempre sem dizer o culpado.
- **Opções para o operador ver as falhas:** (a) observador em `WorkerSettings` (não cabe: `WorkerSettings` é `PartialEq`, sem `Default`, e um `fn`/closure nele não compara); (b) `run` recebe um callback que ganha o `Report` de cada volta, como o `report_to` do `aprumo-axum`; (c) `run` devolve erro depois de N voltas seguidas só com falhas (esconde uma raiz ruim entre raízes boas).
- **Escolha: (b), mais a conferência no início.** `run_round` confere a sessão uma vez no começo (`check_session`: o `begin_root` sem tocar linha de raiz) e encerra a volta com o erro quando é do worker: sessão recusada, `RootNotApplied`, `42501`, classe `28`, `UnknownZone`, login, relógio, `TooManyStuck`, conexão fechada. A falha de uma raiz vai para `Report::failed: Vec<(RootId, String)>` (SQLSTATE, ou `client`/`storage`; nunca valor), além do contador; `Report` deixa de ser `Copy`. `worker::run(client, executor, settings, report)` entrega o `Report` de cada volta ao callback (quebra; README e CHANGELOG).
- **Por quê:** R7 (nada falha em silêncio), R18 (nada escondido), desenho B1.
- **Muda:** `worker.rs`, `README.md` (a chamada de `run`), testes `worker.rs`, `schedule.rs`, `.config/nextest.toml` (o teste novo que muda o papel do cluster roda sozinho; nota de que esses testes dependem do nextest), desenho v37, CHANGELOG.

## D-0112 — Rodada 1 do PR #35: `migrate()` diz o que falhou depois do commit, e menores (2026-12-18)
- **Dúvida (DX I-2, importante):** `build_concurrent_indexes` descartava a primeira falha (`let _ =`); a segunda subia `Error::Database` cru, sem nomear o índice nem dizer que as migrações já estavam gravadas; `IndexNotBuilt` sem causa; `VALIDATE CONSTRAINT` idem.
- **Escolha:** `Error::IndexNotBuilt { name, source: Option<Box<Error>> }` e `Error::CheckNotValidated { name, source }` (novo); a mensagem diz que as migrações estão aplicadas e que basta rodar `migrate()` de novo; a primeira falha é guardada e vira a causa se a segunda tentativa terminar sem erro mas com o índice inválido. **Sem `lock_timeout` na etapa concorrente:** o `CREATE INDEX CONCURRENTLY` espera as transações abertas, e um teto faria toda base movimentada terminar com índice inválido a cada chamada; esperar é o que o operador espera, e a doc e o CHANGELOG dizem para fechar as transações longas (e que a caixa só fica mais lenta enquanto isso). Pode ser cancelado pelo operador.
- **Menores:** DX 2: a execução que volta depois de gravar não grava outro `aprumo.message.delivered`: a execução tem chave própria (domínio `aprumo/deliver/v1`, `delivered`, raiz, o que a acordou, handler; nada dos destinatários), então se grava o Event depende só da chave da execução, nunca de quem recebeu. DX 3: `index_being_built` filtra `pg_stat_progress_create_index` pelo banco atual. DX 4: o snapshot (horizonte do xmin) da etapa concorrente, resíduo no B1. DX 7: `define_handler.md` diz que, com agente, só a execução que entrega é recusada (antes de qualquer efeito, seus `op!` inclusive); a de só `op!` roda. Iso 4: nota no `.config/nextest.toml` de que os testes que sujam papéis do cluster dependem do nextest. DX 6 (tabela de códigos) fica para o PR de preparo, como pedido.
- **Por quê:** R7, R18, desenho B1, §5.1.
- **Muda:** `lib.rs`, `executor/inbox.rs`, `worker.rs`, `define_handler.md`, `.config/nextest.toml`, testes `schema.rs`, `inbox.rs`, desenho v37, CHANGELOG.

## D-0113 — Rodada 1 do PR #35: testes de ataque e mutações (2026-12-18)
- **Testes de ataque antes (commit próprio `f556abe`), falhando pelo motivo certo:** `a_root_whose_objects_are_held_never_stops_its_partitions_round` (5,03 s, `Client` fechado), `a_round_ends_on_an_unsafe_worker_login_and_names_why` (`Ok` com `failed_roots: 1`), `a_rerun_writes_no_second_delivered_event` (2 Events), `migrate_names_the_index_it_could_not_build` (`Database { 42809 }`).
- **Vieram com a correção:** as asserções de `Report::failed` (`[(A, "55P03")]`) e de `retried == 1` (o lote da raiz para) nos testes de trava.
- **Vieram depois, achados por mutação (commits próprios):** `a_lost_connection_ends_the_round` (o fim da volta pela conexão de fato fechada), `migrate_names_the_check_it_could_not_validate`, `giving_a_row_back_never_stops_its_partitions_round` (o `release` sem `lock_timeout` sobrevivia, porque o arrendamento pula linha travada; o teste trava a linha no instante em que a execução a solta), e a volta sem raiz devida em `a_round_ends_on_an_unsafe_...` (a conferência do início sobrevivia). `a_root_whose_outbox_rows_are_held_...` ficou como regressão do arrendamento (passa por `SKIP LOCKED`).
- **Mutações (uma por vez, arquivo restaurado com `git checkout`), 13 rodadas:** derrubam `begin_row` sem `lock_timeout` e `55P03` fora dos transitórios (`a_root_whose_objects_are_held...`), `release` sem `lock_timeout` (`giving_a_row_back...`), conexão fechada ignorada (`a_lost_connection...`), sessão não conferida no início (`a_round_ends...`, a volta sem raiz devida), as duas camadas da sessão desligadas juntas (`a_round_ends...`), código de falha errado e falha não guardada (`a_root_held_locked...`), lote que segue depois de devolver (`a_root_whose_objects_are_held...`, `retried`), chave da execução não conferida (`a_rerun_writes...`), índice e `CHECK` sem nome (`migrate_names_...`). **Sobrevive, por ser camada:** `UnsafeSession` fora de `the_workers` sozinho (a conferência do início pega o mesmo login antes; `the_workers` só pesa se a sessão ficar insegura entre o início da volta e uma raiz, o que um teste não consegue cronometrar). **Não testável aqui:** o filtro por banco em `index_being_built` (pede uma construção concorrente em outro banco no mesmo instante).
- **Muda:** testes `worker.rs`, `inbox.rs`, `schema.rs`.

## D-0114 — Rodada 2 do PR #35: prazo do lado do cliente para a transação da linha (2026-12-18)
- **Dúvida (isolamento, importante):** `lock_timeout` vale por espera. Uma linha espera várias travas em sequência (membros, outbox, cadeia, `work_index`, os Objects de cada `op!`, até `MAX_CALLS_PER_RUN`), cada uma abaixo de 1 s, e a soma chegava aos 5 s do `transaction_timeout` (FATAL): sessão fechada, volta encerrada, partição parada. Prova do revisor: pedido com 10 lojas, cada uma presa por uma sessão soltada em 0,9 s; 5,12 s e `Err(Storage(Client(Closed)))`, C `pending`. `statement_timeout` não ajudaria (vale por comando) e é protegido pela lint.
- **Opções:** (a) prazo do lado do cliente contado do início da transação da linha e cancelamento do comando em curso pelo protocolo (`CancelToken::cancel_query`); (b) reajustar o `lock_timeout` restante antes de cada comando (não pega um comando longo sem trava, e pede passar o prazo pelo executor inteiro); (c) `statement_timeout` (protegido; parada 5).
- **Escolha: (a).** `ROW_DEADLINE` = 3 s, contados do início de `run_row`; passado o prazo, `within_deadline` cancela o comando em curso e repete a cada `ROW_CANCEL_EVERY` (250 ms) até o trabalho terminar, porque o primeiro cancelamento pode cair durante o `do` (sem comando, o servidor o ignora). Cada cancelamento é esperado (até `ROW_CANCEL_EVERY`) antes de olhar a linha de novo, então o servidor já o recebeu antes do comando seguinte. `57014` já era transitório: a linha volta e a sessão vive. A ordem dos tetos tem teste de unidade (`WORK_INDEX_LOCK_TIMEOUT < ROW_LOCK_TIMEOUT < ROW_DEADLINE`, `ROW_DEADLINE + DO_TIME_LIMIT + 2·ROW_CANCEL_EVERY + 500 ms ≤ 5 s`). **3 s e não 3,5 s:** o pior caso é o prazo cair no começo de um `do` de 1 s, mais um cancelamento perdido e um que espera; com 3,5 s a folga para o FATAL seria de 0 ms.
- **API:** o cancelamento abre conexão própria e precisa do conector TLS com que o app abriu a do worker (`NoTls` ou outro). Opções: parâmetro novo em `run`/`run_round`/`run_pending` (cerca de 46 chamadas, quase todas testes) ou um campo de `WorkerSettings`. **Escolha: campo**, `WorkerSettings::new(..., partition, cancel: QueryCancel)`, com `QueryCancel::new(tls)` genérico sobre `MakeTlsConnect<Socket>` (guarda um fecho; nada de padrão escondido, R18: sem ele não se constrói `WorkerSettings`). `WorkerSettings` deixa de ser `Copy`/`PartialEq`/`Eq` (um fecho não compara); o teste de tetos compara o erro. Quebra, no CHANGELOG e no README.
- **Por quê:** R1, R7, R18, desenho B1.
- **Muda:** `worker.rs`, testes `worker.rs`, `schedule.rs`, `provenance.rs`, `inbox.rs`, `examples/sales/examples/worker.rs`, README (passo 6), desenho v38 (B1), CHANGELOG; revisão na D-0110.

## D-0115 — Rodada 2 do PR #35: a raiz que derrubou a conexão vai para o fim da volta; tentativas sob disputa (2026-12-18)
- **Dúvida:** se a conexão ainda cair durante a linha de uma raiz (cancelamento que não chega, término de fora), a raiz não pode parar as outras para sempre: hoje ela volta a ser a primeira da volta seguinte (ordem por `next_due`) e um processo reiniciado repete a queda.
- **Opções:** (a) reconectar dentro do worker; (b) recuo da raiz no `work_index`, marcado na transação curta do arrendamento; (c) empurrar o `next_due` da raiz no arrendamento.
- **Escolha: (b).** Coluna `work_index.busy_until` (na 0017, não publicada, como a D-0102 fez); o arrendamento de uma linha para trabalho a põe no fim do lease; `one_less_pending` (fim da linha: `done`, `skipped`, `dead`) a limpa; `run_round` ordena primeiro as raízes sem marca vigente (`coalesce(busy_until > now(), false)`), depois por `next_due`/`next_tick`. A devolução (`release`) não a limpa, de propósito: a raiz disputada também vai para o fim até o lease acabar, e não ganha mais uma escrita no índice que poderia falhar. **(a) não:** a conexão é do app (`run` recebe `&mut Client`; o worker não tem a configuração nem as credenciais), e reconectar esconderia a queda do operador; quem refaz é quem reinicia o processo. **(c) não:** `next_tick` ainda escolheria a raiz, e mexer na data de vencimento muda o atraso que `lag` mede.
- **Resíduo, no B1:** a volta onde a conexão cai ainda encerra com o erro; a raiz fica por último até o lease acabar; uma raiz que derrube a conexão em toda linha custa à partição um reinício por volta, sem impedir as outras de serem atendidas. O app pode escrever `busy_until` da própria raiz (já escreve `next_due`): só atrasa a si mesma.
- **DX 1 (tentativas sob disputa):** não gastar a tentativa num `55P03`/`57014` de trava pediria separar a trava de outrem do trabalho longo da própria linha (os dois chegam como `57014` pelo prazo), e uma linha sob disputa contínua nunca morreria (laço sem fim). **Escolha:** escrever: no B1 (resíduo 3) e na pendência da 0.7, com a conta (10 tentativas, `RETRY_BASE` 10 s dobrando: 10·(2¹⁰−1) s ≈ 2,8 h; depois `dead`, volta com `retry_handler`) e a opção de uma tentativa que a disputa não gasta, com teto próprio.
- **Por quê:** R1, R7, desenho B1.
- **Muda:** migração 0017, `worker.rs`, testes `worker.rs`, desenho v38 (B1, colunas do `work_index`), plano 0.7, CHANGELOG.

## D-0116 — Rodada 2 do PR #35: menores de DX (2026-12-18)
- **Escolhas:**
  - **DX 2:** `failure_code` dá o SQLSTATE ou o nome da variante do erro em snake case (`local_time`, `unknown_zone`, `wrong_partition`, `client`, ...), sem o genérico `storage`; a `match` é exaustiva, então uma variante nova não compila sem nome. Só código, nunca valor (teste de unidade com um `LocalTime` que carrega texto).
  - **DX 3:** as leituras do catálogo em `build_concurrent_indexes` (`index_valid`, `index_being_built`) e em `validate_late_checks` também viram `IndexNotBuilt`/`CheckNotValidated` com a causa, e a doc diz "toda falha, as leituras do catálogo inclusive".
  - **DX 4:** README passo 6 com o exemplo mínimo do callback e a frase de que ele é chamado em toda volta, vazias inclusive.
  - **DX 5:** CHANGELOG diz que `TRANSIENT_SQLSTATES` é nova na 0.3 (sem quebra contra a 0.2) e que o tamanho mudou de 4 para 5 na revisão.
- **Por quê:** R7, R18.
- **Muda:** `worker.rs`, `lib.rs`, README, CHANGELOG.

## D-0117 — Rodada 2 do PR #35: testes de ataque e mutações (2026-12-18)
- **Testes de ataque antes (commit próprio `d43bf97`), falhando pelo motivo certo:** `lock_waits_that_add_up_past_the_limit_never_stop_the_round` (a prova do revisor adaptada: 5,12 s, `Client` fechado), `a_rows_own_work_past_its_deadline_never_stops_the_round` (um gatilho de administrador com `pg_sleep` nos Objects de A: 5,03 s, `Client` fechado), `a_root_that_lost_the_connection_is_not_first_again` (toda espera do worker por trava nos Objects de A termina a sessão; na segunda volta, com conexão nova, A vinha primeiro e C ficava `pending`).
- **Vieram depois, achados por mutação (no commit da correção):** `past_its_deadline_a_row_is_cancelled_until_it_ends` (unidade; cancelar uma vez só sobrevivia, porque nos testes de banco o prazo cai num comando) e `a_root_whose_rows_ended_is_not_kept_last` (não limpar `busy_until` no fim da linha sobrevivia: só a ordem da volta seguinte mostra). Para o teste de unidade, `within_deadline` recebe prazo, intervalo e o cancelamento como parâmetros.
- **Mutações (uma por vez, arquivo restaurado da cópia), 7 rodadas válidas (uma oitava, a primeira forma da marca no passado, quebrava o SQL e foi refeita), todas derrubam teste ao fim:** sem cancelamento (os dois primeiros de ataque); `ROW_DEADLINE` de 10 s (os dois e o teste da ordem dos tetos); cancelar uma vez só (`past_its_deadline_...`); sem a ordem por `busy_until` e marca no passado (`a_root_that_lost_...`); marca nunca limpa (`a_root_whose_rows_ended_...`); código genérico para `LocalTime` (`a_failure_code_names_the_variant`). **Não testável aqui:** a leitura do catálogo que falha em `build_concurrent_indexes`/`validate_late_checks` (pede o catálogo falhar entre duas consultas); a mudança é só de embrulho do erro.
- **Muda:** testes `worker.rs`, `worker.rs` (unidade).

## D-0118 — R5, preparo da 0.3.0: data do CHANGELOG (2026-12-18)
- **Dúvida:** o pedido diz `## 0.3.0 — <data>`, mas também "não date a versão como publicada se o `release.md` disser outra coisa". O `release.md` manda só "adicionar a versão ao CHANGELOG"; a 0.2.0 entrou sem data no PR de preparo e ganhou a data depois da tag (D-0038, PR #24).
- **Opções:** (a) a data de hoje no título; (b) `## 0.3.0` sem data, data acrescentada depois da publicação; (c) "unreleased".
- **Escolha: (b).** O título é `## 0.3.0`; a data entra no PR pós-tag, como na 0.2.0.
- **Por quê:** R1 (não afirmar publicação que ainda depende da parada da tag) e o precedente da D-0038. (c) contradiz o pedido de não ter "unreleased".
- **Muda:** `CHANGELOG.md`; item no diário para datar depois da tag.

## D-0119 — R5: o worker confere na partida que o cancelamento chega ao servidor (2026-12-18)
- **Dúvida:** revisão menor do PR #35: o `QueryCancel` pode vir de um conector que não alcança o servidor (outro host, um pooler no meio), e então `ROW_DEADLINE` não cancela nada e a sessão cai no FATAL do `transaction_timeout`. A sugestão era conferir na partida com uma sessão ociosa.
- **Opções:** (a) conferir só que o pedido de cancelamento é enviado; (b) conferir com um comando de verdade: `run` dispara `pg_sleep(CANCEL_PROBE)` (2 s) na própria conexão e manda cancelamentos (o primeiro após `CANCEL_PROBE_FIRST`, 50 ms) até ele terminar cancelado (`57014`).
- **Escolha: (b)**, mais restritiva que a sessão ociosa sugerida (um cancelamento sobre sessão ociosa é ignorado pelo servidor e não prova nada). Recusas novas: `WorkerError::CancelNotSent(erro)` (o envio falhou; guarda o primeiro erro) e `CancelNotTaken` (o comando terminou sem ser cancelado). Ambas encerram a partida, com código em `failure_code`.
- **Por quê:** R1, R18 (o cancelamento é a garantia de `ROW_DEADLINE`; partir sem ele é garantia de papel), desenho B1.
- **Teste antes:** `a_worker_that_cannot_cancel_refuses_to_start` (um `MakeTlsConnect` que sempre falha: antes, `run` partia e ficava rodando). `CancelNotTaken` não tem teste determinístico (pede um pooler que engula o cancelamento).
- **Muda:** `worker.rs`, testes `worker.rs`, desenho v39 (B1), CHANGELOG.

## D-0120 — R5: cancelamento em curso esperado e absorvido (2026-12-18)
- **Dúvida:** `cancel_query` do tokio-postgres só escreve o pedido e fecha; não espera o servidor. Um cancelamento mandado perto do fim da linha pode chegar depois, e cancelar um comando da linha seguinte (da mesma raiz ou de outra).
- **Opções:** (a) esperar cada envio antes de seguir (já era assim, até `ROW_CANCEL_EVERY`), aceitando o resíduo; (b) os envios correm ao lado do trabalho e, no fim, todos são esperados (até `CANCEL_SEND_LIMIT`, 2 s); depois, se algum foi mandado, comandos curtos de nenhuma raiz (`pg_sleep(CANCEL_SETTLE)`, 50 ms, repetido enquanto volta `57014`, até `MAX_SETTLES` = 8) absorvem um sinal atrasado.
- **Escolha: (b).** Desvio da sugestão da revisão (`SELECT 1`): um `SELECT 1` termina rápido demais para que um sinal atrasado o encontre; `pg_sleep` dá ao sinal um comando para cancelar. O resíduo escrito no B1: um sinal que chegue depois de tudo isso cai num comando de outra linha como falha transitória (a linha volta), nunca como efeito pela metade.
- **Por quê:** R1, R7 (resíduo documentado), desenho B1.
- **Teste antes:** unidade `a_cancel_on_its_way_is_never_dropped` (antes: 2 envios começados, 0 terminados). O `settle` não tem teste determinístico (o atraso é corrida).
- **Muda:** `worker.rs`, desenho v39 (B1).

## D-0121 — R5: `max_attempts` com o último código transitório (2026-12-18)
- **Dúvida:** uma linha que morre em `max_attempts` não dizia por quê (disputa de trava, prazo, serialização); o admin não sabe se é disputa ou trabalho longo.
- **Escolha:** `release` grava o SQLSTATE da falha transitória em `outbox.reason` da linha pendente; o arrendamento que a passa do limite grava `max_attempts:<SQLSTATE>` (ou `max_attempts` sem falha conhecida), e o Event `aprumo.handler.dead` leva o mesmo código. Só código, nunca valor.
- **Por quê:** R18 (nada escondido), DX do operador; não abre brecha (o código só vai ao admin).
- **Teste antes:** `a_row_that_dies_of_its_attempts_names_its_last_transient_failure` (antes: `max_attempts`).
- **Muda:** `worker.rs`, tabela de códigos (doc do módulo, `DeadRow`, `define_handler.md`), desenho v39, CHANGELOG.

## D-0122 — R5: reexecução que entrega arquiva sob o Event já gravado (2026-12-18)
- **Dúvida:** uma execução que volta depois de gravar o `aprumo.message.delivered` (a chave da execução já existe) não arquivava as mensagens novas: quem ganhou leitura entre as duas execuções ficava sem a mensagem, mesmo com o Event dizendo "uma por execução".
- **Escolha:** quando a chave já existe, `deliveries_event` registra cada mensagem nova sob o Event existente (`remember` com o mesmo `event`) e não grava segundo Event. A contagem de Events da raiz segue sem depender de quem lê (D-0093).
- **Por quê:** R1 (a garantia "uma por execução" não pode perder entrega), R7.
- **Teste antes:** `a_rerun_files_its_new_messages_under_the_event_already_written` (antes: 0 arquivadas, esperado 1).
- **Mutação:** não arquivar nada na reexecução derruba o teste.
- **Muda:** `executor/inbox.rs`, testes `inbox.rs`.

## D-0123 — R5: `#[non_exhaustive]` nos erros (2026-12-18)
- **Dúvida:** variantes novas de erro quebram todo `match` do app a cada versão.
- **Opções:** marcar todos; marcar nenhum; marcar os que o app só registra.
- **Escolha:** `Error`, `StartError`, `WorkerError` e `SettingsError` ficam `#[non_exhaustive]` (o app os registra ou encerra; uma variante nova não muda o que fazer). `ExecError` fica exaustivo: o `refusal` do `aprumo-axum` faz `match` sem `_` e dá a cada variante uma resposta HTTP pensada; uma variante nova tem de forçar essa decisão (R1, R2), e o app que mapeia `ExecError` também.
- **Por quê:** R1, R2.
- **Muda:** `lib.rs`, `executor.rs`, `worker.rs`; CHANGELOG (quebra: `_` nos `match`).

## D-0124 — R5: RV-35 (`aprumo.dead_handlers`) substituído por `dead_handler_rows` (2026-12-18)
- **Dúvida:** a RV-35 pedia um read model da base `aprumo.dead_handlers` no grupo `aprumo.ops_view`. O R1b fez `Executor::dead_handler_rows` (D-0060) e o R5 `dead_handler_rows_after` (D-0099), sem read model nem grupo.
- **Escolha:** registrar a substituição: a leitura é do `Executor`, com o portão de `role_admin` com step-up (mais estrito que um grupo `aprumo.ops_view`, R1), paginada por cursor; o read model, o grupo e a rota HTTP ficam para o feed da 0.7, que decide quem vê o quê (pendência no plano 0.7). A tabela de códigos (`skipped`/`dead`/nasce morta) que a RV-35 pedia está na doc do módulo `worker`, em `DeadRow` e na doc do `define_handler!`.
- **Por quê:** R1; nada de grupo da base sem caso de uso e sem o feed.
- **Muda:** plano 0.7 (pendência), doc.

## D-0125 — R5: `BORN_DEAD` público, `ROW_DEADLINE` das Operations de handler, `busy_until` na devolução (2026-12-18)
- **Escolhas:**
  - `BORN_DEAD` (os motivos de quem nasce morta) fica público em `executor` e reexportado em `worker`, com a doc de cada código; `DeadRow::born_dead` aponta para ele.
  - A doc diz que as Operations que o `op!` chama correm dentro de `ROW_DEADLINE` (3 s, desde o início da linha), além do `do`.
  - `run_round` documenta que a raiz cuja linha foi devolvida (falha transitória, prazo) também vai para o fim: `busy_until` só é limpo quando a linha termina (D-0115). Resíduo de ordem, nunca de correção.
- **Por quê:** R18.
- **Muda:** `executor/handler.rs`, `executor.rs`, `worker.rs`, `define_handler.md`, CHANGELOG.

## D-0126 — R5: critério da rustdoc pública (2026-12-18)
- **Dúvida:** a rustdoc publicada citava o plano ("plan 0.3, RV-22", "D-0068", "review of PR #35", "milestone R2"), sem sentido para quem lê no docs.rs, e "before 0.3 milestone R2"/"written before 0.3 R4" para o que agora é "antes da 0.3.0".
- **Escolha:** em `///` e `//!` não entram referências ao plano, a decisões, a marcos nem a revisões; vão para um comentário `// Refs: ...` logo depois do bloco de doc (o rastro fica para quem mantém). Marcos viram versão ("before 0.3.0"). Referências ao desenho (`design §5`) ficam: o desenho é público no repositório. Feito em todo o código (itens públicos e privados), por script conferido à mão.
- **Por quê:** R18; DX de quem lê a doc publicada.
- **Muda:** `crates/*/src`, docs das macros.

## D-0127 — R5: exemplo de ponta a ponta com `after`, calendário e `Tick` (D-0100) (2026-12-18)
- **Escolha:** `examples/sales` ganha `define_calendar! { br_business }` (feriados nacionais 2026–2027), `review_stale_orders` (`system`, `after: 2 business_days(br_business)`), `morning_round` (`Tick("0 6 * * 1-5", tz: br_business)`, sem chamadas: um `Tick` não lê Objects) e `tell_new_seller` (`causer`, `deliver` à pessoa do Link `Seller`). `seller` e `director` ganham `aprumo.inbox_own` (o director precisa dele para dar `seller` sem escalar). `examples/worker.rs` roda duas voltas: a primeira (3 `done`, 1 `skipped`), lê a caixa da vendedora; envelhece as linhas e a agenda **pelo app com `begin_root`** (nada de `SET`/`set_config` fora da lint, como os testes do R2; a R27 segue com o dono, D-0066), e a segunda dispara o `after` e o `Tick`.
- **Achado no caminho:** o `base fix` recusava qualquer handler cujo `do` tivesse `deliver(..., fields: [...])` (o leitor do `do` não pulava o fecho). Teste antes (`a_handler_that_delivers_is_read`, em `aprumo-cli/tests/fix.rs`) e correção (`skip_closure`). `base explain <handler>` passa a mostrar cada `deliver`.
- **Testes instáveis:** os `pg_stat_activity` de `tests/worker.rs` que derrubam/cancelam sessões passam a filtrar `datname = current_database()`; testes paralelos derrubavam o worker uns dos outros.
- **Por quê:** D-0100 (exemplo prometido para o preparo da 0.3), R27 pendente com o dono.
- **Muda:** `examples/sales`, `aprumo-cli` (`fix.rs`, `explain.rs`), testes.

## D-0128 — R5: testes de ataque e mutações do preparo (2026-12-18)
- **Testes antes (commit próprio `958315b`), falhando pelo motivo certo:** `a_worker_that_cannot_cancel_refuses_to_start` (o worker partia sem cancelamento: tempo esgotado em 5 s), `a_row_that_dies_of_its_attempts_names_its_last_transient_failure` (`max_attempts` em vez de `max_attempts:57014`), `a_rerun_files_its_new_messages_under_the_event_already_written` (0 arquivadas), unidade `a_cancel_on_its_way_is_never_dropped` (0 terminados de 2).
- **Mutações (uma por vez, arquivo restaurado), todas derrubam teste:** M1 sem a conferência na partida e M2 conferência que aceita comando não cancelado (`a_worker_that_cannot_cancel_refuses_to_start`); M3 envios em curso descartados (`a_cancel_on_its_way_is_never_dropped`); M4 `release` sem código e M5 morte no arrendamento sem o código (`a_row_that_dies_of_its_attempts_...`); M6 reexecução que não arquiva (`a_rerun_files_...`).
- **Não testável aqui:** o `settle` (o atraso do sinal é corrida) e `CancelNotTaken` (pede um pooler).
- **Muda:** testes `worker.rs`, `inbox.rs`, `worker.rs` (unidade).

## D-0129 — Rodada 1 do PR #36: correções (2026-12-18)
- **Dúvida (DX 1):** a lista de quebras do CHANGELOG comparava com estados intermediários da `main` (o que mudou entre marcos da 0.3), não com a 0.2.0.
- **Escolha:** "Breaking changes (against 0.2.0)" só com o que quebra código ou comportamento da 0.2.0, conferido com `git show v0.2.0:...`: `<Marker>Given` no `apply`/`check`; setters de `Text` com `impl Given<String>` (na 0.2.0 era `impl Into<String>`); `Loaded`, `Effect`, `decl::Write::effect`, `wire::encode_object`, `ApplyContext`; campos novos de `OperationMeta`/`LinkMeta`/`Declarations`; variantes novas de `ExecError`, `StartError`, `Error` e o `non_exhaustive` dos dois últimos; nomes reservados; `context.via`; `aprumo/` e os 429 no HTTP; `provenance` no `GET` e nas listas; `create_root` como `System` da raiz. Saíram (são API nova da 0.3, descrita como é em "What is new"): worker (`WorkerSettings`, `run`, `Report`, `WorkerError`, `SettingsError`), tipos de handler, `Source`/`Claim`/`WriteArg`/`Authored`/`Given`, `TrustUse`, mensagens, `BORN_DEAD`, `TRANSIENT_SQLSTATES`, `base check` com `.trust` (`.trust` não existia na 0.2.0).
- **Dúvida (DX 4):** em `work`, um `settle` que falha (8 `pg_sleep` cancelados) descartava o desfecho da linha. **Escolha:** gravar antes de propagar: `work` roda o `settle`, depois `record` (marca `dead` ou devolve a linha; a que terminou já está gravada) e só então devolve o erro do `settle`. Se a própria gravação for cancelada, a linha fica arrendada até o lease acabar e volta. Resíduo escrito na doc de `MAX_SETTLES`. **Sem teste:** provocar 8 cancelamentos atrasados seguidos é corrida (como o `settle` na D-0120).
- **Seg 1:** CHANGELOG e doc de `CANCEL_SETTLE`/`MAX_SETTLES` dizem que o cancelamento atrasado é limitado, não impossível (como o B1 do desenho v39). **Seg 2:** CHANGELOG e README dizem que o `to` do `aprumo.message.delivered` não deve ser mostrado a ninguém além do destinatário ou de um admin. **Seg 3:** a exceção de pessoa no "reference every Object it took".
- **DX 2:** as linhas de lista mostram `provenance` (o README e a doc do `define_read_model!` diziam o contrário). **DX 3:** as âncoras restantes em rustdoc (`R13`, `R18`, `R23`, `R27`, `D3`, `D4`, `plan-leitura Ln`, `plan M5b`, `M4b`, "decision 6/10", "the plan") foram para `// Refs:` pelo critério da D-0126. **DX 6:** o passo de listar as raízes entrou no passo 5.
- **Seg 4 (`base fix`):** o `do` era pulado até a primeira vírgula de topo, e `helper::<A, B>(x)` sem chaves falhava. **Escolha:** ler o `do` como expressão, com os argumentos de cada `deliver(...)` apagados antes (como o `define_handler!` faz com a marca), e seguir nas entradas depois dele. Teste antes: `a_do_with_a_turbofish_is_read` (falhava: `unreadable`). Mutação: `blank_deliver` que devolve os tokens intactos derruba `a_handler_that_delivers_is_read`.
- **Por quê:** R1, R7, R18.
- **Muda:** `CHANGELOG.md`, `README.md`, `define_read_model.md`, `worker.rs`, `fix.rs`, testes `fix.rs`, rustdoc em `crates/*/src`.

## D-0130 — Caixa interna por agente vira confirmação (RV2-1) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** a D2 do plano deixava a caixa interna fora da confirmação; a pendência D-0105 e o §4.1 do desenho pedem a troca da recusa `deliver_by_agent` pelo rascunho, "até para a caixa interna".
- **Opções:** (a) caixa fora da confirmação (D2 do rascunho); (b) toda entrega posta em marcha por agente vira confirmação; (c) (b), menos quando o único destinatário pedido é a pessoa delegante.
- **Escolha:** (c) (atribuição corrigida pela D-0172: o dono não escolheu nada nesta revisão; a escolha foi do revisor, e a exceção relaxa o §4.1). Os testes `a_deliver_of_a_system_handler_an_agent_woke_dies` e `a_deliver_an_agent_set_off_as_its_causer_dies` mantêm o nome; a asserção vira "nada entregue e existe uma confirmação para X" (mais forte). Agentes seguem com 403 na própria caixa e nas rotas dela; a D-0096 passa a "bloqueia a chegada de agentes à caixa" (pendência no plano 0.9); `aprumo.message.read`/`archive` sem agentes; a caixa não ganha action de gestor no Cedar.
- **Por quê:** desenho §4.1 e §5.1 (o desenho vence o plano), R1, parada 5 (renomear teste de ataque).
- **Muda:** plano 0.4 (D2, C2c, pendências), plano 0.9 (pendência); desenho no C2c (R30).
- **Revista pela** D-0172 (a exceção da delegante sai; vale a opção (b)).

## D-0131 — Efeitos de handler confirmados no worker, `awaiting_confirmation` (RV2-2) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** o 202 síncrono cobria a cadeia `causer`, que só roda no worker; como confirmar o efeito de um handler?
- **Opções:** (a) 202 para a cadeia `causer` inteira, rodando os handlers na proposta; (b) 202 só para a Operation e as aninhadas, e cada efeito de handler vira confirmação própria no worker.
- **Escolha:** (b), pelas regras (R1, R8, §4.1; atribuição corrigida pela D-0172). Estado novo `awaiting_confirmation` no outbox, com teto `MAX_AWAITING_CONFIRMATION` contado no balde de quem causou (nunca de quem confirma); no teto, a linha espera com recuo até `CONFIRMATION_WAIT_CEILING` sem gastar tentativa. Confirmada, volta a `pending`; o worker roda o `do` de novo e age só se o conjunto de efeitos for o confirmado (senão `skipped` `confirmation_changed`); vencida, `dead` `confirmation_expired` com Event. Execução confirmada: ator = agente (`on_behalf_of` P), autoridade = retrato ∩ agora ∩ quem confirma, `by_agent` em toda linha. Revogação do agente ou da delegação, ou P sem o grant, cancela; presa ao id do Link de delegação. GRANTs e policy de partição do worker nas tabelas novas.
- **Por quê:** desenho §4.1 (reexecuta e reautoriza; a autoridade reduzida propaga), §5, R1, R8.
- **Muda:** plano 0.4 (D2, D3, C2c); formato do outbox (dois revisores no C2c); desenho §4.1 e §5 no C2c.

## D-0132 — Step-up preso à confirmação e clientes de UI humana (RV2-3) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** um step-up recente qualquer, de qualquer cliente, confirmava qualquer confirmação dentro da janela (achado B1 do atacante).
- **Opções:** (a) só a janela de step-up; (b) `auth_time` posterior à criação e ao GET, um uso por `auth_time`, só clientes de UI listados; (c) (b) com RAR (RFC 9396).
- **Escolha:** (b). O confirm exige `auth_time` > `created_at` e > `shown_at` do GET que gerou o `display_hash` (`aprumo.confirmation_views`); cada `(principal, auth_time)` confirma uma só (`aprumo.confirmation_step_ups`, exige maior que o último). `HttpSettings` ganha a lista explícita de clientes de UI humana (`azp`/`client_id`), sem `Default`, validada na partida: só eles usam as rotas de quem confirma. GET sem step-up. RAR fica pendência.
- **Por quê:** desenho §12.1 (step-up só interativo do humano), R1, R13, R18. Completa o desenho (mais restritivo).
- **Muda:** API pública (`HttpSettings`), formato (duas tabelas), desenho §12.1 no C2b.

## D-0133 — A proposta roda a Operation inteira numa transação desfeita (RV2-4) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** até onde a chamada do agente vai antes do 202?
- **Opções:** (a) só até o Cedar e a leitura dos alvos; (b) a Operation inteira com a autoridade do agente, desfeita no fim, ignorando só a recusa estrutural do que a confirmação cobre.
- **Escolha:** (b): 403/404/409/422/429 saem iguais aos de sempre, nunca 202; versões lidas na proposta são conferidas de novo ao gravar a confirmação.
- **Por quê:** R1, R2 ("nunca 202 para o proibido").
- **Muda:** plano 0.4 (D3, C2a).

## D-0134 — Versão do Object e hashes da confirmação (RV2-5, RV2-11) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** o que é a "versão" de um alvo e como calcular `op_hash`/`display_hash`.
- **Opções:** (a) `seq` do último Event do Object (pede ler Events); (b) coluna `objects.version` por gatilho; (c) hash dos atributos.
- **Escolha:** (b): `objects.version` incrementada por gatilho em todo UPDATE, nula até a primeira escrita, sem backfill (D-0107); criar ou remover Link incrementa as duas pontas; `target_versions`, `read_versions` e `display_hash` a usam. `op_hash` = SHA-256 de `aprumo/confirmation/v1` ‖ JCS de `{op, self, input, decl}`, com `decl` o hash da declaração (Operation, aninhadas, handler): catálogo mudado cancela. `display_hash` em `aprumo/confirmation/display/v1`, sobre tudo o que o GET mostrou, com o input canônico inteiro. JCS mínimo próprio (só inteiros), sem dependência nova. O C2a confere que AP005/AP010 não olham `version`.
- **Por quê:** desenho §4.1, B1, R10, R12, R24, R27.
- **Muda:** formato persistido (dois revisores no C2a), desenho §4.1 e B1 no C2a.
- **Revista pela** D-0156 (versão só na ponta `from`, recálculo dos efeitos).

## D-0135 — Recusa estrutural no executor; `confirmed_by` reservado (RV2-6) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** a RV-3 do rascunho punha a recusa "agente não faz estrutural" num `forbid` Cedar lendo `context.confirmed_by`.
- **Opções:** (a) `forbid` Cedar com `context.confirmed_by`; (b) recusa no executor, com entrada própria `propose`/`confirm`.
- **Escolha:** (b). `execute` continua recusando o agente com o mesmo erro (testes antigos intactos, inclusive `an_agent_never_creates_structural_links`); `confirmed_by` é reservado como `via` (o `context:` do app não o declara; executor grava por último; trybuild).
- **Por quê:** R1, R13, parada 5 (testes de ataque antigos), desenho §12.1.
- **Muda:** plano 0.4 (RV-3 revista, D3, C2a); desenho §12.1 no C2a.

## D-0136 — Confirmações em tabela, imutáveis, com retenção e lista da base (RV2-7) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** onde e como guardar as confirmações, e quem as lista.
- **Opções:** (a) Objects da base; (b) tabela própria (precedente D-0096).
- **Escolha:** (b), com as colunas da D3 do plano. Gatilho AP012 (padrão AP010): colunas de identidade e autoridade imutáveis, estado só de `pending` para um final, para todo papel menos o dono do banco (testes envelhecem por ele, R27). `SELECT ... FOR UPDATE` e troca de estado na transação da Operation; chave de idempotência do efeito derivada do id. Retenção `CONFIRMATION_RETENTION` (30 d); `input` no `SHRED_INVENTORY` (linha no plano 0.6). Lista: read model `aprumo.confirmations_pending`, decidido pela base; grupo `aprumo.confirmations_own` explícito num `define_role!` (exigido pelo `catalog!`); por cargo, membros atuais conferidos na hora; agentes 403; lista e GET concordam (proptest).
- **Por quê:** R11, R13, R21, regra do roteiro (`SHRED_INVENTORY`), desenho §4.1.
- **Muda:** formato (dois revisores no C2a), planos 0.4 e 0.6, desenho §5.1 (segundo nome `aprumo.*` num cargo) e B1 no C2a.
- **Revista pela** D-0153 (AP012 para todo papel; vencimento por inserção) e D-0169 (ciclo de vida, gatilho do INSERT, DELETE).

## D-0137 — O que quem confirma vê e precisa ler (RV2-8, RV2-9) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** destinatários mostrados: os pedidos ou os filtrados? E o que quem confirma precisa ler?
- **Opções:** (a) filtrados; (b) pedidos, com o filtro na entrega. Leitura: (a) só alvos e destinatários; (b) tudo o que a computação leu.
- **Escolha:** destinatários pedidos (b), travados no hash; quem confirma lê todo Object que a computação leu (`uses` com `read`, aninhadas, caminhos), alvos e destinatários, senão 404 idêntico (inclusive campo de input que aponta para Object ilegível).
- **Por quê:** R7 e D-0093 (os filtrados reabririam o oráculo de quem lê o quê), desenho §4.1 (conteúdo inteiro), R2.
- **Muda:** plano 0.4 (D4).

## D-0138 — Event da Operation confirmada e `granted_by` (RV2-10) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** como o Event e o `granted_by` registram agente e quem confirma.
- **Opções:** (a) só o agente; (b) campos `aprumo.confirmation` e `aprumo.confirmed_by` no Event, `granted_by` = quem confirma, agente nos autores e no Event.
- **Escolha:** (b), sem mudar o formato da cadeia.
- **Por quê:** R6, R10, desenho §3.2 e §4.1.
- **Muda:** plano 0.4 (D3).

## D-0139 — `agents: confirm` explícito (RV2-12) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** a Operation que pede confirmação declara isso, ou basta `agents: allow`?
- **Opções:** (a) `agents: allow` e a base infere; (b) `agents: confirm` obrigatório quando a cadeia síncrona pede confirmação (e para marcar qualquer Operation).
- **Escolha:** (b); `confirm: human` vira essa chave. Erro do `catalog!` com culpado e conserto, trybuild, CHANGELOG antes/depois (bank `open`, `appoint`, `dismiss`; `freeze` no C4).
- **Por quê:** R13, R16, regra do roteiro.
- **Muda:** API das macros (0.x, caminho no CHANGELOG), plano 0.4.

## D-0140 — API Rust e HTTP das confirmações (RV2-13) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** assinaturas, rotas, corpos, status e Events não estavam fixados.
- **Opções:** (a) deixar para o marco; (b) fixar no plano.
- **Escolha:** (b): `Outcome` vira enum `#[non_exhaustive]` com `Done`/`Pending`; `ExecError` `#[non_exhaustive]`; `Executor::propose/confirm/reject/confirmation/pending_confirmations/confirmation_state`; tabela de rotas com ordem dos status (401 de step-up recente antes de olhar o id); rota de estado só para o agente que propôs (`pending|closed` e o `seq` quando confirmada); estado `failed` para 403/409/422 da reexecução; 409 `confirmation_stale`; corpos fixos dos 429; Events `requested/confirmed/rejected/cancelled/expired`; expiração calculada na consulta; OpenAPI com 202 só em `agents: confirm`.
- **Por quê:** R2, R12, R13, R16, R17, desenho §12 e §13.
- **Muda:** API pública (dois revisores no C2a e no C2b), plano 0.4.
- **Revista pela** D-0154 (`Proposal`) e D-0171 (`confirm` devolve `Outcome`).

## D-0141 — Tetos da confirmação (RV2-14) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** quais tetos, onde contam e se o app muda o TTL.
- **Opções:** (a) só o teto por hora; (b) tetos de pendentes, por hora, por cargo e de espera no worker, todos nomeados.
- **Escolha:** (b): `MAX_PENDING_CONFIRMATIONS` 50, `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR` 60 (criadas, por pessoa representada, agentes somam nela), `MAX_PENDING_CONFIRMATIONS_PER_ROLE` 200, `MAX_AWAITING_CONFIRMATION` 50, `CONFIRM_TTL` 24 h (o app não baixa na 0.4), `CONFIRMATION_RETENTION` 30 d, `CONFIRMATION_WAIT_CEILING` 1 h. Bucket `write`: 0.7. Valores no README e no OpenAPI.
- **Por quê:** R14, desenho §0 e §4.1.
- **Muda:** plano 0.4, plano 0.7 (pendência).
- **Revista pela** D-0157 (`CONFIRMATION_WAIT_CEILING` passou a 24 h de espera total).

## D-0142 — RV-9 e `owner` para si viram perguntas ao dono (RV2-15, RV2-21) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** a RV-9 (handler `system` com estrutural em `ops`) e dispensar a confirmação do `owner` para si em Object criado pela mesma Operation, por agente.
- **Opções:** (a) fazer na 0.4; (b) não fazer, perguntar ao dono, seguir pela opção mais restritiva.
- **Escolha:** (b). A RV-9 relaxa o §5 e remove casos de trybuild sob CODEOWNERS; dispensar a confirmação relaxa o §12.1. Na 0.4: `system` sem estrutural nem `sensitive`; `owner` para si por agente pede confirmação a cada pedido (o `base explain` avisa).
- **Por quê:** parada 5, R1.
- **Muda:** plano 0.4, diário ("Para o dono").

## D-0143 — `HandlerRun` escrito à mão: erro do `base check` (RV2-16, pendência D-0108) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** selar `HandlerRun` ou conferir no `base check`?
- **Opções:** (a) selar (quebra testes de ataque que montam `HandlerRun` à mão); (b) erro do `base check` (R16b); (c) aviso.
- **Escolha:** (b), no C2c.
- **Por quê:** R16b, parada 5 (não mexer em teste de ataque), R1.
- **Muda:** plano 0.4 (C2c), CLI.

## D-0144 — `Tainted` por `by_agent` e o PR da R1 (RV2-17, RV2-18) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** o que chega `Tainted` e como fica a exceção da R1.
- **Opções:** (a) só `origin = by_agent`; (b) `by_agent`, ou algum autor `Agent`, ou autores `many`/desconhecidos.
- **Escolha:** (b) (falhar fechado); alvo por `unique(lookup)` sobre atributo de agente chega `Tainted` e a confirmação mostra a proveniência. Forma da API no C3 com os dois revisores. O C3 abre um PR separado que substitui a exceção da R1 pelo texto da D5; parada 5, aberto para o dono; não feito agora.
- **Por quê:** R1, desenho §5, parada 5.
- **Muda:** plano 0.4 (D5, C3).

## D-0145 — Revogação de principal (RV2-19) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** forma, rotas, restaurar e o que a revogação cancela.
- **Opções:** restaurar: (a) devolve tudo; (b) só tira o estado `revoked` e devolve só a quem já tinha identidade; (c) só tira o estado, nada volta, e a identidade seguinte pede outro humano.
- **Escolha:** (c), a mais restritiva. Biblioteca (`revocation_effects`, não CLI); 409 para dar algo a revogado; destinatário revogado não recebe (como quem não lê) e a confirmação com destinatário revogado responde 409 e é cancelada; worker confere na hora (`principal_revoked`), sem varrer o outbox; lotes de `MAX_REVOKE_LINKS` (500); estado `revoked` com dois revisores; equipes na 0.5; rota futura com prefixo novo.
- **Por quê:** R1, R6, R8, R14, R18, B1, desenho §7 e §12.1.
- **Muda:** plano 0.4 (D7, C5), plano 0.5 (pendência); desenho §7 e §12.1 no C5.

## D-0146 — Linhas `deliver_by_agent` da 0.3 ficam finais (RV2-20) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** o que fazer com as linhas `dead` `deliver_by_agent` gravadas pela 0.3.
- **Opções:** (a) migração que as marca (lê o outbox dentro da transação, contra a D-0107); (b) o código as trata como finais (`retry_handler` recusa, como as `BORN_DEAD`).
- **Escolha:** (b), e o CHANGELOG traz a consulta para o operador listá-las antes de atualizar.
- **Por quê:** R1 (uma linha velha geraria confirmação de algo antigo), B1.
- **Muda:** plano 0.4 (C2c, C6).

## D-0147 — `confirm-access` no CI e com a feature desligada (RV2-22) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** o que vale com a feature desligada e como o CI a exercita.
- **Opções:** (a) recusa em execução, como hoje; (b) erro de compilação do `catalog!`; (c) erro do `base check`.
- **Escolha:** (b), com culpado e conserto; `explain` e OpenAPI descritos nos dois estados; passo novo no `ci.yml` com `--features confirm-access` (só acrescenta). `examples/bank` `freeze` passa a `agents: never`.
- **Por quê:** R16b, R13, parada 5 (D6 atrás de feature).
- **Muda:** plano 0.4 (D6, C4), `ci.yml` no C4.

## D-0148 — `display` com efeito (RV2-23) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** o marcador `display` é aceito e ignorado hoje; a confirmação de alvo `reference` mostra o quê?
- **Opções:** (a) nada além do id; (b) os atributos `display`, e erro quando o tipo não tem nenhum.
- **Escolha:** (b): erro do `catalog!` para Operation `agents: confirm` com alvo `reference` de tipo sem `display`; principal pelo id (a UI resolve; a doc diz).
- **Por quê:** RV-4, R13, R16.
- **Muda:** plano 0.4 (D4, C2a); desenho §3.1 no C2a.

## D-0149 — Agente por cargo só pela biblioteca; Unicode; rejeitar (RV2-24, RV2-25) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** agente por cargo pela HTTP, texto enganoso na visão e quem rejeita.
- **Opções:** (a) agente por cargo também pela HTTP, visão sem marca, qualquer pessoa da lista rejeita; (b) só biblioteca, marca de caracteres invisíveis, rejeitar só quem poderia confirmar
- **Escolha:** agente por cargo só pela biblioteca na 0.4 (token HTTP na 0.9/0.10); a visão marca `Text` com caracteres bidi ou de largura zero (teste); `reject` só por quem poderia confirmar, com `rejected_by` gravado.
- **Por quê:** R1, R6, R29.
- **Muda:** plano 0.4, plano 0.9 (pendência).

## D-0150 — Marcos: C1 de testes, "Pronto quando", exemplos, CHANGELOG (RV2-26, RV2-27) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** como os marcos provam que terminaram.
- **Opções:** (a) marcos como no rascunho (C2 único, sem "Pronto quando"); (b) "Pronto quando" em todos, C2 dividido, exemplos de ponta a ponta
- **Escolha:** C1 vira testes (proptest R21) e registro (a interseção já está na `main`); tabela "Pronto quando" em todos; C2 dividido em C2a (biblioteca), C2b (HTTP) e C2c (worker e caixa); roteiro de ponta a ponta no `examples/bank` (`tests/execution.rs`, `tests/http.rs`) e `curl` no README; testes com `deliver(email)` reescritos com efeitos da 0.4 (e-mail na 0.8); lista obrigatória do CHANGELOG no C6.
- **Por quê:** `docs/autonomia.md` (ciclo, dividir marco grande), R19, R21, R29, parada 6.
- **Muda:** plano 0.4, plano 0.8 (pendência).

## D-0151 — Itens da D-0100, menores e nomes da base (RV2-28 a RV2-30) (revisão do plano 0.4, rodada 1, 2026-12-18)
- **Dúvida:** os itens da D-0100 sem marco, os menores da revisão e a inconsistência de nomes `aprumo.*`.
- **Opções:** aviso do calendário: (a) no C6; (b) para a 0.5. Nomes: (a) renomear as estruturais antigas na 0.4; (b) só as novas com `aprumo.*`, renome na 1.0.
- **Escolha:** `HOLIDAY_WARN_DAYS` = 90 no C6 (aviso, não brecha); `<Link>.created` só com o seu Link vai para a 0.5 (E4). Nomes (b). Menores: "duas na mesma requisição" fixa 404; `confirm` fora de `ops`/`op!` e recusado com `via == "handler"`; vencida e de outra raiz dão 404; retry nunca executa efeito direto; renovação com os mesmos grupos não cancela; objetivo sem "cliente MCP"; `explain` separa os dois momentos; 202 da idempotência relê `expires_at`; resíduo do `requested` no `seq` como no B1; visão mostra a proveniência dos alvos lidos.
- **Por quê:** R14, R16b, R29, R10, parada 6, regra de decisão 3.4.
- **Muda:** planos 0.4, 0.5 e 1.0 (pendências).

## D-0152 — `writes_access` explícito (RV3-1) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** qual Operation é estrutural por `access`: toda Operation sobre um tipo com atributo `access`, ou só a que o escreve?
- **Opções:** (a) toda Operation sobre o tipo (bank `deposit` viraria estrutural); (b) declaração explícita `writes_access: [campo, ...]`; (c) inferir do `apply`.
- **Escolha:** (b). Só a Operation que declara ganha o setter do campo `access` e só ela é estrutural por `access`, conferido na compilação; `access_writes` em execução fica como segunda barreira; handlers `system` usam o mesmo critério. Trybuild dos dois casos. Bank: `deposit` segue `agents: allow`; `freeze` declara `writes_access: [frozen]`. CHANGELOG com passo de upgrade.
- **Por quê:** R13, R16, R1, desenho §3.1 e §5 (completa; pendência de desenho do C2a).
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D2, D6, C2a, C4, C6); API das macros.
- **Revista pela** D-0162 (`writes_access` só para agentes; `system` com o critério de hoje).

## D-0153 — Vencimento testado sem envelhecer pelo dono (RV3-2) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** o teste de confirmação vencida pedia envelhecer pelo papel dono do banco (R27), o que a lint não aceita sem o dono (D-0066) e o AP012 impede.
- **Opções:** (a) exceção nomeada na lint (parada, D-0024); (b) inserir pelo papel do app, em `begin_root`, com `created_at` no passado, e CHECKs que impedem estender a validade.
- **Escolha:** (b), precedente D-0056/D-0066. CHECK `expires_at = created_at + CONFIRM_TTL` e CHECK `created_at <= now()`. O AP012 passa a valer para todo papel (revê a ressalva da D-0136). Junta-se ao item R27 aberto em "Para o dono"; sem exceção nova na lint.
- **Por quê:** R27 (pendente com o dono), D-0024, R1.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D3, C2a, RV2-7), diário; formato da tabela.
- **Revista pela** D-0169 (`created_at <= now()` passou de CHECK para o gatilho do INSERT).

## D-0154 — `Proposal` em vez de mudar `Outcome` (RV3-3) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** transformar `Outcome` em enum quebra todo chamador de `execute`.
- **Opções:** (a) `Outcome` enum (RV2-13); (b) `Outcome` como hoje e `enum Proposal { Done(Outcome), Pending { .. } }` para `propose`/`confirm`.
- **Escolha:** (b), `#[non_exhaustive]`.
- **Por quê:** regra de decisão (muda menos o publicado), parada 6, R13.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2a, C6, RV2-13); API pública.
- **Revista pela** D-0171 (`confirm` devolve `Outcome`).

## D-0155 — Retrato v2 do outbox (RV3-4) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** o retrato da 0.3 não sabe o agente de origem nem a delegação, de que dependem a exceção da delegante e o cancelamento.
- **Opções:** (a) inferir da linha que escreveu; (b) retrato v2 com agente de origem, `on_behalf_of`, id do Link de delegação e grupos reduzidos; linhas v1 `by_agent` mortas.
- **Escolha:** (b). Linha v1 com `by_agent = true`: `dead` `snapshot_outdated`, com Event, não retentável com o retrato v1; o CHANGELOG manda drenar o outbox. Autoridade da confirmação de handler `system` = `owner` ∩ delegação de origem ∩ quem confirma.
- **Por quê:** R1, R10, desenho §4.1.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2c, C6); formato do outbox.
- **Revista pela** D-0172 (o retrato v2 não alimenta mais exceção da delegante).

## D-0156 — `objects.version` só na ponta `from` e recálculo dos efeitos (RV3-5) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** incrementar as duas pontas de um Link disputava linhas populares (Principal, Message) e virava oráculo; e a versão não pegava filho novo que muda os efeitos.
- **Opções:** (a) as duas pontas (RV2-5); (b) só `from`, sem Links e linhas da base, e recalcular os efeitos no confirm.
- **Escolha:** (b). Gatilho `NEW.version := coalesce(OLD.version, 0) + 1` (ignora a do app), `IS NOT DISTINCT FROM`, testes de versão nula. No confirm, compara só os efeitos que pediram confirmação e seus argumentos; outro `op!` comum não vira `confirmation_changed`. Medido no `perf`, número no CHANGELOG.
- **Por quê:** R1, R7, R10, R22, desenho §4.1.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D3, C2a, C2c); formato.

## D-0157 — Teto de espera total e limites contando só o que vale (RV3-6) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** a linha do worker podia esperar vaga para sempre, e `awaiting_confirmation` enchia `MAX_PENDING_PER_ROOT`.
- **Opções:** (a) esperar sem fim; (b) teto total, `dead` retentável, limite por raiz próprio.
- **Escolha:** (b): `CONFIRMATION_WAIT_CEILING` = 24 h total, depois `dead` `confirmation_wait_exceeded` com Event, retentável; recuo sem gastar tentativa (até 1 h por passo); `awaiting_confirmation` fora de `MAX_PENDING_PER_ROOT`, com `MAX_AWAITING_CONFIRMATION_PER_ROOT` = 500; limites contam só `pending AND expires_at > now()`; cargo cheio: espera até o teto.
- **Por quê:** R14, R1, B1.
- **Muda:** plano 0.4 (D3, C2c).

## D-0158 — Proposta: step-up de `access` para quem confirma; sem sonda grátis (RV3-7, RV3-10) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** o que a proposta desfeita ignora, e como ela não vira oráculo gratuito.
- **Opções:** (a) ignorar só a recusa estrutural; (b) ignorar também o step-up de `access` que libera `sensitive` (vale para quem confirma); contra a sonda: erro de compilação com `reveals`/`unique` sobre campo pessoal, taxa por proposta, `allocate` desfeito.
- **Escolha:** (b) e as três medidas contra a sonda.
- **Por quê:** decisão do dono do §3.1 (D6), R7, R1.
- **Muda:** plano 0.4 (D3, C2a).

## D-0159 — Proposta que ninguém confirma: 403 (RV3-8) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** um agente podia propor algo que nenhum humano com `aprumo.confirmations_own` pode confirmar.
- **Opções:** (a) a delegante confirma sem o grupo (menos restritiva); (b) `catalog!` exige o grupo no `owner` de handler `system` que gera confirmação, e `propose` dá 403 quando P não tem o grupo.
- **Escolha:** (b); a recusa não depende de Object (R2). CHANGELOG cita a exigência.
- **Por quê:** R1, R2, R13.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D3, C2a, C6); API das macros.

## D-0160 — Step-up: primeira vista, segundos inteiros, consumo atômico, `client_id` (RV3-9) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** detalhes do step-up preso à confirmação (RV2-3) deixavam corridas e brechas.
- **Opções:** (a) a RV2-3 como estava (última vista, comparação livre, `azp` ou `client_id`); (b) as regras abaixo
- **Escolha:** vista `INSERT ... ON CONFLICT (confirmação, pessoa, display_hash) DO NOTHING` (só o primeiro `shown_at`); `auth_time > floor(shown_at)` sem tolerância; consumo atômico `UPDATE ... WHERE last_step_up IS NULL OR last_step_up < auth_time RETURNING` (nada = 401), gatilho monotônico, teste de 10 concorrentes; vale só para a última confirmação vista antes de `auth_time`; claim só `client_id` (RFC 9068), ausente = fora da lista, confirm sem ela 403; step-up de cliente fora da lista = `step_up_at = None` para toda `sensitive`; "GET, step-up, GET, confirm" passa; receita OIDC no README; Known limits: um step-up por confirmação.
- **Por quê:** desenho §12.1, R1, R2, R7, R13.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D3, C2b, C6); `HttpSettings`, formato.
- **Revista pela** D-0165 (`client_claim` por `Issuer`) e D-0168 (primeira e última vista).

## D-0161 — Menores da rodada 2 (RV3-11 a RV3-19) (revisão do plano 0.4, rodada 2, 2026-12-18)
- **Dúvida:** estado para o agente, `display` de Person, AP012, identidades na vista, proveniência da mensagem, fixture `share`, `BORN_DEAD`, exemplo sales, 503 e resíduos.
- **Opções:** as indicadas pelos revisores, cada uma a mais restritiva ou a mais explícita
- **Escolha:** estado do agente `pending | confirmed | rejected | closed` (vencida → `closed`; confirmada com efeito `skipped` → `confirmed`; confirmações de worker não aparecem para ele; 404 idêntico só para quem não é o agente); exceção escrita do `display` para Person, com trybuild; AP012 também em `delegation`, `owner_role`, `recipients`, efeitos e `read_versions`, views append-only, step-ups só crescem; vista com identidades `(iss, sub)`; proveniência da mensagem na caixa; `share` do fixture como `agents: confirm` com as asserções de `an_agent_never_creates_structural_links` intactas; `BORN_DEAD` como `&'static [&'static str]`; sales `place` como `agents: confirm`; corpo do 503 do confirm no OpenAPI; Known limits com "dois principais = dois humanos" e "LLM com o token da UI = a pessoa".
- **Por quê:** R1, R7, R13, R16, parada 5, parada 6.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2a, C2b, C2c, C6).

## D-0162 — `writes_access` só para agentes; barreiras em execução (RV4-1) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** a D-0152 aplicava `writes_access` a handlers `system`, o que muda o §5 e trybuild sob CODEOWNERS (parada 5).
- **Opções:** (a) só para agentes, `system` com o critério de hoje, mais barreiras; (b) para todos (D-0152).
- **Escolha:** (a). Em execução, `access_writes` sem `writes_access` que cubra o campo recusa qualquer ator (num handler, `dead` `call_structural`; teste com `HandlerRun` à mão e mutação); `creates: true` com `access` no input exige `writes_access` (trybuild); action sobre `access` não compila; o `init` segue do app. Revê a D-0152.
- **Por quê:** parada 5, R1, R13, R16, R20.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D2, C2a, C6).

## D-0163 — Confirm síncrono compara o conjunto inteiro de efeitos (RV4-2) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** a D-0156 comparava só os efeitos que pediram confirmação também no confirm síncrono.
- **Opções:** (a) só os que pediram confirmação; (b) o conjunto inteiro resolvido no síncrono, o relaxamento só no worker.
- **Escolha:** (b): escritas, Links, aninhadas, ids de destino e argumentos. Teste do filho novo de `T` depois do GET (409) e controle.
- **Por quê:** desenho §4.1, R1.
- **Muda:** plano 0.4 (D3, C2a).

## D-0164 — Taxa de toda proposta antes da execução (RV4-3) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** propostas recusadas não contavam em nenhum teto: sonda grátis.
- **Opções:** (a) só as criadas; (b) `MAX_PROPOSALS_PER_PERSON_PER_HOUR` contando toda proposta, antes da execução desfeita.
- **Escolha:** (b), 120 por pessoa (agentes somados), transação curta separada, 429 `too_many_proposals` antes dos erros da Operation; tabela da RV2-13 corrigida; OpenAPI e Known limits.
- **Por quê:** R7, R14, R2, regra do roteiro.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (D3, C2a, C2b, C6); API HTTP.

## D-0165 — `step_up_clients` e `client_claim` por `Issuer` (RV4-4) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** a D-0160 fixava só `client_id`; há IdPs que só emitem `azp`.
- **Opções:** (a) só `client_id`; (b) `client_claim: ClientId | Azp` por `Issuer`, explícito, sem `Default`.
- **Escolha:** (b), com `HttpSettings::step_up_clients`; claim ausente = fora; passo numerado no CHANGELOG; `sensitive` com cliente fora da lista dá 401. Revê a D-0160 nesse ponto.
- **Por quê:** R13, R18, R1, desenho §12.1.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2b, C6); `HttpSettings`.

## D-0166 — Retrato v1 e v2; workers 0.3 parados (RV4-5) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** como tratar linhas v1 e processos misturados.
- **Opções:** (a) matar toda v1 `by_agent`; (b) aceitar v1 e v2, matar só a v1 posta em marcha por agente (`by_agent` ou ator agente), sem misturar processos.
- **Escolha:** (b): `dead` `snapshot_outdated` só para v1 de agente; v1 de pessoa ou `System` normal; `after` antigo vale; parar todos os workers 0.3 antes da migração; consulta no CHANGELOG; o teste `a_row_that_does_not_say_by_agent_still_knows_its_agent` mantém o nome, sobre linha v2.
- **Por quê:** R1, R10, parada 5, parada 6.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2c, C6); formato do outbox.

## D-0167 — `no_confirmer` (RV4-6) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** confirmação de worker sem ninguém que possa confirmar.
- **Opções:** (a) esperar o teto; (b) `dead` `no_confirmer` na hora, retentável.
- **Escolha:** (b); README avisa do 403 para pessoa só com grant.
- **Por quê:** R1, R13.
- **Muda:** plano 0.4 (C2c, C6).

## D-0168 — Primeira e última vista (RV4-7) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** "vista por último" e a primeira linha de step-up tinham corridas e casos falsos.
- **Opções:** (a) uma coluna; (b) `shown_at` (piso) e `last_shown_at` (ordem) por pessoa, e INSERT inicial antes do UPDATE.
- **Escolha:** (b); testes C1/C2/C1 (passa) e A/B/A (401), 10 concorrentes na primeira vez; `shown_at` em `ConfirmationView`; README e Known limits (script hostil na UI, relógio do IdP, sem tolerância).
- **Por quê:** desenho §12.1, R1, R7, R13.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2b, C6); formato e API.

## D-0169 — AP012 para todo papel e ciclo de vida da linha (RV4-8) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** imutabilidade, INSERT, DELETE e retenção das confirmações.
- **Opções:** (a) AP012 com exceção do dono e CHECKs; (b) para todo papel, regras no gatilho, DELETE por papel de limpeza
- **Escolha:** AP012 vale para todo papel, inclusive o dono (migração que o desligue pede entrada sancionada na lint, do dono: possível parada futura); INSERT pelos papéis do app e do worker só `pending` e sem `confirmed_*`/`rejected_by`; `created_at <= now()` no gatilho; DELETE só pelo papel de limpeza, nunca de `pending` ou mais nova que a retenção; vistas e step-ups em cascata; na 0.6, apagar dado de titular = apagar a linha (plano 0.6); restore B4 traz linhas finais (resíduo, como AP010).
- **Por quê:** R9, R11, D-0024, desenho B4.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2a, C6), plano 0.6.

## D-0170 — Fila do worker com `awaiting` em `work_index` (RV4-9) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** como o worker acha as linhas em espera sem varrer, e o confirm de worker com fila cheia.
- **Opções:** (a) varrer o outbox; (b) contador e prazo em `work_index`
- **Escolha:** `work_index.awaiting` e `next_due` = menor `expires_at` em espera (D-0107); confirm de tipo `worker` com fila cheia: 429 `too_many_pending`, confirmação `pending`; Known limits do grupo pequeno que enche o teto.
- **Por quê:** B1, R7, R14.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2c, C6); formato.

## D-0171 — Menores finais (RV4-10 a RV4-16) (revisão do plano 0.4, rodada 3 final, 2026-12-18)
- **Dúvida:** identidades na vista, retorno do `confirm`, erro da RV3-10, escopo do 403, `objects.version`, CHANGELOG e PR do marco.
- **Opções:** as indicadas pelos revisores, cada uma a mais restritiva ou a mais explícita
- **Escolha:** `sub` de terceiros só com `role_admin` (senão `iss` e rótulo do app; se aparecer, a vista entra no `SHRED_INVENTORY`); `confirm` devolve `Outcome` (no tipo `worker`, o `seq` do `confirmed`, `created = None`); erro da RV3-10 com porquê e conserto, no `personal` do input já na 0.4, atributos de tipo na 0.6; o 403 da RV3-8 só em `agents: confirm`; `objects.version` ignora tipos `aprumo.*` e o `revoked` do C5 não a muda; CHANGELOG com "Upgrading from 0.3, in order" (sete passos); o PR de cada marco lista os fixtures e `.stderr` sob CODEOWNERS editados, com o motivo.
- **Por quê:** R1, R5, R13, R16, R29, parada 5, parada 6.
- **Revisores:** conferir com os dois revisores no PR do marco (API pública ou formato).
- **Muda:** plano 0.4 (C2a, C2b, C5, C6), plano 0.6; `confirm` (API).

## D-0172 — Caixa interna sem exceção para a delegante; atribuições corrigidas (revisão de coerência do PR #37, 2026-12-18)
- **Dúvida:** a D-0130 escolheu a exceção "a entrega posta em marcha por agente entra sem confirmação quando o único destinatário é a pessoa delegante" e a atribuiu ao dono, assim como a D-0131. O dono não escreveu nada sobre a 0.4 nesta revisão, e a exceção contraria a letra do §4.1 ("`deliver` sempre pede confirmação" para agente externo).
- **Opções:** (b) toda entrega posta em marcha por agente vira confirmação, inclusive para a própria delegante; (c) a exceção da D-0130 (relaxa o §4.1: parada 5).
- **Escolha:** (b). A exceção sai da D2, da RV2-1, da RV2-2, do C2c (entrega e teste) e do retrato v2, que continua pelo cancelamento por delegação e pela autoridade. A pergunta vai para "Para o dono" no diário e na tabela de paradas do roteiro; até a resposta, vale (b). No plano 0.8, e-mail para si é decisão da 0.8, sem relaxar o §4.1. As atribuições "escolhida pelo dono" da D-0130 e da D-0131 estão corrigidas no texto delas; a escolha (b) da D-0131 segue, por R1, R8 e o §4.1.
- **Por quê:** parada 5 (relaxar o desenho), R1, `docs/autonomia.md` (só conta como do dono o que ele escreve na sessão).
- **Revisa:** D-0130 (escolha) e a atribuição de D-0130 e D-0131.
- **Muda:** plano 0.4 (D2, C2a, C2c, RV2-1, RV2-2, RV3-4, Para o dono), plano 0.8 (pendência), diário, roteiro.

## D-0173 — C1: a interseção do §12.1 conferida por testes (C1, 2026-12-19; revista na rodada 1 da revisão do PR #38)
- **Dúvida:** a interseção do §12.1, já na `main` (RV2-26), faz exatamente o que o desenho diz, em Operations e leituras de agente? E como cobrir os quatro testes de ataque do C1 sem duplicar os que já existem?
- **Opções:** (a) só testes novos, um por ataque; (b) citar os que já cobrem e reforçar o que falta, mais o proptest contra o modelo puro.
- **Escolha:** (b).
  - Já cobriam: `an_agent_loses_what_its_person_loses_and_expires` (perde o grant, perde junto), `an_agent_acts_with_the_delegated_part_of_its_persons_authority` (delegar grupo que não tem em lugar nenhum), `an_agent_uses_only_the_delegated_groups` (grupo por cargo fora da delegação), `an_agent_needs_its_person_among_the_callers` e, em parte, `tokens_and_identities_are_checked_before_anything` (`act` sem delegação nenhuma). Listas, listas `owner`, agregados e `forbid` em aninhada e em agregado já tinham testes de agente: `lists.rs` (`a_list_is_exactly_what_the_rules_allow`, com agentes no modelo; `an_agent_lists_only_within_its_delegation`; `a_root_forbid_hides_rows_from_an_agent_in_a_read_list`), `owned_lists.rs` (`an_agent_lists_its_persons_rows_only_with_the_group_delegated`, `an_agent_without_the_own_group_lists_nothing`, `a_root_forbid_hides_rows_from_an_agent_in_an_owner_list`), `aggregates.rs` (`an_agent_asks_with_the_group_delegated_and_its_event_names_both`, `a_root_forbid_holds_for_an_agent_in_an_aggregate`) e `grants.rs` (`a_root_forbid_holds_for_an_agent_in_a_nested_operation`, `a_root_forbid_on_agents_holds_for_a_persons_agent`).
  - Novos em `crates/aprumo-postgres/tests/grants.rs`: `an_agent_without_a_group_its_person_holds_by_grant_is_refused`, `an_agent_loses_a_grant_its_person_loses_at_the_next_call_reads_included` e `a_delegation_with_a_group_its_person_lacks_is_refused_whole` (lista mista recusada inteira; a delegação gravada continua exatamente a anterior, conferida em `roles::delegation`; o cargo do grupo recusado, dado depois, não chega ao agente; grupo só por grant pode; grupo perdido não pode mais; agente não delega). Em `crates/aprumo-axum/tests/http.rs`: `an_act_other_than_the_registered_one_is_401` (com delegação registrada: outro agente, outra pessoa, `act` que é pessoa, `act` sem identidade, papéis trocados, `parent` inexistente, GET da caixa e de uma mensagem, `renounce`, agente só de outra raiz, `act` de outro emissor, `act` dentro de `act` e delegação revogada, todos iguais byte a byte ao 401 de um estranho).
  - Proptest (R21) em `crates/aprumo-postgres/tests/delegation.rs`: `an_agent_does_exactly_the_intersection` (nextest: dois casos fixos e 80 aleatórios) e `..._in_2000_cases` (ignorado, job `perf`: os dois fixos e 2000 aleatórios). O curto tem 80 casos, não 200 como as equivalências das listas, pelo custo por caso: cada um cria uma raiz e confere cerca de 45 chamadas (42 a 51 nas medições), cerca de 1 s em debug; quem cobre volume é o `perf`, que segue com 2000. Leituras, Operations sobre `self`, com leitura de outro Object e com uma aninhada de outro grupo (`relay` → `touch`), da pessoa e do agente, antes e depois de a pessoa perder grants e cargos, contra o modelo "permitido se, e só se, a pessoa permite E a delegação nomeia o grupo E nenhum `forbid` de `Agent` vale", com `forbid` de `Agent` separado por action e um `forbid` que nomeia a pessoa (nega a pessoa e o agente dela). O modelo dá o status do §12 e a comparação é por igualdade: leitura recusada 404; Operation 403 só quando a recusa não depende de Object (grupo fora da delegação, ou que a pessoa não tem em lugar nenhum sem `permit` que nomeie a Operation), senão 404 no `self`; alvo ilegível ou aninhada recusada (inclusive por grupo fora da delegação ou perdido) 409. Cada recusa repetida com um Object inexistente dá a mesma resposta. A delegação pedida com grupo que a pessoa não tem é recusada (403) sem gravar nada. A execução exige ver, nas chamadas do agente, cada status que cada tipo pode dar (leitura: 200 e 404; edit: 200, 403 e 404; copy e relay: 200, 403, 404 e 409).
  - **Estabilidade (rodada 2):** a primeira versão sorteava tudo com peso igual, e o `relay` do agente só é permitido quando três grupos, dois Docs e cinco policies se alinham: em 3 de 4 execuções da revisão ele nunca chegou ao permitido, e a conferência de cobertura falhou (a geração, não o executor). Agora cargos e grupos pedidos saem com peso 0,8 para `true`, `forbid` com 0,3, perdas de cargo com 0,2, e dois casos fixos rodam antes dos aleatórios (tudo permitido; uma recusa de cada status), o que garante a cobertura qualquer que seja o sorteio. `failure_persistence: None` explícito (não há arquivo-fonte conhecido para o `TestRunner` manual; a falha imprime o caso mínimo). Resultado: dez execuções seguidas do curto, todas verdes (76 a 96 s em debug); a de 2000 casos em release (com `overflow-checks` e `debug-assertions`, como o job `perf`), verde em 1299 s (2002 casos, 89 480 chamadas conferidas, 44 por caso, todos os status possíveis vistos).
- **Regra mais estrita que a letra do §12.1, que completa o desenho:** a delegação precisa nomear o grupo da Operation (ou da leitura) mesmo quando um `permit` da raiz que não depende de grupo libera a pessoa (`callable` e `allows` conferem a delegação antes de `may_permit` e do Cedar). A letra do §12.1 fala em "grupos da delegação ∩ grupos dela", sem dizer o que vale para um `permit` sem grupo; o §7 sustenta a leitura estrita: "Delegação: `allow(agente) ∧ allow(pessoa) ∧ ação ∈ escopos do consentimento`" (o consentimento é por escopo). Desenho v40: uma frase no §12.1 (R30).
- **Diferenças achadas e corrigidas (com teste antes):** na caixa interna (`inbox`, `message`, `read_message`, `archive_message`) e no `renounce_grant`, um agente era recusado com 403 antes de a delegação ser conferida, então um `act` não registrado dava 403, não 401 (§12.1: "`act` diferente do registrado = não autenticado"). Agora a autenticação vem antes; agente com delegação válida segue 403 (D-0175). E um `act` com `act` dentro era aceito, ignorando a cadeia (D-0174). Linhas no CHANGELOG ("Unreleased").
- **Prova por mutação (R20):** ignorar a delegação (`callable` e `allows`); tirar o lado da pessoa da interseção para agentes; tirar o "não escalar" do `delegate`; gravar a parte tida de uma delegação recusada; não comparar o agente (ou a pessoa) em `roles::delegation`; ignorar o `forbid` do agente como `Agent`; responder 403 em vez de 404 na recusa do `self` de agente; não autorizar a aninhada; voltar a recusar agentes antes de autenticá-los na caixa e no `renounce`; aceitar `act` dentro de `act`. Cada uma derruba o teste de ataque correspondente, e o proptest cai nas do executor que ele exercita (não nas de `roles::delegation`: o agente dele é sempre o registrado). As duas de `roles::delegation` passam no `tokens_and_identities_are_checked_before_anything` e caem só no teste novo. Tirar do modelo o `forbid` que nomeia a pessoa, ou o de `copy`, também derruba o proptest (as dimensões são exercidas). Rodada 2: deixar o agente com delegação válida entrar na caixa, ou no `renounce`, derruba o controle HTTP (403); voltar a ordem da caixa ou do `renounce` derruba também o teste novo do executor (`whoever_is_not_authenticated_as_an_agent_is_401_in_the_inbox_and_renounce`); uma geração degenerada (sem os casos fixos, nenhum grupo pedido) derruba a conferência de cobertura com a contagem toda zerada no permitido. Rodada 3: os casos aleatórios são contados à parte dos fixos; no longo (`perf`, 2000 casos) eles precisam dar, em cada tipo de chamada, ao menos um permitido e uma recusa, porque a cobertura dos fixos esconderia um gerador degenerado; no curto essa contagem só é impressa, para não voltar a instabilidade. Mutação: gerador que nunca pede grupo, com os casos fixos mantidos e o longo rodado com 20 casos (constante temporária, restaurada) → o longo falha com a contagem dos aleatórios toda zerada, enquanto o curto, igual, passa só imprimindo. A geração não mudou, então a execução de 2000 casos acima vale (nela os aleatórios deram mais de mil permitidos e de mil recusas em cada tipo). O banco do teste é apagado também quando um caso fixo falha.
- **Resíduo:** quem tem um token assinado válido do emissor pode medir o tempo do 401 e distinguir "o `sub` do `act` é um agente com identidade nesta raiz, sem delegação desta pessoa" de "o `act` não tem identidade" (uma consulta a mais). Só com token assinado, e não diz o que a delegação permite.
- **Por quê:** R1, R19, R20, R21, R30, RV2-26, desenho §7 e §12.1.
- **Muda:** desenho v40 (§12.1); `aprumo-postgres` (caixa e `renounce_grant`), `aprumo-axum` (`act`); CHANGELOG.

## D-0174 — `act` dentro de `act` é token inválido (C1, rodada 1 da revisão do PR #38, 2026-12-19)
- **Dúvida:** o `token.rs` lia só o `act` de fora e ignorava um `act` aninhado (a cadeia de atores da RFC 8693 §4.1). O que fazer com ele?
- **Opções:** (a) ignorar, como antes (o agente de fora age pela pessoa, e quem estava atrás dele some do registro); (b) recusar o token (401, `Invalid("act_chain")`); (c) aceitar a cadeia e autenticar cada ator.
- **Escolha:** (b). Uma delegação é pessoa → um agente; um agente agindo por outro não está no desenho, e cortar a cadeia em silêncio esconde quem agiu.
- **Por quê:** R1 (a mais restritiva), desenho §12.1 ("`act` diferente do registrado = não autenticado"). Não muda formato nem API pública (`Verified` e `Invalid` como antes; só um motivo novo no log do app).
- **Muda:** `aprumo-axum` (`token.rs`), desenho v40 (§12.1), CHANGELOG.

## D-0175 — A caixa interna e o `renounce` autenticam quem chama antes de recusar agentes (C1, rodadas 1 e 2 da revisão do PR #38, 2026-12-19)
- **Dúvida:** na caixa interna e no `grant.renounce`, quem não está autenticado como agente recebia 403 (a recusa de agentes vinha antes da autenticação). Deve ser 401?
- **Opções:** (a) manter 403; (b) autenticar antes (401 para quem não está autenticado; 403 para o agente autenticado, como antes).
- **Escolha:** (b), depois da conferência da raiz. Vale para todo `Caller` que a autorização não autentica: agente sem delegação válida (`act` diferente do registrado), agente com o próprio `sub` sem `act`, agente de cargo que não tem (ou perdeu) o cargo, pessoa com `on_behalf_of`. O agente com delegação válida, ou de cargo que tem, segue com 403. Testes: `whoever_is_not_authenticated_as_an_agent_is_401_in_the_inbox_and_renounce` (`inbox.rs`, as cinco entradas, inclusive o 403 do agente de cargo antes e o 401 depois de perder o cargo) e `an_act_other_than_the_registered_one_is_401` (HTTP: `act` não registrado e agente sem `act` no GET da caixa, da mensagem e no `renounce`, iguais byte a byte ao 401 do estranho; controle: o agente registrado recebe 403 no GET da caixa e da mensagem, no `read`, no `archive` e no `renounce`).
- **Por quê:** desenho §12.1 e §12 (o status só depende do que quem chama já sabe: o 401 é o mesmo de um estranho). As duas respostas recusam: nada fica mais permissivo.
- **Muda:** `Executor::inbox`, `message`, `read_message`, `archive_message`, `renounce_grant` (status da recusa); CHANGELOG; desenho v40 (§5.1, §12.1); plano 0.4 (Pendências, D-0096: o 403 é do agente autenticado).

## D-0176 — Divisão do C2a em três PRs (C2a, passo 3, 2026-12-19)
- **Dúvida:** o C2a (migração, macros, executor, exemplos, desenho) cabe num PR revisável?
- **Opções:** (a) um PR; (b) C2a1 esquema, versão e hashes; C2a2 macros e catálogo; C2a3 executor; (c) dividir por camada de crate.
- **Escolha:** (b), cada parte com "Pronto quando" próprio (`docs/c2a-proposta.md`, seção 6), empilhadas, sem estado intermediário que afrouxe nada (depois do C2a2, agente em `agents: confirm` recebe o `Denied` de hoje até o C2a3).
- **Por quê:** `docs/autonomia.md` ("Marco grande demais"), R15, R19, regra 3.3 (a mais simples de explicar).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** plano 0.4 (C2a em três partes, no PR do C2a1).

## D-0177 — `objects.version`: formato e gatilhos (C2a, passo 3, 2026-12-19)
- **Dúvida:** o plano fixa "nula até a primeira escrita, +1 por UPDATE, só a ponta `from`, ignora `aprumo.*`" e deixa o formato aos revisores: tipo, valor na criação, quais mudanças de Link contam, como ignorar o valor do app.
- **Opções:** (a) `bigint`, nula na criação e antes da 0.4, gatilho `BEFORE INSERT OR UPDATE` que reescreve sempre o valor (`aprumo.*` fica como estava), Links do app `INSERT`/`DELETE`/`UPDATE OF type, from_id, to_id` incrementam o `from` por `UPDATE ... SET version = version`; (b) criação com 1; (c) só INSERT e DELETE de Link.
- **Escolha:** (a). `CHECK (version IS NULL OR version >= 1)` entra `NOT VALID` e vai para `LATE_CHECKS` (D-0107). AP005 e AP010 não olham `version` (conferido: `parent_unchanged` só em `UPDATE OF parent`; `message_written` compara `type`, `attr_meta`, `id`, `parent`, `root` e `attrs`).
- **Por quê:** R1 (um Link reapontado também muda quem pode o quê), R7, R10, R12 (a versão vai como string nos formatos), RV2-5, RV3-5, RV4-14, desenho B1 (sem backfill).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (migração 0018), desenho B1 (no PR do C2a1).

## D-0178 — O `from` de um Link criado ou removido é travado para escrita (C2a, passo 3, 2026-12-19)
- **Dúvida:** o gatilho da D-0177 atualiza o `from` de cada Link do app; hoje o `from` pode estar só com `FOR KEY SHARE`/`FOR SHARE`, e duas execuções subindo a trava ao mesmo tempo entram em deadlock.
- **Opções:** (a) o executor pede `Strength::Update` para o `from` de todo Link que a Operation cria ou remove, na ordem canônica; (b) deixar e tratar 40P01 como transitório.
- **Escolha:** (a). Custo medido no `perf` com o da versão.
- **Por quê:** desenho §4 ("travas de toda a árvore em ordem canônica"), R22, R1 (nada que dependa de sorte).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** executor (`lock_order` dos `from`); nenhum formato.
- **Revista pela D-0206:** a prova da guarda é o teste determinístico `link_from_lock_*` (duas conexões intercaladas; o controle sem a guarda dá 40P01). Caminhos fora do executor (C5, 0.6) ficam como pendência (D-0209).

## D-0179 — Colunas e CHECKs de `aprumo.confirmations` (C2a, passo 3, 2026-12-19)
- **Dúvida:** a D3/RV2-7 lista as colunas, mas não tipos, nulidade, a quem cabe o `display_hash` (que depende de quem vê, RV4-10) nem o que guardar para fechar (`event`, motivo, instante).
- **Opções:** (a) colunas da `docs/c2a-proposta.md` §1.2: `behalf_kind`/`behalf` (como `Delegator`), `owner_role uuid`, `display_hash` = o confirmado (nulo até o confirm), `event`, `reason`, `closed_at`, `authority_snapshot` e `recipients` nulos no `sync`, sem FK para `outbox` e `delegation`, CHECKs que amarram cada coluna ao tipo e ao estado; (b) `display_hash` gravado na proposta; (c) `on_behalf_of` em texto, como na `idempotency`.
- **Escolha:** (a). O hash de cada pessoa vive em `confirmation_views` (D-0181).
- **Por quê:** R13 (cada coluna diz o que é), R11, desenho §4.1, RV4-10; sem FK para a delegação, a confirmação fica presa ao id do Link e não ressuscita (D3); sem FK para o outbox, uma retenção não espera pela outra.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018).

## D-0180 — AP012: regras por operação e por papel; limpeza pelo `aprumo_shredder` (C2a, passo 3, 2026-12-19)
- **Dúvida:** (1) a RV4-8 manda recusar DELETE de linha `pending`, mas a confirmação síncrona vencida nunca sai de `pending` (D3); (2) qual papel limpa (`aprumo_shredder` ou papel novo); (3) quem escreve os instantes de fechamento.
- **Opções:** (1a) ao pé da letra (a linha vencida nunca sai: cresce sem teto e guarda dado de titular); (1b) "pendente" = viva (`pending AND expires_at > now()`), a definição da D3 para os tetos; (2a) `aprumo_shredder`; (2b) papel novo; (3a) o gatilho; (3b) o executor.
- **Escolha:** (1b), recusando também linha mais nova que `CONFIRMATION_RETENTION` (o que já implica vencida); (2a), como a `idempotency` e o `outbox`; (3a): `closed_at` e `confirmed_at` são `statement_timestamp()`. Regras para **todo** papel, inclusive o dono: INSERT só `pending` e sem campos de fechamento, `created_at <= now()`; UPDATE só de `pending` para um estado final, com as 20 colunas do pedido imutáveis; DELETE só pelo `aprumo_shredder`; TRUNCATE recusado. `sweep_confirmations` (lotes de `CONFIRMATION_SWEEP_BATCH`).
- **Por quê:** R1, R9, R11, R27 (tempo do banco), D-0024, desenho §11 (limpeza por papel próprio) e B4 (resíduo do restore). (1b) não relaxa o desenho: ele não fala de retenção, e a linha apagável venceu há 29 dias.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018), `BASE_GRANTS`, plano 0.4 (leitura L1 da proposta).
- **Revista pela D-0207:** o AP012 também recusa `pending → confirmed` com `expires_at` vencido e `confirmed_by` (ou `rejected_by`) que não é Person.

## D-0181 — `confirmation_views` e `confirmation_step_ups` (C2a, passo 3, 2026-12-19)
- **Dúvida:** a RV3-13 diz que as vistas só aceitam INSERT; a RV4-7 acrescenta `last_shown_at`, que muda. A RV4-8 manda "vistas e step-ups em cascata", mas o step-up é por pessoa.
- **Opções:** (a) vista com UPDATE só de `last_shown_at`, monotônico e escrito pelo banco (`greatest(old, statement_timestamp())`), `shown_at` escrito pelo banco no INSERT, DELETE só em cascata (o gatilho recusa enquanto a confirmação existe); step-up uma linha por pessoa (`last_step_up bigint`, segundos), nasce vazia, só cresce, nunca sai; (b) tabela à parte para `last_shown_at`; (c) step-up por confirmação.
- **Escolha:** (a). A RV4 vence a RV3 (precedência do plano). A cascata vale só para as vistas.
- **Por quê:** RV3-9 ("cada `(principal, auth_time)` confirma uma só": por pessoa), RV4-7, R27 (o app não antedata uma vista), R1.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018).

## D-0182 — Contadores dos tetos e serialização (C2a, passo 3, 2026-12-19)
- **Dúvida:** onde contar propostas (RV4-3, antes da execução desfeita, em transação separada) e criadas por hora, e como impedir que gravações concorrentes passem dos tetos de pendentes.
- **Opções:** (a) tabela `aprumo.confirmation_counts (root, person, window_start, proposals, created)` por hora cheia (precedente `aggregate_queries`), `proposals` numa transação curta própria, `created` na transação que grava; a gravação trava as linhas `aprumo.Principal` do agente, da pessoa e do cargo (`FOR NO KEY UPDATE`, ordem canônica) antes de contar; (b) contar na `aprumo.confirmations` por janela deslizante; (c) advisory lock.
- **Escolha:** (a). O shredder apaga janelas mais velhas que `CONFIRMATION_RETENTION`.
- **Por quê:** R14, R2 (429 antes do que depende de Object), regra do roteiro (contador em transação separada), R1 (sem passar do teto em corrida).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018).
- **Revista pela D-0198:** os contadores são por representado (`behalf`: a pessoa, ou o cargo pelo id); a coluna `person` de `confirmation_counts` virou `behalf`; a tabela ganhou gatilho AP012 (só sobe, janela do banco, só o shredder apaga janela velha, sem TRUNCATE).

## D-0183 — Idempotência da proposta e do efeito confirmado (C2a, passo 3, 2026-12-19)
- **Dúvida:** a `Idempotency-Key` do agente deve devolver o mesmo 202, mas `aprumo.idempotency` só guarda `event` e `created`; e a chave do efeito "deriva do id da confirmação".
- **Opções:** (a) coluna nova `idempotency.confirmation uuid` (sem `DEFAULT`, sem FK: a retenção da confirmação não espera a da chave); `event` = o `seq` do `requested`; o 202 repetido relê o `expires_at` da confirmação; o efeito usa a chave da base `aprumo/confirmation/v1:<id>`, do agente por P; (b) guardar o id em `created`.
- **Escolha:** (a).
- **Por quê:** R13 (coluna que diz o que é), R10, desenho §11 (chaves `aprumo/` são da base), RV2-29.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018).

## D-0184 — JCS mínimo e os três hashes (C2a, passo 3, 2026-12-19)
- **Dúvida:** o subconjunto exato do JCS, o enquadramento do domínio e o que é "o hash da declaração".
- **Opções:** (a) JCS do RFC 8785 restrito a inteiros |n| ≤ 2^53 − 1 (recusa fração, expoente e fora da faixa), chaves por unidades UTF-16, escapes do RFC; `SHA-256(len‖domínio ‖ len‖JCS)` como o `part` do worker; domínios `aprumo/confirmation/decl/v1`, `aprumo/confirmation/v1`, `aprumo/confirmation/display/v1`; declaração montada pelas metas em `Executor::new` (campos da `docs/c2a-proposta.md` §4.2), sem o texto do `apply`; `display_hash` sobre o corpo do GET sem `display_hash` e `shown_at`; (b) hash do texto da macro (instável entre versões do compilador); (c) domínio sem comprimento.
- **Escolha:** (a). O `apply` fica coberto pela comparação do conjunto inteiro de efeitos no confirm (RV4-2).
- **Por quê:** R24, R27, R12, RV2-11; (b) cancelaria pendentes a cada troca de compilador sem ganho de segurança.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (hashes persistidos); `aprumo::confirmation` (API).
- **Revista pela D-0200:** o hash da declaração inclui a declaração resolvida de cada Link tocado, `requires`, `sensitive` e as marcas `access`/`display`/`personal`/`lookup`/`unique` dos atributos tocados. **Revista pela D-0208:** o `jcs` é privado do módulo.

## D-0185 — Formatos de `input`, versões e efeitos; o conjunto travado e o id criado (C2a, passo 3, 2026-12-19)
- **Dúvida:** o formato de `target_versions`, `read_versions`, `effects` e do input canônico, e como comparar no confirm o que a computação leu quando um filho novo muda o que se lê sem mudar versão (RV4-2).
- **Opções:** (a) os formatos da `docs/c2a-proposta.md` §4.3 a §4.5 (versão como string decimal ou `null`; efeitos v1 com `created`, `sets`, `actions`, `nested`, `links`, ordenados, sem ids de Link); o id do Object criado é fixado na proposta e reusado; no confirm, além das versões, o **conjunto** de Objects travados tem de ser igual; (b) só versões e efeitos.
- **Escolha:** (a). Função pública nova `aprumo::wire::encode_input`.
- **Por quê:** R1, R12, RV3-5, RV4-2, desenho §4.1 (reexecuta e reautoriza; mostra o conteúdo inteiro).
- **Revisores:** conferir com os dois revisores no PR do C2a1 (formatos) e do C2a3 (comparação).
- **Muda:** formato (0018), API (`encode_input`).
- **Revista pela D-0207:** `effects` e `principals` em ordem dos bytes do JCS de cada item; `target_versions` lidas na trava, antes das escritas da própria Operation.

## D-0186 — Métodos do `Executor` para a confirmação (C2a, passo 3, 2026-12-19)
- **Dúvida:** a RV2-13 dá as seis assinaturas, sem a variante com `Idempotency-Key` nem o que `propose` faz para quem não é agente.
- **Opções:** (a) o padrão de `execute`: `propose`, `propose_once`, `propose_call`, `confirm`, `confirm_once`, `reject`, `reject_once`, `confirmation`, `pending_confirmations(.., ListFrom)`, `confirmation_state`; `propose` devolve `Done` para quem não é agente e para `agents: allow`, `Pending` para agente em `agents: confirm`, `Denied` em `agents: never`; (b) um parâmetro `Option<Once>` em cada um; (c) `propose` só para agentes.
- **Escolha:** (a), com a ordem das recusas da `docs/c2a-proposta.md` §2.2 (a da RV2-13 já na biblioteca).
- **Por quê:** R15 (o mesmo padrão do que existe), regra 3.3 (um ponto de entrada para o transporte), R2.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** API pública (aditiva).
- **Revista pela D-0199** (o GET exige acesso atual e recompara o `op_hash`), **pela D-0205** (teto de varredura da lista) **e pela D-0208** (`Done` é o `execute` puro, `Unauthenticated` em todos os métodos, `sweep_confirmations` fora do `impl`, `propose_once` depois da limpeza, erro da delegação mudada).

## D-0187 — `Proposal`, `ConfirmationView` e os tipos da vista (C2a, passo 3, 2026-12-19)
- **Dúvida:** os campos e o que fica `#[non_exhaustive]`.
- **Opções:** (a) `Proposal` `#[non_exhaustive]` com `Pending` também `#[non_exhaustive]`; `ConfirmationState { Pending, Confirmed { event }, Rejected, Closed }`; `ConfirmationView` com `shown_at` e `display_hash` fora do hash; `ShownObject`, `ShownPrincipal`, `ShownIdentity { iss, sub: Option }`, `ShownEffect`, `ConfirmationRow`, `ConfirmationPage`, todos `#[non_exhaustive]`; `ConfirmationId` e `DisplayHash` em `aprumo::confirmation`; `Outcome` sem mudança; (b) vista como `serde_json::Value` só.
- **Escolha:** (a) (`docs/c2a-proposta.md` §2.3 e §2.6).
- **Por quê:** R13 (tipos explícitos), regra 3.4 (muda menos o publicado: `Outcome` intacto), RV3-3, RV4-7, RV4-11.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** API pública.
- **Revista pela D-0203** (doc do `ShownIdentity`), **pela D-0204** (`ShownEffect::Set` marcado) **e pela D-0208** (nomes do catálogo como `&'static str`, dados como `String`).
- **Revista pela D-0216:** variantes com campos de `ShownEffect` e `ConfirmationState::Confirmed` ficam `#[non_exhaustive]`; `suspicious_chars` diz quais code points.

## D-0188 — `ExecError` `#[non_exhaustive]` e as variantes novas (C2a, passo 3, 2026-12-19)
- **Dúvida:** quais variantes e como dizer qual teto foi atingido sem vazar o que quem chama não sabe.
- **Opções:** (a) `ConfirmationStale` e `TooManyConfirmations(ConfirmationLimit)`, com `ConfirmationLimit { Pending, Created, Role, Proposals }` (`#[non_exhaustive]`, `code()` dá o corpo fixo); os 50 por agente e por pessoa são uma variante só; nada novo para o 409 genérico e o step-up preso (`Conflict`, `StepUpRequired`); (b) uma variante por teto.
- **Escolha:** (a). O agente não aprende se as pendentes cheias são dele ou dos outros agentes da pessoa.
- **Por quê:** R2, R7, RV2-13, RV3-3.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** API pública (quebra: `match` exaustivo; caminho no CHANGELOG).
- **Revista pela D-0208:** as mensagens de `ConfirmationStale` e `TooManyConfirmations` dizem o que fazer.

## D-0189 — `agents: allow | confirm | never` e o `forbid` da base em duas partes (C2a, passo 3, 2026-12-19)
- **Dúvida:** a D1 do plano fixa "Operation em `agents: allow | confirm`", mas o `forbid` da base nega agentes "fora de `agents: allow`" (§7): com ele inteiro, a proposta e a reexecução seriam negadas pelo Cedar.
- **Opções:** (a) `Agents { Never, Allow, Confirm }` (exaustivo); `forbid` 1 = `never` (como hoje); `forbid` 2 = `confirm` `unless { context.via == "confirmation" }`, valor que só `propose` e `confirm` põem; `context.confirmed_by?: Person` no esquema, só na reexecução; (b) manter o `forbid` e avaliar o lado do agente sem ele na proposta e no confirm; (c) `agents: confirm` tratado como `allow` no Cedar.
- **Escolha:** (a). Para `execute` e para o worker, o conjunto negado é exatamente o de hoje; (b) é o mesmo efeito escondido no código; (c) afrouxa o `execute`. `agents: never` passa a ser aceito por escrito (omitido continua `never`).
- **Por quê:** R1, R4, R13, desenho §7, §12.1 ("gera rascunho, e um humano confirma"), plano D1 e RV2-6. Não é tratada como parada: o plano revisado já fixou `allow | confirm`, e esta é só a forma; mesmo assim vai como pergunta P1 aos revisores.
- **Revisores:** conferir com os dois revisores no PR do C2a2 (segurança: se um deles ler como relaxamento de `forbid`, é parada 5).
- **Muda:** API pública (`OperationDecl.agents`, `OperationMeta`), policies da base, esquema Cedar, desenho §4 e §7 (no PR do C2a2).
- **Revista pela D-0195 e pela D-0196:** o valor `via = "confirmation"` foi retirado (S-B1, bloqueador da rodada 1): a isenção de `agents: confirm` é da base, por entrada tipada (`authz::Entry`), em dois conjuntos compilados; a raiz vê `via == "direct"` também na chamada confirmada. **Revista pela D-0201:** transitividade de `agents:` nas aninhadas e `confirm` + `sensitive` recusados.

## D-0190 — `writes_access`: mecânica e recusas; `agents: confirm` com `writes_access` recusado no C2a (C2a, passo 3, 2026-12-19)
- **Dúvida:** como só a Operation que declara ganha o setter do campo `access`, e o que fazer com o teste da RV3-7 ("a proposta que escreve `access` passa à confirmação") quando a D6 diz que agente escrevendo `access` só existe atrás de `confirm-access` (C4).
- **Opções:** (a) setter de `access` exige um trait selado que só o `define_operation!` que declara implementa (`on_unimplemented` com culpado e conserto); `agents: confirm` com `writes_access` (dela ou de aninhada) não compila no C2a; `agents: allow` com `writes_access` compila e é recusado em execução até o C4; o teste da RV3-7 vai para o C4, com a feature ligada; (b) aceitar a proposta de `access` já no C2a.
- **Escolha:** (a), com as mensagens da `docs/c2a-proposta.md` §3.1 e §3.2. Em execução, `access_writes` sem `writes_access` que o cubra recusa qualquer ator (`Denied`; num handler `dead` `call_structural`).
- **Por quê:** D6 (decisão do dono atrás de feature: (b) a implementaria sem a trava, parada 5), RV4-1, R1, R13, R16.
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** API pública (macro, `OperationMeta.writes_access`), plano 0.4 (teste da RV3-7 no C4), desenho §3.1 (no PR do C2a2).
- **Revista pela D-0206** (bound no `where` do setter, E0277, marcadores legíveis; teste do `Runnable` à mão com `Confirm` + `writes_access`) **e pela D-0209** (contradição D6 × C2a registrada; o teste da RV3-7 já está na lista do C4 do plano; a mensagem não cita a feature do C4).

## D-0191 — `display` com efeito e as recusas do `catalog!` (C2a, passo 3, 2026-12-19)
- **Dúvida:** o alcance das recusas da RV2-23, RV3-8, RV3-10 e RV4-12, e o texto delas.
- **Opções:** (a) `display` exigido só em alvo de tipo de Object em modo `reference` de Operation `agents: confirm` (e aninhadas), principal isento; `aprumo.confirmations_own` exigido em algum cargo quando há `agents: confirm`, e no `owner` de todo handler `system` com `deliver` quando alguma Operation listada não é `never` (aproximação por cima); `agents: confirm` recusado quando um alvo é achado por campo `personal` do input ou quando `creates` grava campo `personal` do input em atributo `unique`; (b) só o caso do caminho.
- **Escolha:** (a), com as mensagens da `docs/c2a-proposta.md` §3.3 e §3.5.
- **Por quê:** R1, R7, R13, R16, RV-4, RV3-12 (exceção de Person), RV4-12, desenho §3.1 (`unique` em `personal`).
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** API pública (`AttrMeta.display`, recusas novas), desenho §3.1.
- **Revista pela D-0197** (todo caminho de `personal` a `unique`, um trybuild por caso, `agents: never` primeiro na mensagem) **e pela D-0202** (`self` e o modo `create` contam como "sem `read`"; sintaxe `name: Text display`).

## D-0192 — Step-up preso já na biblioteca (C2a); regra da última vista; identidades na vista (C2a, passo 3, 2026-12-19)
- **Dúvida:** o plano põe a amarra do step-up (vistas, consumo) no C2b, mas o `confirm` da biblioteca existe no C2a; e a regra exata da "última vista antes de `auth_time`" com `last_shown_at`. E onde mora o "rótulo do app" do `iss` (RV4-10), que a biblioteca não tem.
- **Opções:** (a) a amarra entra no C2a3 (é lógica do executor sobre `Caller.step_up_at`), com a regra da `docs/c2a-proposta.md` §7; `ShownIdentity { iss, sub }` na biblioteca, o rótulo acrescentado pelo `aprumo-axum` no C2b; (b) amarra só no C2b (um intervalo em que qualquer step-up recente confirma qualquer coisa).
- **Escolha:** (a).
- **Por quê:** R1, desenho §12.1 (step-up só interativo), RV3-9, RV4-7, RV4-10, R18 (a base não lê configuração de emissores).
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** plano 0.4 (itens do C2b que passam ao C2a), API (`ShownIdentity`).
- **Revista pela D-0203:** o rótulo do `iss` é função pura do `iss` (já no hash), e sua entrega e teste vão para o C2b (leitura L9).

## D-0193 — Events da confirmação e marcação de caracteres suspeitos (C2a, passo 3, 2026-12-19)
- **Dúvida:** que Events o `sync` grava (a RV4-11 diz que o `event` do confirm síncrono é o da Operation), como registrar o estado `failed`, e o formato de `suspicious_chars`.
- **Opções:** (a) `requested`, `rejected`, `cancelled` (com `reason`), `failed` (novo, com `status`) e, no `sync`, só o Event da Operation com `aprumo.confirmation` e `aprumo.confirmed_by` (o `.confirmed` e o `.expired` só no `worker`); `suspicious_chars` como lista de nomes por contêiner (input e cada Object), lista de caracteres escrita; (b) sem Event no `failed`; (c) marcar cada texto trocando a string por objeto.
- **Escolha:** (a).
- **Por quê:** R6 (Events não mentem nem calam quem fez), R13, RV2-10, RV2-25, RV4-11; (c) mudaria o tipo dos valores.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** API pública (nomes de Event, corpo da vista), desenho §4.1.
- **Revista pela D-0204:** `SUSPICIOUS_CHARS` = `Bidi_Control` ∪ `Default_Ignorable_Code_Point` do Unicode 15.0, em faixas fixas; o `failed` grava código de motivo (`denied`, `conflict`, `check_failed`), nunca status HTTP.

## D-0194 — `allocate` não existe no código: o teste do C2a vira pendência (C2a, passo 3, 2026-12-19)
- **Dúvida:** o C2a pede "`allocate` na proposta não gasta número" (RV3-10), mas `sequence(...)`/`allocate` ainda não foram implementados.
- **Opções:** (a) pendência no marco que trouxer `sequence`, com a regra já escrita (a proposta desfaz a numeração; o número entra nos efeitos comparados no confirm); (b) implementar `sequence` no C2a.
- **Escolha:** (a).
- **Por quê:** R29 (o que não está no plano vira pendência), R1 (a regra mais restritiva fica escrita).
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** plano 0.4 (Pendências, no PR do C2a3).
- **Revista pela D-0209:** a pendência exige `allocate` transacional, numa linha de tabela, sem `SEQUENCE` do Postgres.

## D-0195 — A isenção de `agents: confirm` é da base, por entrada: dois conjuntos compilados (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** a D-0189 abria a proposta e a reexecução com um valor novo `context.via = "confirmation"`. Ataque (S-B1, bloqueador): uma policy da raiz `forbid ... when { context.via == "direct" }` deixaria de valer numa Operation `agents: confirm` confirmada. Como isentar só o `forbid` da base sem que a raiz perceba?
- **Opções:** (a) dois `PolicySet` da base compilados pelo `Authorizer` (o de `execute`, igual ao de hoje, e o da confirmação, em que `base:agents` nega só `agents: never`), escolhidos pelo executor por uma entrada tipada `authz::Entry { Direct, Handler, Proposal, Confirmed(Principal) }`; as policies da raiz são as mesmas nos dois; `via` segue `"direct"` na chamada confirmada; (b) manter `via = "confirmation"` e reescrever as policies da raiz (mexe no que o app escreveu); (c) avaliar o agente sem o `forbid` no código (isenção escondida).
- **Escolha:** (a), a opção (a) do revisor. Os dois textos aparecem no snapshot das policies da base (`base_text_at(Entry)`); `base_text()` segue o de `Direct`. Teste de ataque: `forbid ... when { context.via == "direct" }` da raiz numa Operation `agents: confirm` → a entrada `Confirmed` é negada. O desenho a atualizar (no PR do C2a2, R30): §4 (`agents:`), §7 (o `forbid` da base é por entrada), §12.1 (a entrada própria) e a D-0189: a isenção é da base, por entrada, invisível à raiz.
- **Por quê:** R1 (nenhum `forbid` da raiz deixa de valer), R4, R13 (a entrada é um tipo, não uma string no contexto), desenho §7 e §12.1, plano D1 e RV2-6. Não relaxa nada: para `execute` e handlers o conjunto é o de hoje, e a raiz vê o mesmo nas duas portas.
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** API pública (`authz::Entry`, `Authorizer::authorize_at`, `base_text_at`), policies da base (dois conjuntos), snapshot, desenho §4, §7 e §12.1 (no PR do C2a2). Revê a D-0189.
- **Revista pela D-0210** (a `Entry` vale em todo ponto de decisão sobre agentes: quatro conjuntos pré-compilados, `callable`, aninhadas, `Entry` no `Scope`), **pela D-0211** (`Confirmed` nos dois lados do `confirm`) **e pela D-0216** (nomes `authorize_entry`/`base_text_entry`; `Proposal` e `Confirmed` são do executor).

## D-0196 — `via` e `confirmed_by` só pela entrada (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** hoje `cedar_inputs` põe `via` com `or_insert_with` (um contexto que já traga `via` vence) e nada impede um `confirmed_by` vindo de fora (S-I4).
- **Opções:** (a) `cedar_inputs` escreve `via` (e `confirmed_by`, só em `Entry::Confirmed`) por cima (`insert`); `Request.context` com `via` ou `confirmed_by` = pedido malformado, `Deny(vec![])`; o executor nunca põe `confirmed_by` fora da reexecução do confirm; `Catalog::check` (em `Authorizer::new`) recusa `context` declarado com `via` ou `confirmed_by`; `via` tipado pela `Entry`, num método novo, sem mexer em `authz::Request`; (b) campo tipado `via` em `authz::Request` (quebra quem monta a struct pública, sem `#[non_exhaustive]`); (c) só `insert`, sem recusar o contexto.
- **Escolha:** (a). Marcado para os revisores de código do C2a2: a mudança de comportamento do `authorize` público (contexto com esses nomes passa a negar) está na tabela de quebras da proposta.
- **Por quê:** R1 (falha fechada), R13, regra 3.4 (muda menos o publicado), plano 0.3 RV-26.
- **Revisores:** conferir com os dois revisores no PR do C2a2 (e com os de código, pelo ponto acima).
- **Muda:** `aprumo::authz` (comportamento do `authorize`, método novo), `Catalog::check`.
- **Revista pela D-0211** (`confirmed_by` para toda a avaliação do `confirm`), **pela D-0212** (a gravação de `via` no `executor.rs` sai no mesmo PR; `match` exaustivo) **e pela D-0217** (o teste de `crates/aprumo/tests/authz.rs` que monta `via` à mão é reescrito).

## D-0197 — `agents: confirm` recusado em todo caminho de `personal` até `unique` (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** a D-0191 recusava só o `lookup` e o `creates` que grava `unique`; a RV3-10 fala de todo `unique` sobre campo `personal` (S-I1, U-I5). E a auditoria da violação, no §3.1 do desenho, sumiria com o `ROLLBACK` da proposta.
- **Opções:** (a) recusar no `catalog!` cada caminho: `lookup`, setter possível de atributo `unique` (aproximação por cima: basta o setter existir no tipo de `self`, criado ou de aninhada), `creates`, Link com `constraints: [unique]`, `reveals` sobre o campo ou o atributo; auditoria e rate limit da violação gravados depois do `ROLLBACK`, numa transação própria; mensagem com `agents: never` primeiro e "tirar o `unique`" só com a ressalva; (b) seguir o valor dentro do `apply` (a macro não vê).
- **Escolha:** (a), um trybuild por caso.
- **Por quê:** R1, R7, R16, R29, desenho §3.1 (auditoria de `unique` em `personal`), RV3-10, RV4-12.
- **Revisores:** conferir com os dois revisores no PR do C2a2 (recusas) e do C2a3 (auditoria).
- **Muda:** recusas do `catalog!`, executor (auditoria fora da transação desfeita). Revê a D-0191.
- **Revista pela D-0215:** a auditoria e o rate limit de `unique` em `personal` não existem no código (leitura L10): na 0.4 a barreira é a recusa de compilação; a gravação depois do `ROLLBACK` e seu teste vão para a 0.6.

## D-0198 — Tetos do agente por cargo contados pelo id do cargo; contadores com gatilho (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** os tetos "por pessoa" não diziam o que contar quando o agente age por um cargo (S-I2, U-I4); `confirmation_counts` não tinha gatilho (S-M2).
- **Opções:** (a) contar por representado (`behalf`): a pessoa, ou o id do cargo; `confirmation_counts.person` vira `behalf`; CHECK `owner_role = behalf` no agente por cargo síncrono; gatilho AP012 nos contadores (janela = hora corrente do banco no INSERT, contadores só sobem, chaves imutáveis, DELETE só pelo shredder e só de janela mais velha que `CONFIRMATION_RETENTION`, sem TRUNCATE); (b) contar por cada membro do cargo (um membro novo aumentaria o teto).
- **Escolha:** (a), com as constantes escritas na seção 5 da proposta e testes (dois agentes do mesmo cargo somam: 51ª pendente, 121ª proposta, 61ª criada).
- **Por quê:** R1, R14, R27 (a janela é do banco), D3 (tetos por pessoa representada).
- **Revisores:** conferir com os dois revisores no PR do C2a1 (formato) e do C2a3 (contagem).
- **Muda:** formato (0018). Revê a D-0182.
- **Revista pela D-0213:** a hora cheia é em UTC (`date_trunc('hour', x, 'UTC')`) no CHECK e no gatilho.

## D-0199 — O GET exige o acesso atual e recompara o catálogo (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** a vista mostrava o que a computação leu na proposta; quem perdeu o grant (ou ganhou um `forbid` da raiz) depois continuaria vendo (S-I3). E um catálogo mudado só era notado no confirm (U).
- **Opções:** (a) `confirmation`, `confirm` e `reject` refazem, para quem chama, a autorização de cada Object da vista no modo mostrado (`Read` ou `Reference`), com as policies da raiz; faltou uma = `NotFound` idêntico; o GET recalcula o `op_hash` e, se mudou, cancela (`catalog_changed`, Event com quem abriu o GET como ator) e responde `NotFound`; (b) só no confirm.
- **Escolha:** (a). Teste: perder o grant entre a proposta e o GET dá `NotFound` idêntico em bytes.
- **Por quê:** R1, R2, R7 (não revelar o que não se lê agora), desenho §4.1 (reautoriza), §7.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** comportamento do `Executor::confirmation` (escreve um cancelamento quando o catálogo mudou). Revê a D-0186.
- **Revista pela D-0217:** a doc pública de `confirmation()` diz que ela pode fechar a confirmação.

## D-0200 — O que mais entra no hash da declaração (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** a declaração da D-0184 não cobria a declaração dos Links (trocar `ref` por `cedar_attr` não cancelava), nem `requires`/`sensitive`, nem as marcas dos atributos tocados (S-I5).
- **Opções:** (a) acrescentar `links` (declaração resolvida: nome, pontas, kind, `cedar_attr`, `constraints`), `requires`, `sensitive` e `types` (atributos lidos, escritos ou mostrados, com `access`, `display`, `personal`, `lookup`, `unique`); (b) hash do catálogo inteiro (cancela tudo a cada mudança alheia).
- **Escolha:** (a), um teste por campo.
- **Por quê:** R1, desenho §4.1 (cancela se o catálogo muda), RV2-11.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (hash). Revê a D-0184.

## D-0201 — Transitividade de `agents:` e `confirm` + `sensitive` (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** uma Operation `agents: allow` que escreve através de uma `confirm` (ou `never`), ou uma `confirm` através de uma `never`, deixaria o agente pular a regra da aninhada (U-I1, S-M5); `agents: confirm` numa Operation `sensitive` é contraditório (o `forbid` da base nega agentes em `sensitive`).
- **Opções:** (a) recusas do `catalog!` (só ele vê a árvore), com culpado e conserto e um trybuild por caso; `confirm` + `sensitive` não compila; em execução, as aninhadas passam pela mesma `Entry` (segunda barreira); (b) só a barreira em execução.
- **Escolha:** (a).
- **Por quê:** R1, R16, desenho §7.
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** recusas novas do `catalog!` e do `define_operation!`. Revê a D-0189.

## D-0202 — `self` e o modo `create` na vista; sintaxe do `display` (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** como o `self` aparece na vista, se `create` conta como `reference` para exigir `display` (U-I2), e a sintaxe do exemplo (`Text max 50 display` não compila, U-I8).
- **Opções:** (a) `self` aparece como `Reference` com os atributos `display`, ou `Read` se a Operation declara `self => read`; todo modo sem `read` (`reference`, `create`, `link`, `unlink`, actions) exige `display` no tipo, inclusive o do `self`; a mensagem diz o modo real; o Object criado aparece pelos efeitos, sem exigir `display`; exemplo `name: Text display`; (b) só `reference`.
- **Escolha:** (a).
- **Por quê:** R1 (quem confirma vê o que é), R7 (sem `read`, só `display`), R16, desenho §3.1 e §4.1.
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** recusa do `catalog!`, vista. Revê a D-0191.

## D-0203 — O rótulo do `iss` é função pura do `iss`; entrega e teste no C2b (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** o plano põe "`iss` e rótulo do app" na vista do C2a, mas o rótulo vem da configuração dos emissores, que a biblioteca não lê (U-I3).
- **Opções:** (a) leitura L9: o rótulo é função pura do `iss`, e o `iss` está no corpo do `display_hash`, então acrescentá-lo na camada HTTP não muda o que foi confirmado; a biblioteca entrega `iss` e `sub` (com a regra do `role_admin`), e o rótulo, sua entrega e seu teste vão para o C2b; doc do `ShownIdentity` corrigida; (b) a biblioteca recebe um mapa de rótulos (configuração dentro da base).
- **Escolha:** (a); o plano foi ajustado (C2a e C2b).
- **Por quê:** R18 (a base não lê configuração de emissores), R1 (o hash cobre o que decide o rótulo), RV4-10.
- **Revisores:** conferir com os dois revisores no PR do C2a3 e do C2b.
- **Muda:** plano 0.4 (item e teste do rótulo no C2b). Revê a D-0192.
- **Revista pela D-0217:** Known limits do C2b ganha o rótulo que muda entre o GET e o confirm sem mudar o `display_hash`.

## D-0204 — `SUSPICIOUS_CHARS` fixado no Unicode 15.0; `failed` com código de motivo (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** a lista escrita da D-0193 deixava de fora outros ignoráveis (U-I10), não marcava os valores dos `Set`, e o `failed` gravava status HTTP (detalhe de transporte na biblioteca).
- **Opções:** (a) `Bidi_Control` ∪ `Default_Ignorable_Code_Point` do Unicode 15.0, em faixas fixas na constante, conferidas por teste contra o UCD 15.0 guardado no repositório; marcar também `ShownEffect::Set`; `failed` com `reason` = `denied`, `conflict` ou `check_failed`; (b) ler as propriedades de um crate em tempo de execução (muda com a versão do crate).
- **Escolha:** (a).
- **Por quê:** R13, R14 (nada escondido em dependência), R18, R6.
- **Revisores:** conferir com os dois revisores no PR do C2a1 (constante) e do C2a3 (Events).
- **Muda:** constante, corpo da vista, Event `failed`. Revê a D-0193.
- **Revista pela D-0216:** ZWJ e VS16 seguem marcados; a vista diz quais code points marcou; o README do C2b avisa do emoji composto.

## D-0205 — Teto de varredura da lista de pendentes (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** a lista filtrava "pode confirmar e lê tudo" depois do limite da página, o que deixava páginas incompletas e um cursor que podia apontar para linha filtrada; e não tinha teto de leitura escrito (U-I11, S-M3).
- **Opções:** (a) `MAX_CONFIRMATIONS_SCAN` (1 000) candidatas lidas por página, filtro antes de contar, até `MAX_CONFIRMATIONS_PAGE` (50) devolvidas, `next` só de linha devolvida; resíduo documentado (sem visível nas 1 000 lidas, a página vem vazia e as mais antigas só pelo GET); (b) sem teto (varredura ilimitada); (c) `next` da última lida (revela id filtrado).
- **Escolha:** (a).
- **Por quê:** R7 (o cursor não revela), R14, precedente do `max_scan` dos read models.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** API (constantes `MAX_CONFIRMATIONS_PAGE`, `MAX_CONFIRMATIONS_SCAN`). Revê a D-0186.
- **Revista pela D-0214:** `next` é a última linha examinada, num cursor selado (precedente do §10); a lista sempre avança; o proptest não exclui caso.

## D-0206 — Provas: deadlock determinístico, mutação das duas bases no C2a2, diagnóstico do `writes_access` (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** o teste de deadlock da D-0178 dependia de sorte (U-I7); a prova por mutação da isenção só aparecia no C2a3 (U-I6); o erro do setter de `access` podia sair num lugar ilegível (U-I9); faltava o `Runnable` à mão com `Confirm` + `writes_access` (S-M6).
- **Opções:** (a) teste com duas conexões intercaladas passo a passo, com controle sem a guarda que dá 40P01; teste de unidade do `authz` com os dois conjuntos no C2a2 (trocar o conjunto faz cair); bound no `where` do método `set_<campo>` (E0277 na chamada), marcadores com nome legível, `.stderr` real no PR; teste do `Runnable` à mão → `Denied`; (b) testes por repetição.
- **Escolha:** (a).
- **Por quê:** R1 (nada que dependa de sorte), R16, R19 (prova por mutação no PR que traz a guarda).
- **Revisores:** conferir com os dois revisores no PR do C2a1 (deadlock) e do C2a2 (o resto).
- **Muda:** testes; a forma do setter (macro). Revê a D-0178 e a D-0190.
- **Revista pela D-0216:** `#[allow(non_camel_case_types)]` nos marcadores gerados.

## D-0207 — Menores de formato: AP012 no confirm, ordem dos arrays, versões antes das escritas (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** S-M1 (o AP012 deixava confirmar vencida ou com `confirmed_by` agente), S-M4 (ordem de `effects` e `principals`), S-M9 (de quando são as `target_versions`).
- **Opções:** (a) o AP012 recusa `pending → confirmed` com `expires_at <= statement_timestamp()` e `confirmed_by`/`rejected_by` que não é `aprumo.Principal` de `kind = 'person'`; `effects` e `principals` em ordem dos bytes do JCS de cada item; `target_versions` lidas na trava, antes das escritas da própria Operation; (b) deixar no executor só.
- **Escolha:** (a).
- **Por quê:** R1, R11 (o banco guarda a regra), R12, D3.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018, ordem, versões). Revê a D-0180 e a D-0185.

## D-0208 — Menores de API e DX (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** os menores aceitos da rodada 1 sobre API e mensagens.
- **Opções:** (a) aceitar todos: `Done` do `propose` é o `execute` puro (S-M10); `propose_once` cuja confirmação sumiu conta como chave vencida (S-M11; dentro da janela de 24 h ela sempre existe); `Unauthenticated` na ordem de todos os métodos; delegação que sumiu entre a proposta e a gravação = `Unauthenticated`, com outros grupos = `Conflict`; critério escrito de "campo do input que quem confirma não lê" (`Id`/`[Id]` de Object que ela não passa no modo declarado); `jcs` privado; `sweep_confirmations` fora do `impl`; `MAX_CONFIRMATIONS_PAGE`; mensagens de `ConfirmationStale` e `TooManyConfirmations` que dizem o que fazer; nomes do catálogo como `&'static str` e dados como `String`; mensagens do §3.1 com o verbo (`creates`/`removes`) e o tipo reais e "not in this release" no lugar da feature do C4; exigência do grupo para `deliver` só em handler alcançável por Operation com agentes; doc do esquema Cedar ("só `context has confirmed_by` diz que uma pessoa confirmou"); linha "`agents:` omitido = `never`"; tabela de quebras com `sales` `place` voluntário, snapshot de `base:agents` e mensagem de `callers`; "Pronto quando" com RV4-16, desenho e doc pública em cada parte; padrão de teste do step-up (`shown_at + 1 s`) na doc; (b) deixar para os PRs.
- **Escolha:** (a).
- **Por quê:** R2, R13, R15, R16, R19, regra 3.4.
- **Revisores:** conferir com os dois revisores no PR de cada parte.
- **Muda:** API pública (nomes, mensagens, visibilidade). Revê a D-0186, a D-0187 e a D-0188.

## D-0209 — Ajustes no plano 0.4: contradição D6 × C2a, rótulo no C2b, pendências (C2a, rodada 1 da revisão da proposta, 2026-12-19)
- **Dúvida:** o plano ainda trazia o teste da RV3-7 no C2a (contradição com a D6, leitura L4), o rótulo do `iss` no C2a (L9) e não tinha as pendências apontadas na rodada 1 (S-M7, U-L4, S-M8, S-M12).
- **Opções:** (a) registrar a contradição e mover o teste da RV3-7 para a lista do C4; mover entrega e teste do rótulo para o C2b; pendências: `allocate` transacional, numa linha de tabela, sem `SEQUENCE`; `link_bumps_from` com trava do `from` em ordem canônica nos caminhos fora do executor (revogação no C5, destruição na 0.6); Known limits: `auth_time` vale uma vez **por raiz**; (b) deixar o plano e só anotar na proposta.
- **Escolha:** (a), no `docs/plan-0.4-confirmacao.md`.
- **Por quê:** D6 (decisão do dono atrás de feature), R18, R29, R30.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** plano 0.4. Revê a D-0190 e a D-0194.

## D-0210 — A `Entry` vale em todo ponto de decisão sobre agentes (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** a D-0195 levava a `Entry` só ao `authorize`; o executor também decide sobre agentes em `forbidden`, `forbidden_for_agent`, `forbid_checks`, na trava `decl.agents` fora do Cedar (`callable`) e nas aninhadas (S-N1). Com a `Entry` só num ponto, os outros negariam a proposta, ou um deles, mal ligado, abriria o `execute`.
- **Opções:** (a) a `Entry` chega a todos esses pontos (`forbidden_entry`, `forbidden_for_agent_entry`, `forbid_checks_entry`, `callable` lendo `Agents` e a `Entry`, aninhadas herdando a de fora); quatro conjuntos pré-compilados, (`forbids`, `agent_forbids`) × (`execute`, confirmação); a `Entry` fica no `Scope` no lugar de `via`, posta pelo método (`execute*`, handler, `propose`, `confirm`), nunca por parâmetro; `Confirmed` só depois de todas as checagens de `NotFound` e step-up; nenhuma camada acima do executor (o `aprumo-axum` do C2b incluído) chama as `*_entry` com entrada vinda de fora; (b) só no `authorize`.
- **Escolha:** (a). Prova por mutação: o conjunto da confirmação em `Direct`, ou `callable` relaxado, derruba `an_agent_never_creates_structural_links` e o teste de `execute` em `agents: confirm`. A regra sobre o `aprumo-axum` está nas pendências do C2b no plano.
- **Por quê:** R1 (nenhuma porta fica com a isenção por descuido), R4, R13, desenho §7 e §12.1.
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** API pública (`*_entry`), executor (`Scope`, `callable`), plano 0.4 (C2b). Revê a D-0195.

## D-0211 — `Entry::Confirmed` nos dois lados do `confirm` (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** a primeira versão avaliava o lado da pessoa em `Direct` e o do agente em `Confirmed`, então a raiz via `confirmed_by` só em metade da avaliação (S-N2).
- **Opções:** (a) `Confirmed(pessoa)` nos dois lados: o `base:agents` não se aplica a Person, então o lado da pessoa é decidido como em `Direct`, e `confirmed_by` aparece para toda a avaliação; (b) manter `Direct` para a pessoa.
- **Escolha:** (a), com a doc corrigida.
- **Por quê:** R1, R13 (a raiz vê a mesma chamada inteira), desenho §12.1.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** executor (`confirm`), doc. Revê a D-0195 e a D-0196.

## D-0212 — A gravação de `via` no executor sai junto; `match` exaustivo sobre `Entry` (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** o `executor.rs` (perto da linha 3248) põe `via` no contexto; com a D-0196 isso passaria a negar tudo, e um `_ =>` sobre `Entry` deixaria uma variante nova abrir em silêncio (S-N3).
- **Opções:** (a) a linha sai no mesmo PR da D-0196 (C2a2), e todo `match` sobre `Entry` dentro dos crates da base é exaustivo, sem `_ =>` (o `#[non_exhaustive]` vale só para fora do crate); (b) duas etapas.
- **Escolha:** (a).
- **Por quê:** R1 (falha fechada sem estado intermediário), R15.
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** executor. Revê a D-0196.

## D-0213 — Hora cheia dos contadores em UTC (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** `date_trunc('hour', x)` em `timestamptz` depende do `TimeZone` da sessão (S-N4).
- **Opções:** (a) `date_trunc('hour', x, 'UTC')` no CHECK, no gatilho e no SQL do executor; (b) fixar o `TimeZone` da sessão.
- **Escolha:** (a).
- **Por quê:** R1, R27 (tempo do banco, sem depender de configuração de sessão).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** formato (0018). Revê a D-0198.

## D-0214 — Lista de pendentes: `next` é a última linha examinada, num cursor selado (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** com `next` só de linha devolvida, uma página sem nenhuma visível parava a lista e escondia as mais antigas, e o proptest "lista × GET" teria de excluir esse caso (U-N3).
- **Opções:** (a) o precedente do §10 do desenho: `next` é a última linha examinada, entregue só num cursor selado pela base (`ListFrom::After` só de cursor selado); o id filtrado não vaza, a lista sempre avança, o resíduo (página vazia com `next`) fica documentado, e o proptest não exclui caso; (b) manter a D-0205.
- **Escolha:** (a).
- **Por quê:** R7 (o selo esconde o id), R15 (o mesmo das outras listas), R21.
- **Revisores:** conferir com os dois revisores no PR do C2a3.
- **Muda:** API (doc de `ConfirmationPage.next`). Revê a D-0205.

## D-0215 — Leitura L10: a auditoria de `unique` em `personal` ainda não existe (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** a D-0197 mandava gravar a auditoria e o rate limit da violação depois do `ROLLBACK`, mas nada disso existe no código: o `personal` de tipo vem na 0.6 (U-N2).
- **Opções:** (a) na 0.4 a barreira é a recusa de compilação (a)–(e); a regra "gravar depois do `ROLLBACK`, numa transação própria" fica escrita, e ela e o teste "a auditoria sobrevive ao `ROLLBACK`" vão para as pendências da 0.6; (b) implementar a auditoria no C2a (fora do plano).
- **Escolha:** (a).
- **Por quê:** R29 (o que não está no plano vira pendência), R1 (a recusa de compilação fecha o caminho antes).
- **Revisores:** conferir com os dois revisores no PR do C2a2.
- **Muda:** proposta (leitura L10), plano 0.4 (pendência da 0.6). Revê a D-0197.

## D-0216 — Menores de API: nomes, `#[non_exhaustive]` nas variantes, code points marcados, marcadores (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** U-N4 (variantes com campos), U-N5 (ZWJ e VS16 marcam emoji composto), U-N6 (aviso de nome nos marcadores gerados), U-N7 (nomes e o tipo de `Confirmed`).
- **Opções:** (a) toda variante com campos de enum público novo (`ShownEffect::*`, `ConfirmationState::Confirmed`, `Proposal::Pending`) fica `#[non_exhaustive]`; ZWJ e VS16 continuam marcados (o mais restritivo) e a vista diz **quais** code points marcou (`"U+XXXX"`), com aviso no README do C2b; `#[allow(non_camel_case_types)]` nos marcadores gerados; `authorize_entry` e `base_text_entry` (e `forbidden_entry`, `forbidden_for_agent_entry`, `forbid_checks_entry`); `Entry::Confirmed(Principal)`, porque não há tipo de id de pessoa na base e criar um seria tipo público de um uso: o `authz` nega `kind` que não é `Person`; doc pública: `Proposal` e `Confirmed` são do executor, e um app que as use só recebe uma decisão; (b) tirar ZWJ e VS16 da lista.
- **Escolha:** (a).
- **Por quê:** R1, R13, R16, regra 3.4.
- **Revisores:** conferir com os dois revisores no PR do C2a2 (nomes, marcadores) e do C2a3 (vista).
- **Muda:** API pública. Revê a D-0187, a D-0195, a D-0204 e a D-0206.

## D-0217 — Menores de teste e doc: o teste de `via` à mão, o rótulo nos Known limits, a doc de `confirmation()` (C2a, rodada 2 da revisão da proposta, 2026-12-19)
- **Dúvida:** U-N1 (o teste de `crates/aprumo/tests/authz.rs`, perto das linhas 236 a 256, monta `via` à mão e quebra com a D-0196), U-N8 (o rótulo do `iss` pode mudar entre o GET e o confirm), U-N9 (`confirmation()` pode escrever).
- **Opções:** (a) no C2a2 o teste é reescrito com `authorize_entry(.., Entry::Handler)` (`Deny` com `Grounds::RootPolicy(0)`; controle `Allow` em `Entry::Direct`), mais um teste novo (contexto com `via` dá `Deny(vec![])`); a tabela de quebras lista os chamadores internos (`executor/aggregate.rs`, perto da linha 388) e esse teste; a edição é listada no PR (RV4-16, se sob CODEOWNERS); linha nova no Known limits do C2b sobre o rótulo; a doc pública de `confirmation()` diz que ela fecha a confirmação quando o catálogo mudou; (b) apagar o teste antigo.
- **Escolha:** (a). Reescrever não enfraquece a asserção: ela continua exigindo o `forbid` da raiz por `via == "handler"`.
- **Por quê:** R13, R19, RV4-16.
- **Revisores:** conferir com os dois revisores no PR do C2a2 (teste) e do C2a3 (doc).
- **Muda:** teste, doc, plano 0.4 (Known limits do C2b). Revê a D-0196, a D-0199 e a D-0203.

## D-0218 — A trava `Update` no `from` de Link já existe: o `from` é sempre o `self` (C2a1, 2026-12-19)
- **Dúvida:** a D-0178 (RV4-14) pede que o executor trave para escrita (`Strength::Update`) o `from` de todo Link que cria ou remove, porque o gatilho `link_bumps_from` da 0018 o atualiza; trava compartilhada nos dois lados daria deadlock. A proposta previa mudar a trava do executor.
- **Opções:** (a) mudar `target_strength` para os modos `link`/`unlink`; (b) constatar que nada muda: a ponta `from` de um Link que o executor escreve é sempre o dono do efeito, o `self` da Operation (ou o `self` de uma aninhada, que o `Mode::Operation` trava `Update`), e o `self` já é travado `Update` (`executor.rs`, passo 4, `requests.push((draft_self.id, Strength::Update))`); os alvos de `link`/`unlink` são a ponta `to`, que o gatilho nunca escreve (`KeyShare` basta). Os Links da base (`roles.rs`, delegações) são `aprumo.*`, que o gatilho ignora.
- **Escolha:** (b), provada por teste e mutação: `tests/link_lock.rs` (`link_from_lock_two_links_from_one_object_never_deadlock`) roda duas execuções reais de `tag` do mesmo `self` com uma terceira conexão segurando os dois `to`, de modo que as duas chegam à trava do `to` antes de escrever; trocar a trava do `self` para `Share` faz uma morrer com 40P01 e o teste cair. Os testes `link_from_lock_*` de `tests/confirmation_schema.rs` mostram o mesmo em SQL puro (controle com `FOR SHARE` dá exatamente um 40P01; com `FOR NO KEY UPDATE`, os dois commitam).
- **Por quê:** R1 (código explícito, sem mudança que não muda nada), R19 (prova por mutação).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** testes; desenho v41 (B1, a frase da trava). Revê a D-0178 e a D-0206.

## D-0219 — Contagem horária: o gatilho recusa a janela futura, não a passada (C2a1, 2026-12-19)
- **Dúvida:** a D-0198/D-0213 escreve no gatilho de `confirmation_counts` que o INSERT só aceita a hora cheia corrente (UTC, relógio do banco). Assim nenhum teste consegue criar uma janela velha para provar a retenção (só o shredder apaga janela mais velha que `CONFIRMATION_RETENTION`) e a varredura, a não ser desligando o gatilho, que pede exceção na lint (do dono).
- **Opções:** (a) pedir ao dono a exceção na lint; (b) o gatilho recusa só a janela **futura** (`window_start > date_trunc('hour', statement_timestamp(), 'UTC')`, AP012); a hora cheia em UTC continua exigida pelo CHECK; (c) testar a retenção sem janela velha.
- **Escolha:** (b). Nenhuma garantia afrouxa: os tetos contam só a janela da hora corrente, que o executor escreve (C2a3); uma janela passada não abre teto nenhum e não apaga contagem (contadores só sobem, chaves não mudam). A janela futura continua recusada, porque adiaria a contagem de uma hora que ainda vem.
- **Por quê:** R19 (teste real, sem mock), parada obrigatória da lint evitada sem relaxar o que a regra protege.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** migração 0018 (gatilho `confirmation_count_kept`), teste `ap012_counts_only_grow_and_never_open_a_future_hour`, desenho v41 (B1). Revê a D-0198 e a D-0213.

## D-0220 — O enquadramento dos hashes da confirmação usa 8 bytes de tamanho (C2a1, 2026-12-19)
- **Dúvida:** o §4.1 da proposta diz "o enquadramento do código atual (`part` do `worker.rs`)" e, na mesma frase, "`len` em 8 bytes big-endian"; o `part` do `worker.rs` escreve 4 bytes (`u32`).
- **Opções:** (a) 4 bytes, igual ao worker; (b) 8 bytes, como o texto pede; (c) mudar o worker para 8.
- **Escolha:** (b), num `part` privado de `aprumo::confirmation` (`u64` big-endian). O worker fica como está: mudar mudaria as chaves de idempotência já gravadas.
- **Por quê:** o texto explícito da proposta aprovada vence a referência genérica; domínios separados (R27) impedem colisão entre os dois formatos.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** `aprumo::confirmation` (doc do módulo diz o formato; vetores fixos calculados fora do Rust).

## D-0221 — `SUSPICIOUS_CHARS` conferida contra as tabelas Unicode do `regex-syntax`, não contra um arquivo do UCD guardado (C2a1, 2026-12-19)
- **Dúvida:** o §4.6 pede a constante "conferida por teste contra o arquivo do UCD 15.0 guardado no repositório". O host `unicode.org` é recusado pelo proxy deste ambiente (403), então o arquivo não pôde ser baixado; escrevê-lo à mão seria inventar a fonte da verdade.
- **Opções:** (a) parar; (b) guardar um arquivo do UCD reescrito à mão; (c) conferir cada code point (0 a U+10FFFF) contra `\p{Bidi_Control}` e `\p{Default_Ignorable_Code_Point}` do crate `regex` (já dependência de desenvolvimento do `aprumo-postgres`, sem dependência nova), cujas tabelas são do Unicode 16.0; nessas duas propriedades o 16.0 é igual ao 15.0 (a constante tem as faixas do §4.6).
- **Escolha:** (c): teste do módulo `aprumo::confirmation` (`regex` como dependência de desenvolvimento do `aprumo`; na revisão do C2a1 saiu de `aprumo-postgres/tests/suspicious_chars.rs`). A constante segue fixa no código (nunca lida de crate em execução). Pendência: trocar a fonte do teste pelo arquivo do UCD 15.0 quando o host estiver acessível (o dono ou o C2b). A constante ganha duas funções puras públicas, `is_suspicious` e `suspicious_chars` (o C2b e o executor marcam texto com elas).
- **Por quê:** R12 (teste independente da implementação), R24 (sem dependência nova).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** teste; `aprumo::confirmation`; plano 0.4 (Pendências).

## D-0222 — `encode_input` e os hashes devolvem erro tipado (C2a1, 2026-12-19)
- **Dúvida:** a proposta escreve `encode_input(values, fields) -> serde_json::Value` e não diz o que os hashes fazem com número fora do JCS. Um `InputValues` montado à mão pode trazer o que o fio recusaria (`Int` acima de 2^53 − 1, texto com NUL, id repetido, campo não declarado), e o `decode(encode(x)) == x` deixaria de valer.
- **Opções:** (a) infalível, escrevendo o que vier; (b) `Result<Value, InputError>`, recusando com o erro do campo o que o `decode_input` recusaria; os hashes devolvem `HashError` (`Number`, `NotJsonObject`).
- **Escolha:** (b). O `null` do opcional ausente fica no canônico (o §4.3 pede todo campo declarado); o teste de ida e volta tira os `null` antes do `decode_input`, que os recusa no fio (documentado na função).
- **Por quê:** R12 (nada arredondado em silêncio), regra de código (erros com tipos próprios).
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** `aprumo::wire`, `aprumo::confirmation`, CHANGELOG.

## D-0223 — No C2a1, o hash da declaração é função pura de um JSON; quem monta o JSON vem com as macros (C2a1, 2026-12-19)
- **Dúvida:** o §4.2 diz que o `Executor::new` monta a declaração a partir das metas, e o C2a1 pede "hash da declaração muda com cada campo de 4.2". Campos do §4.2 (`agents`, `writes_access`, a marca `display` do efeito) só existem depois do C2a2.
- **Opções:** (a) montar já no C2a1 com os campos que existem; (b) no C2a1, `decl_hash(&Value)` pura, testada com o JSON do exemplo do §4.2 mudando um campo por caso (Link resolvido, `requires`, `sensitive`, `access`, `display`, `personal` e os outros); a montagem a partir das metas entra no C2a3, junto do `propose`, com teste de cada campo vindo da macro.
- **Escolha:** (b). Nada usa o hash antes do C2a3.
- **Por quê:** R1 (localidade: a montagem mora onde é usada), sem estado intermediário que afrouxe algo.
- **Revisores:** conferir com os dois revisores no PR do C2a1.
- **Muda:** `aprumo::confirmation` (testes), plano 0.4 (C2a3: montagem da declaração e seu teste por campo vindo da macro).
- **Nota (revisão do C2a1, U-2):** o teste de ordem lê um texto com as chaves em ordem inversa e obtém o mesmo hash. Isso prova só que a forma canônica ordena as chaves do texto lido; a garantia de que a mesma declaração dá o mesmo hash entre execuções é do C2a3, que monta a declaração sempre do mesmo jeito (teste lá).

## D-0224 — Janela da contagem: abre só a hora corrente ou uma janela já fora da retenção; só a hora corrente cresce (C2a1, revisão 1, 2026-12-19)
- **Dúvida:** a D-0219 deixou o gatilho de `confirmation_counts` recusar só a janela futura, para os testes criarem janela velha. Os revisores (S-I1, U-I2) apontaram que assim uma janela passada dentro da retenção pode nascer ou crescer, e que a regra dependia do fuso só pelo CHECK.
- **Opções:** (a) voltar à D-0198 (só a hora corrente; testes de retenção pedem exceção na lint); (b) INSERT aceita só `window_start = date_trunc('hour', statement_timestamp(), 'UTC')` ou uma janela anterior ao limite da retenção; UPDATE só na janela da hora corrente; o limite sai de uma função só.
- **Escolha:** (b). A função `aprumo.confirmation_retained_since()` (`statement_timestamp() - interval '30 days'`, igual a `CONFIRMATION_RETENTION`, teste confere) é o limite usado no INSERT e no DELETE de `confirmation_counts`, no DELETE de `confirmations` e na varredura. Uma janela anterior ao limite nasce morta: não cresce (UPDATE só na hora corrente) e o shredder já pode apagá-la; serve só para provar retenção e varredura sem desligar gatilho. Nenhuma janela dentro da retenção nasce ou cresce fora da hora corrente, em qualquer fuso de sessão (hora calculada em UTC no gatilho, não só no CHECK). Índice `(root, window_start)` para a varredura.
- **Por quê:** R19 (teste real, sem exceção na lint) sem deixar janela passada viva; regra determinística (mutantes de fuso e de janela passada caem sempre).
- **Revisores:** pedido na rodada 1 da revisão do C2a1.
- **Muda:** migração 0018 (função, gatilho, índice), `sweep_confirmations`, testes de `confirmation_schema`, proposta §1.2/§1.4, plano 0.4 (C2a1), desenho v41 (B1). Revê a D-0219.

## D-0225 — Na criação, o gatilho confere o tipo de quem a confirmação nomeia (C2a1, revisão 1, 2026-12-19)
- **Dúvida:** o INSERT de `confirmations` não conferia que `agent` é um agente, que `behalf` é do tipo de `behalf_kind`, nem que a vista é de uma pessoa (U-5).
- **Opções:** (a) deixar para o executor (C2a3); (b) AP012 no gatilho: `agent` é `aprumo.Principal` de `kind` `agent`; `behalf_kind = 'person'` exige `aprumo.Principal` de `kind` `person`; `behalf_kind = 'role'` exige `aprumo.Role`; `confirmation_views.person` é `aprumo.Principal` de `kind` `person`.
- **Escolha:** (b). O C2c pode rever `agent` se o worker ou o sistema vierem a propor.
- **Por quê:** R6 (a garantia mora no banco), mesma forma das checagens de quem confirma e rejeita.
- **Revisores:** pedido na rodada 1 da revisão do C2a1.
- **Muda:** migração 0018 (`confirmation_kept`, `confirmation_view_kept`), semente dos testes (agente e pessoa como principais).

## D-0226 — Menores da revisão 1 do C2a1 (C2a1, revisão 1, 2026-12-19)
- **Dúvida:** como fechar os menores sem mexer em garantia.
- **Escolha:** `sweep_confirmations` devolve `ConfirmationSweep { confirmations, count_windows }` (os dois números, não a soma). As mensagens AP012 nomeiam o culpado ("the key of a count never changes"; o id em "what confirmation % asks never changes"): o id não é dado de titular, e o `Error` do cliente não carrega a mensagem do banco (só o log do servidor). O teste `objects_version_null_is_compared_with_is_not_distinct_from` sai do C2a1 (não publicado, fora de CODEOWNERS) e volta no C2a3, onde a comparação existe. A doc de `decl_hash` não promete cancelamento: o que decorre de uma declaração diferente é do C2a3.
- **Por quê:** R1 e R3 (o que se lê diz o que faz).
- **Revisores:** pedido na rodada 1 da revisão do C2a1.
- **Muda:** `executor::confirmation`, migração 0018, `confirmation_schema`, `aprumo::confirmation`, plano 0.4 (C2a3).

## D-0227 — O `kind` de `aprumo.Principal` fica preso no banco, no C2a3 (C2a1, revisão 2, 2026-12-19)
- **Dúvida:** o AP012 confere "é pessoa" e "é agente" por `attrs ->> 'kind'` de `aprumo.Principal`, e `attrs` é coluna que o papel do app escreve (N2 da segurança). Hoje só o executor impede um app de trocar o `kind`.
- **Opções:** (a) registrar que essa garantia mora no executor; (b) prender o `kind` no banco com gatilho que o torna imutável, num marco futuro.
- **Escolha:** (b), no C2a3, antes de `propose`/`confirm` gravarem e fecharem confirmações de verdade. Até lá nada do executor escreve em `aprumo.confirmations`, então nenhuma garantia depende da lacuna.
- **Por quê:** R1 (falhar fechado: a garantia do AP012 não pode depender de o app não escrever o que tem GRANT para escrever).
- **Revisores:** pedido na rodada 2 da revisão do C2a1.
- **Muda:** plano 0.4 (pendência do C2a3).

## D-0228 — A transitividade de `agents:` mora no `define_operation!`, não no `catalog!` (C2a2, 2026-12-19)
- **Dúvida:** a proposta (§3.1) põe a transitividade de `agents:` nas aninhadas no `catalog!`, "só ele vê a árvore inteira". No código, o `define_operation!` já vê a `OperationMeta` de cada aninhada (a mesma via que leva `sensitive` e `structural`), e uma aninhada não tem aninhadas (`uses` não se aninha).
- **Opções:** (a) no `catalog!`, como escrito; (b) const no `define_operation!` de fora (`decl::nested_agents`), com as três mensagens da tabela.
- **Escolha:** (b). A árvore inteira tem um nível, então o `define_operation!` de fora a vê inteira; o erro aponta a Operation culpada, no arquivo dela (localidade). Um trybuild por linha (`agents_allow_through_confirm`, `agents_allow_through_never`, `agents_confirm_through_never`).
- **Por quê:** R3 (o erro aponta o culpado), localidade (CLAUDE.md).
- **Muda:** `decl::nested_agents`, `define_operation.rs`; proposta §3.1 lida assim.

## D-0229 — Linhas inalcançáveis das tabelas de recusa (C2a2, 2026-12-19)
- **Dúvida:** duas linhas da proposta não têm como acontecer no código de hoje: `agents: allow` estrutural **por Link de aninhada** (uma aninhada não tem `uses`, então não cria nem remove Link) e o caso (d) de `personal` → `unique` (Link criado com `constraints: [unique]`: Links não têm `unique` neste código).
- **Opções:** (a) inventar um caminho para testar; (b) manter a conferência const onde ela se escreve sem custo (`nested_agents` cobre `allow` com aninhada de `agent_structural` por Link), sem trybuild, e registrar.
- **Escolha:** (b). O caso (d) não tem código: nasce com o `unique` de Link, se vier. A mensagem de `allow` estrutural por aninhada existe e fica sem trybuild até uma aninhada poder ter `uses`.
- **Por quê:** R1 (a conferência existe, falha fechado se o caminho nascer), sem teste de caso impossível.
- **Muda:** `decl::nested_agents`; plano 0.4 (pendência: trybuild quando o caminho existir).

## D-0230 — Alvo de `display` cujo tipo só o executor conhece fica para o C2a3 (C2a2, 2026-12-19)
- **Dúvida:** a recusa de `display` precisa do tipo do alvo. A macro o sabe para `root.T[..]`, `input.xs[] in root.T`, `self`, o pai de `create` (`<on>::PARENT`) e `links(L).to` (`Link::TO`). Um `input.x => reference` sem Link no caminho só tem tipo em execução.
- **Opções:** (a) recusar todo alvo sem tipo conhecido em `agents: confirm`; (b) conferir o que se sabe e deixar o resto à vista do C2a3, que mostra o alvo pelo id e pelo tipo carregado.
- **Escolha:** (b), com pendência no C2a3: a vista recusa montar uma confirmação cujo alvo sem `read` não tem `display` (falha fechado na proposta), com teste. Ampliada pela D-0237 a todo alvo cujo tipo a macro não confere.
- **Por quê:** (a) recusaria Operations corretas (R13); a barreira de execução fecha o resto (R1).
- **Muda:** `define_operation.rs`; plano 0.4 (C2a3).

## D-0231 — Texto do E0277 do setter de `access` (C2a2, 2026-12-19; revista pela D-0239)
- **Dúvida:** a proposta pede marcadores legíveis (`access::Account_frozen`, `op::account_freeze`). O handle de `self` já carrega o marcador da Operation que a macro gera (`AccountFreeze`), e o atributo vira `access::Account_frozen`.
- **Escolha:** o `#[diagnostic::on_unimplemented]` diz "operation `AccountFreeze` sets `Account_frozen`, an `access` attribute, without declaring it", com a nota "add it to `writes_access: [...]` in the `define_operation!` of `AccountFreeze`". O E0277 aponta a chamada `set_frozen(..)`. O `.stderr` real está no trybuild `writes_access_undeclared_setter`.
- **Por quê:** renomear o marcador da Operation mexe em todo `apply` escrito à mão (`AccountSet<'_, AccountFreeze>`) sem ganho de segurança; o erro já nomeia tipo, campo e conserto.
- **Muda:** `run::WritesAccess`, `define_type.rs`, `define_operation.rs`.

## D-0232 — `writes_access` e o handler `system`; entrada derivada no `run_in` (C2a2, 2026-12-19)
- **Dúvida:** (1) num handler `system`, a proposta diz que uma escrita de `access` sem cobertura "morre `call_structural`". (2) Quem põe a `Entry` no `Scope`.
- **Escolha:** (1) o worker trata `writes_access` declarado como estrutural (`check_call`: `call_structural`, teste `a_system_call_to_an_operation_declaring_writes_access_dies_structural`); uma escrita de `access` **não declarada** (só `Runnable` à mão) é negada pelo executor a qualquer ator, e no handler a linha morre `denied`. As duas falham fechado; o `.stderr` dos `handler_access_*` não muda. (2) `run_in` deriva a entrada do `handler` (`Handler` com handler, `Direct` sem); o C2a3 acrescenta `Proposal`/`Confirmed` pelos métodos novos. O teste em `Direct` é só controle (o `callable` já nega `confirm` ao agente ali; D-0236): o S-M6 de verdade, nas entradas `Proposal` e `Confirmed`, é pendência que **bloqueia o `propose`** do C2a3. A escrita não declarada no handler (`a_system_call_writing_access_undeclared_dies_denied`) é recusada por duas guardas: a antiga (a execução `system` age pelo cargo dono, e quem age por outro não escreve `access`) e a barreira de `writes_access`; só tirar as duas deixa a linha passar (mutação).
- **Por quê:** R1; nenhum caminho público monta `Proposal`/`Confirmed` antes do C2a3.
- **Muda:** `worker.rs`, `executor.rs`; plano 0.4 (C2a3: S-M6 nas quatro entradas).

## D-0233 — Fixtures que mudam de `agents:` (C2a2, 2026-12-19)
- **Dúvida:** além do `share` (pedido), o `tidy` de `tests/grants.rs` remove um `grant` com `agents: allow`, que deixa de compilar; e `seal`/`clear` do fixture do executor eram o caminho do teste da segunda barreira (aninhada fechada a agentes).
- **Escolha:** `tidy` → `agents: confirm` (o teste segue esperando `Denied` do agente, mesma asserção; **corrigido pela D-0234:** a asserção é a mesma, mas a garantia provada mudou, pois agora o `callable` recusa antes da barreira `structural_allowed`). O teste da segunda barreira (`an_agent_cannot_reach_through_an_operation_closed_to_agents`) usa um catálogo editado à mão em que `seal` diz `Allow`, porque a macro já não deixa compilar o caso; assim a barreira de execução continua provada.
- **Por quê:** nenhuma garantia relaxa; o teste de ataque mantém nome e asserções.
- **Revisores (rodada 2):** a barreira `structural_allowed` ficou sem teste (mutante `|| true` vivo); a D-0234 devolve a prova.
- **Muda:** `tests/grants.rs`, `tests/executor.rs`.

## D-0234 — A barreira `structural_allowed` volta a ter prova (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** com `share`, `tidy` e `sell` em `agents: confirm`, o `callable` recusa o agente antes da barreira do executor; trocada a guarda por `true`, todos os testes passavam (B1 das duas revisões).
- **Escolha:** dois testes com catálogo editado à mão (como `seal`/`clear`), em que `folder.share`, `folder.tidy` (`grant`) e `order.sell` (`cedar_attr: owner`) dizem `Agents::Allow`: `an_agent_never_creates_structural_links_even_where_the_catalog_opens_them` (`tests/grants.rs`) e `an_agent_never_writes_an_owner_link_even_where_the_catalog_opens_it` (`tests/owned_lists.rs`). O agente de pessoa e o de cargo recebem `Denied`, sem efeito (contagem de `Share`, de `Order` e de `Seller` igual). Cada chamada é feita e só depois as respostas são conferidas, para que cada uma, sozinha, prove a barreira: com `if !agent || true`, as seis respostas deixam de ser `Denied` (seis `Ok`). O agente de cargo da venda tem o cargo `owner`, que tem os grupos de gestor que a regra de dono pede, para a recusa vir só da barreira. Corrige a D-0233.
- **Por quê:** R1 (toda guarda nova ou mantida tem prova por mutação).
- **Revisores:** B1 da rodada 2 do C2a2.
- **Muda:** `tests/grants.rs`, `tests/owned_lists.rs` (ajudantes `folders_on`, `shop_on`).

## D-0235 — Edição de trybuild sob CODEOWNERS no C2a2 (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** três `.rs` de `tests/macros/fail/` (sob CODEOWNERS) mudaram: `handler_access_in_ops.rs` e `handler_access_by_named_write.rs` ganharam `writes_access: [frozen]` na mesma linha (o setter de `access` sem a declaração deixou de compilar, e o erro esperado é outro); `apply_reaches_setter_recorder.rs` passou a nomear `AccountSet<'_, AccountFreeze>` (os setters são genéricos na Operation). Não mudar era impossível; nenhuma asserção enfraqueceu (os `.stderr` dos dois primeiros não mudaram).
- **Escolha:** registrar a edição e devolver o poder de discriminar que `handler_access_in_ops` perdeu (com `writes_access`, ele também cai pelo critério novo): trybuild novo `handler_access_type_in_ops`, Operation sobre tipo com atributo `access`, sem `writes_access` e sem escrever o atributo, no `ops` de um handler `system`: recusada pelo critério de hoje (o tipo decide).
- **Por quê:** RV4-16 (edição sob CODEOWNERS listada com motivo); R1.
- **Revisores:** I1 da rodada 2 do C2a2.
- **Muda:** `tests/macros/fail/`.

## D-0236 — O teste de S-M6 em `Direct` é controle (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** `a_hand_written_confirm_that_writes_access_is_refused_to_agents` roda em `Direct`, onde o `callable` já nega qualquer `agents: confirm` ao agente: não prova a recusa de `writes_access`.
- **Escolha:** renomeado para `control_a_hand_written_confirm_that_writes_access_is_refused_in_direct` (teste novo deste marco, ainda fora da `main`), com o comentário de que é controle. O S-M6 (o mesmo catálogo, pelas entradas `Proposal` e `Confirmed`) é pendência que bloqueia o `propose` do C2a3.
- **Por quê:** R1 (um teste conta só pelo que prova).
- **Revisores:** I3 da rodada 2 do C2a2.
- **Muda:** `tests/executor.rs`, D-0232, plano 0.4 (C2a3).

## D-0237 — `display` conferido também em `parent` e `self.parent` (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** a recusa de `display` em compilação não via a origem `parent` nem o passo `.parent` de `self`.
- **Escolha:** os dois usam `<on>::PARENT` (trybuild `display_parent`). Caminhos de vários Links, `actor.links(L).to`, `input.x` sem Link e outros cujo tipo a macro não conhece: o desenho (§3.1, v43) diz "conferido em compilação onde o tipo é conhecido; o resto é recusado pela vista da confirmação"; a pendência da D-0230 vale para todo alvo sem tipo conferido. `self.links(L)` sem `.to` resolve as pontas `to` (o executor trata `.links(L).to` como o mesmo conjunto), então `Link::TO` é o tipo certo.
- **Por quê:** R1, R13.
- **Revisores:** I4 da rodada 2 do C2a2.
- **Muda:** `define_operation.rs`, desenho §3.1 (v43), D-0230.

## D-0238 — `confirmations_own` para todo handler que entrega e que um agente põe em marcha (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** o plano (escolha da RV2-7) pede confirmação para a entrega posta em marcha por agente também em handler `as: causer`; o C2a2 só exigia o grupo do dono de handler `system`.
- **Escolha:** `confirmations_unheld` passa a olhar também todo handler com `deliver` alcançável por uma Operation que não é `agents: never` (`agent_reachable`, qualquer autoridade): sem cargo com `aprumo.confirmations_own`, não compila; a mensagem nomeia o handler e a Operation que o põe em marcha (trybuild `handler_causer_deliver_unconfirmable`). A cadeia de handlers vai até `handlers.len()` (o catálogo recusa ciclos), não mais `MAX_NESTING_DEPTH`. A mensagem do `system` também nomeia a Operation.
- **Por quê:** R1, R13 (ninguém poderia confirmar).
- **Revisores:** I5 e menor 6 da rodada 2 do C2a2.
- **Muda:** `handler::confirmations_unheld`, `agent_reachable`, `deliver_unconfirmable`, `catalog!`.

## D-0239 — Um trait por atributo `access` no E0277 (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** o E0277 da D-0231 nomeava os marcadores (`Account_frozen`), não o atributo e o tipo.
- **Escolha:** o `define_type!` gera, por atributo `access`, `access::<Tipo>_<attr>_writes` com `#[diagnostic::on_unimplemented]` literal e supertrait `WritesAccess<marcador>` (implementado para todo `Op` que o `define_operation!` declara); é o bound do setter. O erro diz "operation `AccountFreeze` sets `frozen`, an `access` attribute of `Account`, without declaring it", nota "add `writes_access: [frozen]` to the `define_operation!` of `AccountFreeze` (`define_operation! { <name> on Account, ... }`)". O nome curto da Operation não aparece: o `define_type!` não o conhece e o `{Self}` é o marcador (`<Tipo><Nome>`); a doc do `define_operation!` diz isso. O selo de `WritesAccess`/`Declared` é por convenção (um macro que expande no crate do app o implementa, então o app também poderia); a doc diz "sealed by convention; the executor refuses regardless".
- **Por quê:** R3 (o erro aponta o culpado em palavras).
- **Revisores:** I6 e menor 1 da rodada 2 do C2a2.
- **Muda:** `define_type.rs`, `run::WritesAccess`, doc do `define_operation!`, D-0231.

## D-0240 — A aninhada vale pelo que o catálogo declara (C2a2, revisão 2, 2026-12-19)
- **Dúvida:** `may_set_access` aceitava o `writes_access` do `meta` da aninhada recebida (um `Runnable` à mão poderia declarar por si). E a chave é o Object: uma aninhada sobre o mesmo Object da de fora cobriria escritas da de fora.
- **Escolha:** a aninhada cobre só o que ela **e** a Operation de mesmo nome no catálogo (`Declarations.operations`) declaram (teste `a_nested_operation_covers_only_what_its_catalog_entry_declares`: um `batch.seal` à mão escreve através de um `item.close` à mão que diz `writes_access: [closed]`, com `closed` `access`; `Denied` sem efeito; sem o filtro, passa). A chave por Object fica: separar as escritas por Operation pede marcar cada efeito com quem o fez, o que não é barato agora; o caso só alcança `Runnable` escrito à mão (a macro não deixa uma Operation escrever através de outra sobre o próprio `self` com `access` não declarado). Resíduo registrado.
- **Por quê:** R1 (o catálogo é a fonte), sem custo de reestruturar efeitos.
- **Revisores:** menor 2 da rodada 2 do C2a2.
- **Muda:** `executor.rs`.

## D-0241 — Menores da revisão 2 do C2a2 (C2a2, revisão 2, 2026-12-19)
- **Escolha:**
  - Os conjuntos de `forbid` viram `ForbidSets { execute, confirmation }`, no lugar de `[_; 2]`.
  - O `confirmed_by` usa a raiz do alvo (`target.root`), como o resto do pedido.
  - O `callable` volta aos argumentos separados, com `#[allow(clippy::too_many_arguments)]` (precedente do arquivo).
  - Mensagens:
    - `personal_setter_unique` diz que é aproximação.
    - `display_*` citam um atributo real do tipo.
    - `handler_deliver_owner_unconfirmable` nomeia a Operation.
    - O span de `agents_confirm_sensitive` vai em `agents: confirm`.
    - O de `role_names_another_base_group` cobre o nome inteiro.
  - Proptest novo no `authz`: os três `agents:` × as quatro entradas contra o modelo dos dois conjuntos.
  - O `base explain` diz "refused at run time (writes access through `x`)" em `agents: allow` que escreve `access` por aninhada.
  - A barreira de `access` em execução é provada também para `System`, e no worker para a escrita não declarada (`denied`).
- **Por quê:** R3, R1.
- **Revisores:** menores e I2, I7 da rodada 2 do C2a2.
- **Muda:** `authz.rs`, `executor.rs`, `decl.rs`, macros, `explain.rs`, testes.

<!-- Próxima: D-0242 -->
