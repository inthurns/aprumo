# aprumo — 1.0: offline, operação e estabilização

**Objetivo:**
- fechar o que falta do desenho: lote offline, migração de dados em lotes, âncora e backups operáveis;
- zerar as pendências de DX e supply chain;
- congelar a API pública com garantia de semver.

**Desenho:** §11 (offline), B1 (xmin, âncora, jobs ≤ 5 s), B3 (épocas, escrow), B4 (âncora Merkle, backups, restore), B5 (publicação).

**Pré-requisito:** 0.10 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `s<N>-<nome>`.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Lote offline (§11)
- **Rota:** `POST /r/{raiz}/batch` recebe até `MAX_BATCH_OPS = 100` Operations, cada uma com a própria `Idempotency-Key` (no create offline, o UUIDv7 gerado no cliente).
- **Execução:** em ordem, cada uma na sua transação.
- **Falha em cadeia:** um create que falhou derruba as escritas do lote que referenciam o id dele; essas voltam `{"status": 424, "depends_on": "<key>"}`.
- **Resposta:** uma lista de `{key, status, ids}`, nunca atributos (§11).
- **Tempo:** o lote inteiro tem teto de `BATCH_TIMEOUT = 30s`. O que não rodou volta `{"status": 503}` e pode ser reenviado com as mesmas chaves.
- **Agentes e importação:** não usam `/batch` (403).

### D2. Migração de dados em lotes
- **Declaração:**
  ```rust
  define_migration! { m2027_01_split_name, on: Customer, batch: 500, do: |c| { ... } }
  ```
  - Um Run como System, com `ops` declaradas como em handlers (teto exato, sem `sensitive`).
- **Execução:** lotes ≤ 5 s (B1), retomável, idempotente por (migração, id), com progresso em `aprumo.migrations_runs`.
- **Proveniência:** escrita com `origin = system` e autores preservados da fonte (0.3).
- **`base explain`** mostra o progresso.

### D3. Âncora e auditoria operáveis (B4)
- **Âncora Merkle:** binário `aprumo-anchor`, com papel e processo separados, publicando a raiz Merkle em armazenamento WORM atrás da trait `Worm`.
  - intervalo máximo `ANCHOR_INTERVAL = 5m`, com alarme de atraso;
  - inclui o ponto mais alto de `sequence` e do outbox.
- **Verificação na partida:** o executor confere a última âncora contra a cadeia. Divergência: recusa iniciar (modo `--allow-divergence` só com flag explícita e Event).
- **Restore:**
  1. reaplica a lista de apagamento (0.6);
  2. pula faixas de `sequence`;
  3. reconcilia os `call` pendentes (0.8);
  4. publica o restore na WORM.
  - O runbook vai em `docs/restore.md`, testado em CI com um restore real de um dump.

### D4. Chaves por época e escrow (B3)
- **`kek.rotate`:** nova época, só re-embrulho.
- **Destruição de época:** só com contagem zero de DEKs na época e quórum (`DESTROY_QUORUM = 2` aprovações distintas de `role_admin` com step-up).
- **Escrow Shamir:** ferramenta de linha de comando, com cerimônia documentada (`aprumo-cli escrow split|combine`). É uma ferramenta: não roda no servidor.

### D5. Banco (B1)
Alarmes expostos como métricas, com runbook:
- idade do xmin;
- leituras longas;
- slots lógicos (`catalog_xmin`);
- `max_slot_wal_keep_size`.

Mais:
- `max_prepared_transactions = 0`, conferido na partida (diferente = recusa iniciar);
- os parâmetros de log (B1) conferidos na partida.

### D6. Pendências de DX (todas as do plano do núcleo)
- Erros em cascata quando um `define_operation!` falha: o `catalog!` para no primeiro item ausente e cita a causa.
- Typo num modo sugere o modo certo (distância de edição), não o método.
- A dica do `base new` respeita o `--dir`.
- `--help` sai com 0.
- `explain` com typo lista as Operations parecidas.
- `--policies` inválido sai com 1 e mensagem.
- Os achados do `check` têm caminho relativo e linha.
- `define_*!` fora do nível de módulo passa a ser erro das macros (não só do `check`).

### D7. Pendências de supply chain
- Fixar o toolchain por `RUSTUP_TOOLCHAIN` lido do `rust-toolchain.toml` nos jobs.
- Empacotar em sandbox sem rede (`unshare -rn`).
- `deny.toml`:
  - `multiple-versions` como erro (resolver o `base64` duplicado);
  - banir `openssl-sys` e `native-tls`;
  - lista de crates com build script permitidos.
- Pinar a imagem do `cargo-deny-action` e o runner (`ubuntu-24.04`).
- Meta do `cargo vet`: auditorias importadas ou próprias para `cedar-policy`, `tokio-postgres`, `ed25519-dalek`, `rustls`, e as criptográficas da 0.6.

**Atenção:** mudanças em `.github/workflows`, `deny.toml` e `supply-chain/` que **apertam** são permitidas pelo ciclo normal. Qualquer uma que afrouxe é parada 5. A auto-aprovação no environment é configuração do GitHub (parada 3): fica em "Para o dono".

### D8. Estabilização da API
- **Inventário:** com `cargo public-api`, gerar a API pública de cada crate e fazer um snapshot em `api/` (sob CODEOWNERS).
- **Revisão de cada item:**
  - é necessário? senão vira `pub(crate)` antes da 1.0;
  - nome final?
  - `#[non_exhaustive]` em enums e structs de config;
  - erros com tipos próprios.
- **Deprecações:** tudo o que foi deprecado nas 0.x sai na 1.0, com nota de migração.
- **Semver depois da 1.0:** um job de CI com `cargo semver-checks` contra a última release falha em quebra sem versão major.
- **MSRV:** escrita no `Cargo.toml` (`rust-version`) e testada em CI.
- **Documentação:**
  - `#![deny(missing_docs)]` nos cinco crates públicos;
  - todo exemplo do README compilado por doctest;
  - guia "do zero ao primeiro app" em `docs/guia.md` (em inglês, por ser doc pública).

### D9. Revisão de segurança da 1.0
Rodada final com seis revisores independentes, prompts fixos:
1. isolamento entre raízes;
2. autorização e escalada;
3. fluxo de informação (leitura, feed, agentes);
4. criptografia e apagamento;
5. rede e integrações;
6. supply chain e release.

As regras:
- no máximo 3 rodadas;
- achado grave bloqueia a 1.0;
- achado menor vira issue de pendência no próprio `docs/plan-1.0-estabilizacao.md`.

---

## Marcos

### S1 — Lote offline
**Entrega:** D1.

**Testes de ataque:**
- O lote não contorna o rate limit (cada Operation conta).
- Resposta sem atributos.
- Chave reaproveitada com corpo diferente: erro genérico.
- 101 Operations: 400.

### S2 — Migração em lotes
**Entrega:** D2.

**Testes:**
- Retomada no meio.
- `ops` fora do teto: não compila.
- Lote > 5 s é dividido.

### S3 — Âncora, restore e chaves
**Entrega:** D3 e D4.

**Testes de ataque:**
- Cadeia adulterada: o executor não inicia.
- Restore reaplica o apagamento.
- Destruir época com DEK viva: recusado.
- Uma aprovação só: recusado.

### S4 — Banco e alarmes
**Entrega:** D5.

### S5 — DX
**Entrega:** D6, com testes de UI (trybuild) para cada mensagem.

### S6 — Supply chain
**Entrega:** D7.

### S7 — API estável
**Entrega:** D8.

### S8 — Revisão de segurança e preparo da 1.0
- D9;
- CHANGELOG da 1.0 com o guia de migração desde a 0.1;
- versão 1.0.0;
- parada da tag.

---

## Pendências
- Da 0.3 (D-0051, D-0100): tetos de desempenho em release próprios por teste, mais apertados que os 1,5 s (R22), a partir de uma linha de base do hardware do CI (job `perf`).
- Da 0.4 (RV2-30, D-0151): renomear as Operations estruturais da 0.1/0.2 (`role.give`, `role.take`, `grant.renounce`, `identity.add`, `identity.remove`, `delegation.give`, `delegation.take`) para `aprumo.*`, com caminho de migração (nomes de Event já gravados seguem lidos).

---

## Depois da 1.0 (sem plano detalhado ainda)
- Ruído opcional no aggregate (§10).
- Transmissor de Shared Signals.
- Push e SMS no `deliver`.
- KMS e BlobStore de nuvem como crates oficiais.
- Transações longas de relatório em réplica, com as garantias de RLS.
- RAR (RFC 9396) no step-up da confirmação da 0.4 (`authorization_details` com o id da confirmação), opcional; fecha o resíduo do script hostil na própria UI (RV4-7 do plano 0.4).

---

## Decisões da revisão (rodada 1)

- **RV-1. Sem `--allow-divergence`.** Âncora divergente sempre recusa a partida, e a pergunta sobre um modo de recuperação vai para o dono (parada 5).
- **RV-2. Chaves globais são do operador, não de raiz.** `kek.rotate` e a destruição de época são cerimônia de operador pela CLI (`aprumo-cli kek rotate|destroy-epoch`), com N assinaturas Ed25519 de chaves de operador configuradas (`DESTROY_QUORUM = 2`). Nenhum cargo de raiz aprova.
- **RV-3. Restore:** todo o outbox e toda chamada acima da âncora viram **conciliar**, nunca reexecutar. As chaves de idempotência perdidas ficam registradas como "desconhecidas": a mesma chave volta 409 genérico até a conciliação.
- **RV-4. Lote offline:**
  - o UUIDv7 do cliente precisa ser versão 7, dentro de ±24 h do relógio do servidor;
  - colisão com id existente devolve o 409 genérico de sempre.
- **RV-5. "Cinco crates públicos"** vira "todos os crates publicados".
  - Os crates `publish = false` da 0.8 só entram se o dono fizer o bootstrap.
  - A D8 lista os crates a partir do `Cargo.toml`, não de um número fixo.
- **RV-6. Receitas do desenho:** a suíte trybuild da 0.3 RV-14 tira os `#[ignore]` que sobrarem. A 1.0 só sai com todas as receitas do §14 compilando.
