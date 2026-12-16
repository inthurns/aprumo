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

<!-- Próxima: D-0004 -->
