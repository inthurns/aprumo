# aprumo — roteiro depois da 0.2

O que vem depois da leitura, em ordem. Cada item vira um plano próprio (`docs/plan-<nome>.md`) escrito pelo Claude Code, pelo processo abaixo, e é executado pelo ciclo de `docs/autonomia.md`. Cada release (`0.3`, `0.4`, ...) termina na parada obrigatória da tag.

A ordem vem do que destrava o uso real do aprumo: primeiro o que um app precisa no dia a dia, depois o que só alguns apps precisam.

---

## Como nasce cada plano

1. **Rascunho:** o Claude Code escreve `docs/plan-<nome>.md` no formato do `docs/plan.md` (marcos, entrega, testes de ataque escritos antes, "Pronto quando"), a partir do desenho e das decisões já tomadas abaixo.
2. **Caça de dúvidas:** três subagentes independentes leem só o desenho, as regras de decisão e o rascunho, cada um com um papel:
   - **executor:** "eu vou implementar isto; onde eu teria de parar para perguntar?";
   - **atacante:** "onde este plano deixa uma brecha de segurança ou isolamento?";
   - **usuário do framework:** "o que fica difícil, implícito ou surpreendente para quem escreve um app?".
3. **Respostas:** cada dúvida é respondida pelas regras de decisão (com os dois revisores quando mexe em API, formato ou segurança) e escrita **no próprio plano**, numa seção "Decisões", com o número em `docs/decisoes.md`.
4. **Segunda caça:** os mesmos três papéis, agora com o plano respondido. Repita até uma rodada não trazer dúvida que mude o que se constrói (no máximo três rodadas; o que sobrar vira decisão pela R1).
5. **PR do plano** (só docs) pelo ciclo, e depois os marcos.

---

## 0.3 — Reações e agentes com confirmação (desenho §4.1, §5)

O que um app precisa logo depois de ler e escrever: reagir a Events, e deixar agentes proporem o que hoje é recusado.

Decisões já tomadas:
- **Handlers (§5):** `define_handler!` como no desenho (`on: <Tipo>.<evento>`, `as: causer | system(owner, ops)`, `do: deliver | call | op!`). Gatilho por **outbox na mesma transação** da Operation; execução assíncrona por um worker (Run), **pelo menos uma vez**, com idempotência por `(seq do Event, handler)`. `triggers` na Operation é conferido em compilação e mantido pelo `base fix`.
- **Rascunho e confirmação humana (§4.1, §12.1):** o que um agente não pode fazer (Link estrutural, atributo `access`, identidade, cargo) ele pode **propor**: um rascunho guardado na raiz com a Operation e o input propostos, validade escrita, visível a quem pode confirmar. Confirmar executa a Operation com o **humano que confirmou** como ator, com todas as regras normais ("não escalar", step-up, `role(...)` nunca para si). Recusar ou deixar vencer não faz nada. Os testes que hoje afirmam "agente recusado" passam a afirmar "agente gera rascunho; nada muda até a confirmação". Trocar essas asserções é a parada 5: vai num PR para o dono, separado do resto da 0.3.
- **Proveniência na leitura (`Tainted`, §4.1):** cada atributo guarda a origem da última escrita (`direct`, `by_agent`, `system`, `imported`), na mesma transação. O `GET` e as listas devolvem, para cada atributo com origem diferente de `direct`, a origem num campo `provenance` ao lado de `attrs`. No Rust, valores lidos de origem `by_agent` chegam como `Tainted<T>` e só viram `T` com `.trust("motivo")`, conferido em compilação.
- **Fora da 0.3:** `deliver` por canais externos (e-mail, push), que vira item de integrações; `define_agent!` completo, se ficar grande (pode ir para a 0.4).

## 0.4 — Dados pessoais (desenho §9, B3)

- `personal` em atributos de tipo, cifrado com DEK por titular; chave mestra atrás de uma trait (KMS do app), com implementação de teste em memória.
- Blind index para `unique(lookup)`/`filter(exact)` em `personal`, nunca dentro de Events.
- Shredding pela lista de apagamento assinada que já existe (M2), apagando DEKs, blind index e valores redigíveis.
- Regra G4 da leitura passa a valer: `personal` em `fields`, `filters` ou dimensões de read model não compila.
- `low_cardinality: accepted` explícito para filtro de baixa cardinalidade.

## 0.5 — Limites de uso e feed (desenho §10, §12)

- Rate limit por pessoa e por raiz, com valores escritos (R14), aplicado na camada HTTP e no executor, com resposta 429 que não revela nada além do próprio limite. A 0.2 já traz um teto só para consultas `aggregate` (L4); a 0.5 generaliza. Se o uso real mostrar listas ou escritas abusadas antes disso, este item sobe para dentro da 0.3.
- Feed por raiz/canal, filtrado na entrega pela mesma autorização das listas.
- Efêmeros (`POST /r/<raiz>/ephemeral/<tipo>`, action `<tipo>.emit`).

## Depois (ordem a decidir pelo uso)

- Importação (§6) e integrações (`call`, `route`, webhooks com fetch-back, egress por proxy, B5).
- SCIM e Shared Signals (provisionamento de identidades; exige a exceção desenhada ao `sensitive` registrada no M5a).
- Blobs.
- Exclusão definitiva de Objects, com as regras que preservem a imutabilidade do `parent` e a cadeia.
- Grant para equipe (via `member_of`).
- Cargos criados pela raiz em tempo de execução; mudar as policies da raiz depois de criada.
- Migração em lotes (para bases grandes).
- Pendências menores de DX e supply chain acumuladas nos planos.

---

## Fora do escopo do Claude Code

- O app privado do dono: nada dele entra aqui, nem como exemplo.
- Usar o aprumo no app privado é do dono. Quando o dono relatar algo que faltou lá, isso entra aqui como pendência genérica, sem detalhe do produto.
