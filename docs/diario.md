# aprumo — diário

## Para o dono
- [ ] Ruleset da `main` (Settings → Rules → Rulesets → `main`): desligar *Require extra approval for unattributed changes* (em *Require a pull request before merging* → *Additional settings*), para o merge autônomo não travar.
- [ ] L2 já está na `main`: no mesmo ruleset, em *Require status checks to pass*, adicionar `perf` e `tests-guard`.
- [ ] Ruleset da `main`: exigir revisão de CODEOWNERS (*Require review from Code Owners*), se ainda não estiver ligado. Sem isso um PR pode editar o próprio workflow do `tests-guard` (D-0011).
- [ ] D-0024: a carência do agregado (L4) tem o limite da janela sem prova por mutação; decidir se a lint isenta `tests/aggregates.rs` (ou sanciona um `UPDATE` de envelhecer) para o teste envelhecer `changed_at`.
- [ ] D-0001: confirmar se o B1 do desenho deve registrar a exceção da migração 0009 (backfill direto, sua decisão 9). Hoje o desenho não muda; a exceção está só no plano e em `docs/decisoes.md`.

---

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
