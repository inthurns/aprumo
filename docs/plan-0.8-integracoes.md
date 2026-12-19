# aprumo — 0.8: integrações, Blobs, importação e e-mail

**Objetivo:** o app conversa com o mundo de fora com as mesmas garantias de dentro:
- `call` para provedores, com resposta conciliada;
- webhooks que viram Operations;
- arquivos (Blobs) com antivírus;
- importação em lotes;
- `deliver` por e-mail.

**Desenho:** §5.1 (`deliver`, e-mail), §5.2 (`call`), §5.3 (`payment_data`), §6 (importação), §8 (integrações), B5 (egress, upload, fetch-back), §4.1 (confirmação para agentes).

**Pré-requisito:** 0.7 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `i<N>-<nome>`.

Esta release abre egress: cada marco que fala com a rede tem teste com servidor local e proxy de egress de teste. **Nenhum teste fala com a internet.**

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Egress (B5)
- **Toda chamada para fora** (`call`, fetch-back, e-mail por API, KMS de nuvem) passa pelo `EgressClient` da base, e nenhuma outra dependência abre socket. Um lint de workspace proíbe `reqwest::Client::new` e afins fora do `EgressClient`; ele é a exceção única, sob CODEOWNERS.
- **Lista de permissão:** só global unicast segundo o registro IANA, negando também:
  - NAT64 (`64:ff9b::/96`, `64:ff9b:1::/48`);
  - `::ffff:0:0/96`;
  - 6to4 (`2002::/16`);
  - Teredo (`2001::/32`);
  - os IPs públicos listados em `egress.deny_extra` (os da própria infraestrutura).
- **Resolução e conexão:** o DNS é resolvido pela base, o IP é conferido e a conexão sai por `CONNECT ip:porta`, com TLS validado pelo hostname. Não há redirects (3xx é erro).
- **Tetos:**
  - resposta: `MAX_RESPONSE = 1 MiB`;
  - timeout: `EGRESS_TIMEOUT = 10s`.
- **Proxy:** só por `HttpConfig.egress_proxy`, nunca lido do ambiente.
- A lista de faixas é tabela versionada no código, com teste por faixa.

### D2. Integrações (§8)
- **Declaração:**
  ```rust
  define_integration! {
      stripe,
      base_url: "https://api.stripe.com",
      auth: bearer(secret: "STRIPE_KEY"),
      schema: curated(stripe),
      reverify: 30d,
  }
  ```
- **Segredos:** o segredo vem de uma trait `SecretStore` do app, nunca de atributo de Object. O nome é só a referência.
- **Conexão por raiz:** `integration.connect`, `sensitive`, com **prova de controle da conta** (o provedor devolve o id da conta, conferido por chamada autenticada) e `unique(provedor, conta)` entre todas as raízes. A mesma conta em duas raízes é recusada com 409 genérico.
- **Reverificação:** a cada `reverify`, um handler da base confere que a conta continua a mesma. Se falhar, a conexão fica `suspended`, e `call`/`route` dela são recusados.
- **Schemas curados:** a base traz os schemas de alguns provedores comuns (Stripe e Mercado Pago na primeira leva), marcando os campos **afirmados pelo provedor** (status, valor, ids). O resto chega `Tainted`. Schema de app novo marca isso por campo.
- **O principal `Integration`:** existe por conexão e só age por `route` (D4). Nunca tem `sensitive`, `forbid` da base.

### D3. `call` (§5.2)
- **Sintaxe:**
  ```rust
  call(stripe.create_payment_intent, sends: { amount: o.total, currency: "brl" },
       on_response: payment.confirmed, on_reject: payment.failed, on_unknown: reconcile)
  ```
- **Quando roda:** só no `do` de handlers (0.3) e de agentes da base (0.9), nunca dentro de uma Operation (a transação não espera a rede).
- **`sends`:** explícito e tipado contra o schema. Valor `Tainted` em `sends` exige `.trust`.
- **`idempotency_key`:** determinística (D3 da 0.3), enviada no header que o schema declara.
- **Desfechos:**
  - **`on_response`:** uma Operation chamada como `System` da integração, com os campos afirmados como confiáveis e os demais `Tainted`;
  - **`on_reject`:** igual, para 4xx;
  - **`on_unknown`:** para timeout e 5xx.
    - `reconcile`: o handler da base busca o estado pelo id e decide;
    - `manual`: grava pendência com Event, para um humano.
- **Registro:** cada `call` grava `aprumo.calls (root, id, integration, op, key, state, request_hash, response_hash)`, para conciliação e para o restore (B4: "reconciliar `call`").
- **Confirmação:** `call` disparado por agente entra na D2 da 0.4 (confirmação), exceto `processor: llm` (0.9).

### D4. Webhooks e `route` (§8)
- **Rota:** `POST /hooks/{integration}/{conexão}`.
- **O corpo é só notificação:** a base extrai o id do evento e **busca o estado** no provedor (fetch-back, B5), por allowlist do tipo de objeto + id, conferindo a conta, e só então roda a rota.
- **Declaração:**
  ```rust
  route! { stripe, "payment_intent.succeeded" -> payment.confirmed,
           target: external_id(payment_intent_id) }
  ```
  - O campo `payment_intent_id` precisa ser `owned_by(stripe)` no tipo: só a integração escreve nele, e o executor recusa escrita de outro ator.
- **Idempotência:** pelo id do evento do provedor.
- **Rate limit** por conexão.
- **Assinatura do webhook:** conferida quando o provedor tem (Stripe sim). Ela é só uma barreira a mais: a fonte da verdade é o fetch-back.

### D5. `payment_data` e Contact (§5.3)
- Atributo marcado `payment_data` (chave Pix, conta) num Contact ou Person:
  - trocar é `sensitive`;
  - fica pendente até confirmação pelo endereço antigo (link com token de uso único por POST) **ou** carência de `PAYMENT_DATA_GRACE = 48h`;
  - uma troca pendente por vez.
- **Proibido:** em importação e para agentes (sempre).

### D6. `deliver` por e-mail (§5.1)
- **Canal:** `deliver(path, channel: email)` usa a trait `Mailer` (envio por API, via `EgressClient`).
- **Payload:** filtrado pela leitura do destinatário (0.3).
- **Links nas mensagens:** o GET mostra uma página, e a ação é POST com token de uso único preso ao destinatário (B5: interação explícita).
- **Respostas por e-mail:**
  - token preso ao destinatário e à thread, com TTL de `REPLY_TTL = 30d`;
  - aceitas só com `From` igual ao endereço verificado e DKIM alinhado (pass);
  - a resposta entra como Operation do Contact, com o texto `Tainted`, de autor o Contact.
- **Endereço:** vem de atributo de Contact/Person. Se o valor tem autor diferente de quem dispara, é `Tainted` (0.3) e exige `.trust`.
- **Confirmação:** agente disparando e-mail pede confirmação (0.4, D2).

### D7. Blobs (B5)
- **Declaração:** `Blob` é um tipo de atributo, `attachment: Blob(max: 20MiB, types: [pdf, png, jpeg])`.
- **Upload:** por POST policy assinada (S3 compatível, atrás da trait `BlobStore`):
  - o cliente sobe para a quarentena;
  - a quarentena fica sem versionamento, guarda por ≤ 24h e recifra no servidor.
- **Antivírus:** em sandbox, atrás da trait `Scanner`. As assinaturas vêm em imagem assinada, com alarme de idade (`MAX_SIGNATURE_AGE = 24h`; acima disso, uploads ficam em quarentena e não liberam).
- **Liberado:** o Blob vai para o armazenamento definitivo, com o id ligado ao atributo por uma Operation do app.
- **Leitura:** URL assinada curta (`BLOB_URL_TTL = 5m`) emitida só para quem tem `read` no atributo.
- **Dado pessoal:** Blob em atributo `Personal` é cifrado com a DEK do titular, e o shredding apaga o Blob (0.6, passo 5 ampliado).
- **Implementações:** `MemoryBlobStore` e `FakeScanner` (detecta a string EICAR) para testes. Implementações reais (S3, ClamAV) são crates separados no mesmo workspace, `aprumo-s3` e `aprumo-clamav`.

### D8. Importação (§6)
- **Declaração:**
  ```rust
  define_import! { customers_csv, op: customer.create, map: { name: "Nome", email: "E-mail" },
                   batch: 200, suppress: [welcome_email] }
  ```
- **Origem:** só de Blob liberado pelo antivírus (CSV ou JSONL), como um Run:
  - lotes de 200 (teto 1000), reautorizando por lote como quem iniciou;
  - idempotência por linha (`hash(import_id, linha)`);
  - retomável;
  - relatório de linhas rejeitadas com os erros de §12 (o status de cada linha, sem revelar mais do que a Operation revelaria).
- **Proibido:** Operations `sensitive`, estruturais ou com `payment_data`. Agente não inicia importação.
- **`suppress`:** só alcança handlers `suppressible`.
- **Proveniência:** linhas importadas ficam com `origin = imported`, autor "importado de Blob" (não confiável).
  - Para usar o endereço importado em `deliver`, a importação declara `contacts: confirmed_by_importer`, e o primeiro envio a cada destinatário importado exige opt-in dele (link de confirmação).
- **Cota:** própria de escrita (bucket `import`, 50_000 linhas por pessoa por dia). `deliver` e `call` disparados contam no bucket da pessoa.

---

## Marcos

### I1 — `EgressClient`
**Entrega:**
- D1, com testes por faixa;
- lint contra clientes HTTP fora dele;
- o JWKS migra para ele (sem mudar o comportamento da 0.1).

**Testes de ataque:**
- DNS que resolve para 127.0.0.1, 10/8, 169.254.169.254, NAT64, `::ffff:127.0.0.1` e 6to4 de IP privado: recusado.
- Redirect: erro.
- Resposta de 2 MiB: cortada e erro.
- `HTTPS_PROXY` no ambiente é ignorado.

### I2 — Integrações e `call`
**Entrega:**
- D2 e D3, com servidor local imitando o Stripe.

**Testes de ataque:**
- A mesma conta em duas raízes: 409.
- Reverificação falha: `call` recusado.
- Campo não afirmado chega `Tainted`.
- Timeout segue `on_unknown`.
- Repetição do handler não duplica a cobrança (mesma chave).

### I3 — Webhooks e `route`
**Entrega:**
- D4.

**Testes de ataque:**
- Webhook forjado (corpo mentindo o status): o fetch-back manda.
- Id de outra conta: recusado.
- Escrever campo `owned_by` por outro ator: recusado.
- Evento repetido: um efeito só.

### I4 — `payment_data`
**Entrega:**
- D5, com testes da carência e da confirmação pelo endereço antigo.

### I5 — E-mail
**Entrega:**
- D6, com o `Mailer` de teste.

**Testes de ataque:**
- Resposta com DKIM falho ou `From` diferente: descartada.
- Token de outra thread: recusado.
- Link de ação por GET não executa.

### I6 — Blobs
**Entrega:**
- D7.

**Testes de ataque:**
- EICAR não libera.
- Assinaturas velhas seguram tudo.
- URL de Blob sem `read`: 404 idêntico.
- Shredding apaga o Blob pessoal.

### I7 — Importação
**Entrega:**
- D8.

**Testes de ataque:**
- Importação de Operation `sensitive`: não compila.
- Lote depois de perder o acesso no meio: recusado e relatado.
- Linha repetida: um efeito.
- `deliver` a contato importado sem opt-in: não sai.

### I8 — Revisão final e preparo da 0.8
Formato do L5, com o revisor extra de rede: prompt fixo "cada caminho para fora; SSRF; o que o provedor pode mentir; o que acontece no restore". Depois:
- versão 0.8.0;
- parada da tag.

---

## Pendências
- Schemas curados de mais provedores: sob demanda, um PR por provedor.
- Push e SMS: novos canais do `deliver`, depois da 1.0.
- Da 0.4 (RV2-26, D-0150): `deliver` por e-mail posto em marcha por agente vira confirmação pela D2 da 0.4; os testes com `deliver(email)` das RV-1/RV-8 da 0.4 (reescritos lá com a caixa) entram aqui.
- Da 0.4 (D-0172): `deliver` por e-mail para a própria pessoa delegante, posto em marcha por agente, é decisão da 0.8, sem relaxar o §4.1 ("`deliver` sempre pede confirmação" para agente externo): até o dono responder a pergunta da caixa interna, pede confirmação.

---

## Decisões da revisão (rodada 1)

- **RV-1. Crates e lint:**
  - `aprumo-s3` e `aprumo-clamav` nascem com `publish = false`, e publicá-los é "Para o dono" (bootstrap do Trusted Publishing);
  - o lint de cliente HTTP tem exceção nominal, sob CODEOWNERS, só para as implementações das traits `BlobStore` e `Kms`, que falam com infraestrutura própria (negada no `EgressClient`).
- **RV-2. Segredos por conexão:** `SecretStore` indexado por (raiz, conexão). Em `auth: bearer(secret: ...)` declara-se o **nome**, e o valor é por conexão.
- **RV-3. Conta única entre raízes:** uma tabela fora da RLS, com papel próprio, que só faz `INSERT` de `HMAC(chave da instalação, provedor ‖ conta)`, com `unique`. Não guarda a raiz nem a conta em claro.
- **RV-4. Desfechos do `call`:**
  - `on_response`, `on_reject` e `reconcile(op)` (com argumento, como no §14) rodam como o principal **`Integration` da conexão**;
  - `self` é o alvo do handler;
  - as Operations precisam ter `Integration` em `callers` e estar no `ops` do handler; senão, não compila.
- **RV-5. Webhook:**
  - **Antes de qualquer coisa:** confere a assinatura quando o provedor assina; o webhook sem assinatura válida é descartado sem fetch-back.
  - **Fetch-back:** busca **o próprio evento** no provedor (`/events/{id}`), conferindo a conta.
  - **Idempotência:** pelo id afirmado pelo provedor + a transição (objeto, estado).
  - **Ids:** regex estrita por tipo de id; o path é montado por segmento codificado.
  - **Rota:** `/r/{raiz}/hooks/{integration}/{conexão}`, com `hooks` entre os prefixos reservados.
  - **Testes:** dois eventos falsos para o mesmo objeto dão um efeito só; id `../accounts` é recusado.
- **RV-6. Blob preso:**
  - o Blob liberado fica preso a (raiz, quem subiu, id do upload) e é de uso único;
  - a POST policy tem prefixo de chave com a raiz.
  - **Teste:** anexar um Blob de outra pessoa ou de outra raiz dá 409 genérico.
- **RV-7. `payment_data`:**
  - a confirmação vai ao endereço que estava vigente há pelo menos `PAYMENT_DATA_GRACE`;
  - trocar o e-mail de um perfil com `payment_data` também tem carência e aviso ao endereço antigo.
  - **Teste:** troca de e-mail seguida de troca de Pix → a confirmação vai ao e-mail anterior.
- **RV-8. E-mail:** o destino é o e-mail **verificado** do perfil do principal (0.6 RV-2). Endereço solto em atributo comum não é destino.
- **RV-9. Importação:**
  - violação de `unique` conta no bucket `lookup`, e a linha recebe o 409 genérico;
  - importar com dono (`cedar_attr: owner` para quem importa) continua proibido pelo §6 e vira pergunta em "Para o dono";
  - a receita alternativa (importar e depois atribuir) fica no README.
- **RV-10. `processor: llm`** é declarado no `define_integration!` (campo `processor: llm`, usado na 0.9), e a conexão confere que bate.
- **RV-11. `define_route!`** substitui `route!` (padrão `define_*`), e o `catalog!` ganha `integrations:`, `routes:` e `imports:`.

## Decisões da revisão (rodada 2)

- **RV-12. Verificação de endereço:** um envio único da base, `aprumo.profile.verify`, para endereço não verificado.
  - Modelo fixo, sem nenhum campo do app.
  - Rate limit próprio (`MAX_VERIFY_PER_ADDRESS_PER_DAY = 3`).
  - O opt-in de contatos importados é exatamente esse envio.
- **RV-13. Autoridade da `Integration`:** `define_integration! { groups: [...] }`, uma lista fechada avaliada na raiz.
  - Não pode conter grupo com Operation `sensitive`, estrutural, nem `role_admin` (não compila).
  - Desfechos de `call` (`on_response`, `on_reject`, `reconcile`) só existem em handler `as: system`; em `causer`, não compila.
- **RV-14. Erros por linha na importação** contam no bucket `import`, não em `lookup` nem em `error` (substitui a RV-9 nessa parte). O `unique` violado continua com 409 genérico.
