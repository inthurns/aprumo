# aprumo — decisões tomadas sem o dono

Registro das decisões que o Claude Code toma sozinho, pelo formato de `docs/autonomia.md`. Numeradas em sequência; nunca apagadas. Decisões do dono continuam nos planos (seções "Decisões do dono").

## D-0001 — Backfill da 0009 direto na migração, apesar do B1 (L2, 2026-12-16)
- **Dúvida:** o B1 do desenho proíbe migração com transação longa ("lotes ≤ 5 s"); a decisão do dono 9 manda o backfill do `path` direto na migração 0009.
- **Opções:** seguir o B1 e criar já a migração em lotes; seguir a decisão 9 como exceção limitada à 0009; mudar o B1.
- **Escolha:** exceção limitada à 0009, como o dono decidiu na sessão de 2026-12-16 (a 0.1 não tem bases grandes; o CHANGELOG avisa da janela). O B1 **não** muda; a migração em lotes segue como pendência e vale para toda migração nova com backfill.
- **Por quê:** instrução direta do dono na sessão (`docs/autonomia.md`, "Instruções do dono"); mudar o B1 seria afrouxar o desenho (parada 5), então a confirmação de registrar a exceção no desenho fica em "Para o dono".
- **Muda:** nada no desenho; `docs/plan-leitura.md` (decisão 9) já descreve a exceção.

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

<!-- Próxima: D-0008 -->
