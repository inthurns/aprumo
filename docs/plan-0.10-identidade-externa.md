# aprumo — 0.10: identidade externa e protocolos

**Objetivo:** empresas entram com o próprio provedor de identidade:
- OIDC com vários emissores;
- provisionamento por SCIM;
- sinais de revogação por Shared Signals;
- autorização consultável por AuthZEN;
- atores declarados (`define_actor!`).

**Desenho:** §8 (atores, OIDC multi-issuer, SCIM), §12.1 (identidades), §13 (protocolos). Também a pendência do plano do núcleo: "provisionamento por integração exigirá exceção desenhada ao `sensitive`, sem afrouxá-lo de forma geral".

**Pré-requisito:** 0.9 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `x<N>-<nome>`.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. `define_actor!`
```rust
define_actor! { Employee, kind: Person, auth: Strict, sessions: Single, on_behalf_of: Never }
```
- **Padrões (§8):** `Person`, `Strict`, `Single`, `on_behalf_of: Never`.
- **`Strict`:** exige `acr` mínimo declarado no `HttpConfig`.
- **`Single`:** uma sessão ativa por identidade; um token novo revoga o anterior pelo `sid`.
- **`on_behalf_of: Never | Delegated`:** só `Delegated` aceita delegação para agentes (0.4).
- **Tipos em `callers`:** os tipos declarados por `define_actor!` passam a valer em `callers` ao lado dos da base.
- **Mapeamento:** cada ator mapeia para um `kind` da base (Person, Contact), e as regras da base valem pelo `kind`.

### D2. OIDC com vários emissores
- **Configuração:** `HttpConfig.issuers` é uma lista de `{iss, jwks_url, audience, roots: Fixed(<raiz>) | ByClaim("tid"|"hd"), jit: Off | Jit{verified_domains}}`.
- **Identidade:** continua `(raiz, iss, sub)`, única.
- **`Jit`:** cria Person e identidade no primeiro login, só se:
  - o domínio ou tenant está verificado para aquela raiz (tabela `aprumo.verified_domains`, por `domain.verify` `sensitive` com prova por DNS TXT, conferida pelo `EgressClient` da 0.8 via DoH);
  - o `email_verified` é verdadeiro.
- **A Person JIT** nasce **sem cargo** (o cargo padrão de entrada é declarado: `jit_role: viewer`, que não pode conter grupo com Operation `sensitive`).
- **Sem `Jit`:** a regra da 0.1 continua (sem identidade ligada = 401).

### D3. SCIM 2.0
- **Rotas:** `/scim/v2/{raiz}/Users` e `/Groups`, autenticadas por token de Integration SCIM da raiz (criado por `scim.connect`, `sensitive`).
- **Users:**
  - `externalId = sub`, e o `hd`/`tid` é conferido contra o emissor;
  - criar Person e identidade, desativar (`active: false` revoga como `principal.revoke` da 0.4, D7), atualizar atributos não `access`.
- **Groups:** mapeiam para equipes (0.5) marcadas `scim_managed`. Só a integração muda membros de equipe `scim_managed`; humanos recebem 403 nelas.
- **A exceção ao `sensitive` (desenhada, não geral):** a Integration SCIM pode adicionar e remover membros de equipes `scim_managed` sem step-up, desde que:
  - nenhum grant de equipe `scim_managed` inclua grupo com Operation `sensitive` (conferido ao dar o grant: grant `sensitive` para equipe `scim_managed` é recusado);
  - toda mudança grave Event com a Integration como ator.
- Cargos nunca vêm de SCIM.
- Isso é a única forma de uma integração mexer em estrutura, e entra no `docs/design.md` como texto novo do §8, o que é **parada 5** (mudança de garantia).
  - Prepare o código atrás da feature `scim-membership`, desligada.
  - Deixe a pergunta em "Para o dono" com o texto proposto.

### D4. Shared Signals (SSF/CAEP)
- **Receptor:** stream por emissor configurado, com eventos `session-revoked`, `credential-change` e `account-disabled`.
- **Efeito:** revoga as sessões e tokens daquela identidade (lista de revogação por `(iss, sub, iat ≤)`, conferida em toda requisição), e grava Event.
- **Assinatura:** SET assinado conferido pelo JWKS do emissor.
- **Transmissor:** fica para depois.

### D5. AuthZEN
- **Rota:** `POST /r/{raiz}/access/v1/evaluation` (Access Evaluation API).
- **Quem chama:** só o próprio principal sobre si mesmo, ou um principal com o grupo da base `authz_query`.
- **Resposta:** só `decision: true|false`, sem razões. O resultado segue as regras de §12: "não existe" e "sem `read`" dão a mesma resposta (false).
- **Rate limit:** bucket `read`.

### D6. OpenAPI e documentação de protocolos
O OpenAPI (já gerado na 0.2) passa a incluir:
- as rotas de feed, confirmações, Blobs, SCIM e AuthZEN;
- o esquema de segurança com os emissores.

---

## Marcos

### X1 — `define_actor!`
**Entrega:** D1.

**Testes:**
- `Single` revoga a sessão anterior.
- `on_behalf_of: Never` recusa delegação.

### X2 — Multi-issuer e JIT
**Entrega:** D2.

**Testes de ataque:**
- Emissor A tentando a raiz de B: 401.
- JIT com domínio não verificado: 401.
- `email_verified` falso: 401.
- `jit_role` com `sensitive`: a partida falha.

### X3 — SCIM
**Entrega:** D3, com a feature desligada por padrão.

**Testes de ataque:**
- Token SCIM de A em B: 401.
- Humano mexendo em equipe `scim_managed`: 403.
- Grant `sensitive` para equipe `scim_managed`: recusado.
- `active: false` revoga tudo.

### X4 — Shared Signals
**Entrega:** D4.

**Testes:**
- SET forjado: descartado.
- `session-revoked` corta o token na próxima requisição.

### X5 — AuthZEN
**Entrega:** D5.

**Testes de ataque:**
- Consultar sobre outro principal sem `authz_query`: 403.
- A resposta não diferencia inexistente de sem acesso.

### X6 — Revisão final e preparo da 0.10
Formato do L5. Depois:
- versão 0.10.0;
- parada da tag.

---

## Decisões da revisão (rodada 1)

- **RV-1. Atores e compatibilidade:**
  - um app **sem** `define_actor!` mantém exatamente o comportamento da 0.9: Person com delegação permitida, sessões múltiplas e sem exigência de `acr`;
  - os padrões estritos do §8 (`Strict`, `Single`, `Never`) valem para atores **declarados**;
  - o CHANGELOG traz o antes e depois.
- **RV-2. JIT só por tenant afirmado:**
  - o JIT casa **só** por claim de tenant afirmado pelo emissor (`tid` ou `hd`), preso **por emissor** em `aprumo.verified_tenants`;
  - nunca pelo domínio do e-mail em emissor multi-tenant;
  - `ByClaim` → raiz também exige o tenant verificado.
  - `jit_role` é opcional, ausente por padrão, e não pode ter Operation `sensitive` nem `role_admin`.
  - O §12.1 ganha "salvo emissor com `Jit`" (R30).
  - **Teste:** token de outro `tid` com e-mail do domínio verificado → 401.
- **RV-3. SCIM inteiro atrás da feature `scim-membership`**, desligada.
  - A pergunta ao dono (parada 5) cobre três exceções: membros de equipe `scim_managed`, `identity.add` e desativação.
  - **Mesmo com a feature ligada:**
    - `externalId` é imutável;
    - o SCIM só alcança Persons que ele mesmo criou, nunca quem tem `role_admin`;
    - a trava do último admin vale.
  - **Testes:** PATCH de `externalId` → 400; `active:false` no único admin → 409.
  - **Rota:** `/r/{raiz}/scim/v2/...`, com `scim` entre os prefixos reservados.
- **RV-4. AuthZEN:**
  - `decision` é `false` sempre que quem pergunta não tem `reference` no recurso;
  - dar `aprumo.authz_query` segue "não escalar";
  - a consulta conta no bucket `lookup`;
  - rota em `/r/{raiz}/access/...`, com `access` reservado.

## Decisões da revisão (rodada 2)

- **RV-5. JIT relaxa o §12.1:** fica atrás da feature `oidc-jit`, desligada, com a pergunta em "Para o dono" (parada 5). Isso substitui o "R30" da RV-2.
- **RV-6. Padrões estritos também sem declaração** (substitui a RV-1):
  - os padrões do §8 valem para a Person implícita;
  - quebra com caminho de migração: o CHANGELOG mostra `define_actor! { Person, on_behalf_of: Delegated, sessions: Multi, auth: Default }`, que mantém o comportamento antigo.
- **RV-7. AuthZEN** num bucket próprio, `authz` (3_600 por pessoa por hora). Substitui o `lookup` da RV-4.
