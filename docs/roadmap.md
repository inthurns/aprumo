# aprumo — roteiro depois da 0.2

Tudo o que falta do desenho até a 1.0, em ordem. Cada release tem um plano detalhado, no mesmo formato do `docs/plan-leitura-execucao.md`:
- decisões já tomadas;
- marcos com entrega;
- testes de ataque escritos antes;
- revisão final;
- parada na tag.

Cada plano é executado pelo ciclo de `docs/autonomia.md`, e as dúvidas que surgirem são decididas por `docs/regras-de-decisao.md`.

| Release | Plano | O que entrega | Depende de |
|---|---|---|---|
| 0.2 | `plan-leitura-execucao.md` | Leitura: GET, listas, owner, aggregate | — |
| 0.3 | `plan-0.3-reacoes.md` | Handlers, outbox/worker, `after`/`Tick`, caixa de entrada, proveniência e `Tainted` | 0.2 |
| 0.4 | `plan-0.4-confirmacao.md` | Delegação completa, confirmação humana, `by_agent`, revogação de principal | 0.3 |
| 0.5 | `plan-0.5-equipes-administracao.md` | Equipes e grant para equipe, cargos em runtime, policies editáveis, Operations sobre Link, aninhadas com `uses`, `root.create` | 0.4 |
| 0.6 | `plan-0.6-dados-pessoais.md` | `Personal<T>`, KMS/DEK, blind index, shredding, `rekey`, exclusão definitiva | 0.5 |
| 0.7 | `plan-0.7-limites-feed.md` | Rate limit geral, feed, SSE, efêmeros, exportação do titular | 0.6 |
| 0.8 | `plan-0.8-integracoes.md` | Egress, integrações, `call`, webhooks/`route`, `payment_data`, e-mail, Blobs, importação | 0.7 |
| 0.9 | `plan-0.9-agentes-da-base.md` | `define_agent!`, etiquetas de leitores e autores, rascunhos, `processor: llm`, `classify`, MCP | 0.8 |
| 0.10 | `plan-0.10-identidade-externa.md` | `define_actor!`, OIDC multi-issuer e JIT, SCIM, Shared Signals, AuthZEN | 0.9 |
| 1.0 | `plan-1.0-estabilizacao.md` | Lote offline, migração em lotes, âncora/restore/épocas, DX, supply chain, API estável | 0.10 |

---

## Como seguir de uma release para a outra

1. **Fim da release:** termina na parada da tag (parada 1).
   - Enquanto espera o dono criar a tag, o Claude Code já pode começar o plano seguinte **até o primeiro merge que dependa de código ainda não publicado**. O trabalho continua em branches empilhados, sem merge, como descrito em `autonomia.md`.
   - Antes de começar, a **revisão do plano** (passo 2) pode rodar.
2. **Revisão do plano antes do primeiro marco:** três subagentes independentes, cada um lendo o desenho, as regras de decisão e o plano:
   - **executor:** "onde eu teria de parar para perguntar?";
   - **atacante:** "onde fica uma brecha?";
   - **usuário do framework:** "o que fica difícil ou surpreendente?".

   As respostas entram no próprio plano, numa seção "Decisões da revisão", com o número em `docs/decisoes.md`. Repetir até uma rodada não mudar o que se constrói (no máximo três).

   Isso vai num PR só de docs, pelo ciclo normal.
3. **O que o plano não decide:** vale `docs/regras-de-decisao.md`, nesta ordem de autoridade: desenho → decisões do dono → plano → regras → "Dúvida nova".
4. **O que o código encontrar diferente do plano:** se o plano supõe algo que o código não tem (ex.: uma pendência já resolvida, ou uma API com outro nome), o código manda. Registre em `docs/decisoes.md` e ajuste o plano no mesmo PR.
5. **Mudanças de desenho:** todo plano que acrescenta garantia ou forma nova atualiza o `docs/design.md` no PR do marco, com a versão incrementada (R30).
   - Os pontos marcados "parada 5" nos planos **não** entram no desenho sem o dono:
     - `SECURITY DEFINER` do `DekStore` (0.6);
     - `access` por agente (0.4);
     - exceção SCIM (0.10);
     - remoção da exceção da R1 (0.4).
   - Para cada um, o código vai atrás de feature desligada, com testes, e a pergunta fica em "Para o dono".

## Paradas já previstas nos planos

O dono verá estas perguntas em "Para o dono", no `docs/diario.md`, ao longo do caminho. Nenhuma bloqueia o resto da release.

| Release | Pergunta |
|---|---|
| 0.4 | Remover a exceção de leitura `by_agent` da R1 (PR separado em `regras-de-decisao.md`). |
| 0.4 | Ligar a escrita de `access` por agente via confirmação (feature `confirm-access`). |
| 0.4 | Handler `system` com Operation estrutural em `ops` (a RV-9 do plano; D-0142). |
| 0.4 | Dispensar a confirmação do `owner` para si, por agente, em Object criado pela mesma Operation (D-0142). |
| 0.4 | Exceção da caixa interna para a própria delegante, que relaxa a letra do §4.1 (D-0172). |
| 0.6 | Onde guardar as DEKs: schema `aprumo_keys` com `SECURITY DEFINER` revisado, ou processo/banco separado. |
| 0.6 | Shredding automático quando a retenção vence (hoje exige humano com step-up). |
| 0.8 | Importar já com dono (`cedar_attr: owner`), hoje proibido pelo §6. Publicar `aprumo-s3`/`aprumo-clamav`. |
| 0.10 | As três exceções do SCIM (membros de equipe, `identity.add`, desativação). |
| 0.10 | Login automático no primeiro acesso (JIT, feature `oidc-jit`), que relaxa o §12.1. |
| 1.0 | Modo de recuperação para âncora divergente. Desligar a auto-aprovação no environment `release`. |
| todas | Criar a tag de cada versão. |

---

## Fora do escopo do Claude Code
- O app privado do dono: nada dele entra aqui, nem como exemplo.
- Usar o aprumo no app privado é do dono. Quando o dono relatar algo que faltou lá, isso entra aqui como pendência genérica, sem detalhe do produto.

## Regras que valem para todos os planos (da revisão)

- **Nomes da base** sempre sob `aprumo.` (Operations, grupos, tipos, Links). O `catalog!` recusa nome do app que comece com `aprumo`.
- **Nenhum crate novo publicado** sem o dono: o que for crate novo nasce `publish = false`, ou vira módulo/feature de crate existente.
- **Toda rota nova fica sob `/r/{raiz}/`.** Cada release acrescenta os seus prefixos a `RESERVED_PREFIXES`, com caso no trybuild:
  - `confirmations`, `feed`, `ephemeral`, `exports`, `lookup`, `hooks`, `scim`, `access`, `batch`.
- **Contadores de limite** são gravados numa transação curta separada, nunca na transação do que é contado.
- **Todo lugar novo que guarda dado de titular** entra no `SHRED_INVENTORY` (0.6 RV-7) e no teste de varredura.
- **Cada plano lista no CHANGELOG** o antes e depois de toda mudança de sintaxe, e as chaves novas do `catalog!`.
