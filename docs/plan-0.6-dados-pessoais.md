# aprumo — 0.6: dados pessoais, shredding e exclusão definitiva

**Objetivo:** guardar dados de pessoas cifrados por titular, buscáveis por igualdade sem expor o valor, e apagáveis de verdade, inclusive do histórico.

**Desenho:** §9, B1 (blind index em duas colunas), B3 (chaves), B4 (lista de apagamento, restore), §3 (`parent` imutável, AP006).

**Pré-requisito:** 0.5 publicada.

Vale o `docs/autonomia.md`. O prefixo de branch é `p<N>-<nome>`.

Esta release mexe em criptografia: **R27 vale inteira**. Nenhuma primitiva própria; usar só crates auditados já na lista do `cargo vet` ou com auditoria nova registrada.

> **Leia primeiro a seção "Decisões da revisão" no fim deste arquivo.** Quando ela diverge do texto das decisões e marcos, vale ela.

---

## Decisões já tomadas

### D1. Declaração
```rust
define_type! { Customer, attrs: {
    name: Personal<Text>(of: self),
    email: Personal<Text>(of: self, unique, lookup),
    birth_year: Personal<Int>(of: self, filter(exact), low_cardinality: accepted),
    company: Text,
}}
define_type! { Ticket, attrs: { reporter_phone: Personal<Text>(of: link(ReportedBy)) } }
```
- **`of:`** diz quem é o titular:
  - `self` serve para um tipo que é a própria pessoa: Person, Contact ou um tipo marcado `subject: true`;
  - `link(<Link estrutural>)` aponta o titular por Link.
  - Link `ref` não serve (§9).
- **Opções:**
  - `unique` e `lookup` criam blind index;
  - `filter(exact)` também exige blind index;
  - filtro de baixa cardinalidade exige `low_cardinality: accepted`. O compilador não sabe a cardinalidade, então **todo** `filter(exact)` em `Personal` exige declarar `low_cardinality: accepted` ou `low_cardinality: no`. `no` é uma afirmação do dev, listada no `base check`.
- **Proibido (não compila):**
  - `Personal` em `fields`, `filters` ou `dims` de read model (G4 da leitura continua);
  - `Personal` em `order`;
  - `Personal` em atributos `access` e `cedar_attr`.
  - Na 0.6, o read model não carrega dado pessoal. Uma tela de clientes usa o GET de cada um.

### D2. Chaves (B3)
- **Hierarquia:** a KEK fica na KMS, atrás da trait `Kms` (`wrap`, `unwrap`, `derive_index_key`, `epoch`). A chave por raiz é derivada (HKDF-SHA256, info `aprumo/root-key/v1 ‖ raiz ‖ epoch`) e vive só em memória. A DEK é por titular.
- **Implementações:**
  - `MemoryKms`, só para testes, atrás da feature `test-kms`. Não compila em `--release` sem a feature explícita `insecure-kms`;
  - `AwsKms` e `GcpKms` ficam para quando o dono pedir (fora do repositório público inicial; parada 2 se exigir credencial).
- **DEK por titular:**
  - 32 bytes aleatórios (`OsRng`), embrulhados pela chave da raiz;
  - guardados na tabela `aprumo.deks (root, subject, generation, wrapped, created_at, destroyed_at)`.
  - B3 diz "fora do Postgres". Decisão desta release: **Postgres separado ou schema com papel próprio**, atrás da trait `DekStore`. A implementação padrão usa um schema `aprumo_keys` com papel `aprumo_keys` (NOLOGIN, sem RLS bypass), que o papel do app só alcança por funções `SECURITY DEFINER` revisadas sob CODEOWNERS.
    - B1 proíbe `SECURITY DEFINER` em geral. Esta é a **única** exceção, e por isso é **parada 5**: escreva o desenho alternativo (um processo à parte que fala com outro banco) e as duas opções em "Para o dono".
    - Até a resposta, implemente com a trait e um `DekStore` em processo separado de teste (`MemoryDekStore`). O schema `aprumo_keys` só entra se o dono aceitar.
- **Cifra:** XChaCha20-Poly1305 com AAD = `aprumo/personal/v1 ‖ raiz ‖ tipo ‖ id ‖ atributo ‖ generation`. Valor cifrado em `objects.attrs` como `{"$p": "<base64>", "g": <generation>}`.
- **Higiene:** `zeroize` em DEKs e chave da raiz; `memsec` ou `region` para `mlock` e `MADV_DONTDUMP` quando disponível, com teste de que a chamada acontece. O resíduo em buffers de rede e JSON fica documentado (B3).
- **Cache de DEK:**
  - teto `MAX_DEK_CACHE = 10_000` entradas, TTL 60 s, chave com o epoch;
  - KMS fora do ar = 503 com `Retry-After`.

### D3. Blind index (B1)
- `HMAC-SHA256(chave de índice derivada por (raiz, tipo, atributo, epoch), valor normalizado)`, truncado a 16 bytes.
- **Normalização declarada no atributo:**
  - `lookup(normalize: email)` (minúsculas, trim, NFC);
  - `normalize: digits` (só dígitos, para CPF e telefone);
  - padrão: NFC + trim.
- **Onde fica:** a tabela `aprumo.blind_index (root, type, attr, epoch, digest, object_id)`, com `unique (root, type, attr, epoch, digest)` quando o atributo é `unique`.
- **Nunca dentro de Events**, nem no outbox, nem em logs.
- **Duas colunas na transição de época:** é exatamente o B1:
  - trigger exige a coluna nova em todo UPDATE durante a transição;
  - backfill por Run em lotes ≤ 5 s, condicionado à versão do cifrado;
  - uma transição por vez;
  - corte só depois do backfill verificado (contagem igual nas duas épocas).
- **Busca:**
  - `lookup` vira o filtro `?email=` na rota de GET por chave: `GET /r/{raiz}/o/customer/by/email?value=...`, que devolve o Object se quem chama tem `read`, e 404 idêntico se não tem ou não existe;
  - toda busca por blind index conta no rate limit de busca (0.7) e grava auditoria (Event `aprumo.lookup`, sem o valor).
- **`unique` violado:** 409 genérico. Também entra no rate limit e na auditoria (§7).

### D4. Eventos e a tabela redigível
- **Nos Events:** valores `Personal` nunca aparecem em claro. O Event guarda só o compromisso com sal (como os outros valores redigíveis, M2), e o cifrado vai para a tabela redigível com a mesma DEK.
- **Leitura do histórico:** decifra com a geração registrada.

### D5. Shredding
- **`subject.shred`:** `sensitive`, `role_admin`, step-up; também `System` por política de retenção.
- **Ordem:**
  1. grava a entrada na **lista de apagamento assinada** (já existe), **antes** de qualquer outra coisa;
  2. destrói todas as gerações de DEK do titular (`destroyed_at`, apagando o `wrapped`);
  3. apaga as linhas de blind index do titular;
  4. apaga os valores e sais redigíveis dos Events que contêm dado do titular;
  5. apaga as linhas pendentes do outbox que o citam, e as mensagens da caixa interna (0.3) cujo payload tinha dado dele;
  6. emite `subject.shredded` no feed (0.7) e no outbox, para os handlers e provedores (0.8) avisarem os terceiros.
- Cada passo depois do 1 é idempotente e retomável por Run, em lotes ≤ 5 s.
- **Depois:**
  - ler atributo cifrado de DEK destruída devolve o atributo como `null` com `provenance.origin = "shredded"`;
  - a cadeia de hash continua válida (os compromissos ficam).
- **`retain(legal: 5y)`** no atributo adia o shredding daquele atributo até o fim do prazo, contado do último Event que o escreveu. O titular fica "em retenção", com a data visível no `base explain`. A retenção máxima é `MAX_RETAIN = 10y`.
- **Restore (B4):** a lista assinada é reaplicada antes de qualquer restore. Teste com restore simulado (dump e restore de um banco de teste) mostrando que o titular continua apagado.

### D6. `rekey(subject)`
Operação do sistema para vazamento:
- cria uma geração nova de DEK;
- recifra o estado atual e o histórico redigível em lotes;
- destrói a geração antiga só depois de tudo recifrado.

O dado fica ilegível no meio, e a leitura tenta as duas gerações.

### D7. Reapontar o titular
- Mudar o Link de `of: link(L)` recifra o atributo com a DEK do novo titular e grava um Event.
- O histórico anterior continua do titular antigo (documentado, §9): shredding do antigo apaga o histórico, e o do novo não.

### D8. Exclusão definitiva de Object
- **`object.erase`:** `sensitive`, step-up, grupo declarado `erase` no `define_type!` (sem o grupo, o tipo não tem exclusão).
- **Regras:**
  - só sem filhos (`children` vazio). Para apagar uma árvore, o app apaga das folhas para cima, uma Operation por Object, com teto `MAX_ERASE_PER_HOUR` no rate limit;
  - remove os Links que saem dele e chegam nele (estruturais seguem "não escalar" de quem apaga, como se removesse cada um);
  - faz shredding dos atributos `Personal` dele (se ele é titular, o shredding do titular inteiro);
  - o id **nunca** é reutilizado (tabela `aprumo.erased (root, id)`), e o AP006 continua recusando `DELETE` direto: a exclusão passa por função da base que grava o tombstone primeiro;
  - os Events ficam: a cadeia não muda, e os valores redigíveis dele são apagados.
- **Depois:** GET responde 404 idêntico ao de inexistente.

---

## Marcos

### P1 — Trait `Kms`, DEKs e cifra
**Entrega:**
- D1 (sem índice) e D2;
- "Para o dono" com a decisão do `DekStore`.

**Testes de ataque:**
- Cifrado de A não decifra com AAD de B (troca de raiz, de id ou de atributo).
- `MemoryKms` em build release sem a feature: não compila.
- Dado pessoal em `fields` de read model: não compila.
- Valor pessoal nunca aparece no Event em claro (varredura da tabela de Events no teste).
- `DbError` e logs sem valor (teste com `log_parameter_max_length` e captura de log).

### P2 — Blind index e busca
**Entrega:**
- D3.

**Testes de ataque:**
- `unique` violado: 409 genérico e contado.
- A busca sem `read` e a busca de inexistente são idênticas.
- Nenhum digest no Event nem no outbox.
- Transição de época com UPDATE concorrente: a trigger exige a coluna nova.
- O corte antes do backfill completo é recusado.

### P3 — Shredding e `retain`
**Entrega:**
- D4 e D5.

**Testes de ataque:**
- Depois do shredding, nenhum byte do valor sobra em nenhuma tabela (varredura binária do banco de teste pelo valor e pelo digest).
- Restore simulado reaplica a lista.
- Shredding interrompido no passo 3 retoma e termina.
- `retain` adia, e o fim do prazo libera.
- Sem step-up: 401.

### P4 — `rekey` e reapontar
**Entrega:**
- D6 e D7, com testes de leitura durante a recifração.

### P5 — Exclusão definitiva
**Entrega:**
- D8.

**Testes de ataque:**
- Apagar com filhos: 409.
- Id apagado não volta a ser criado (insert com o mesmo id é recusado).
- GET depois: 404 idêntico.
- Quem apaga sem poder remover um grant que chega no Object: 403.

### P6 — Revisão final e preparo da 0.6
Formato do L5, com um **revisor extra de criptografia**: o terceiro foco, com prompt fixo "cada uso de chave, nonce, AAD e derivação; o que acontece se a KMS cair no meio; o que sobra depois do shredding". Depois:
- versão 0.6.0;
- parada da tag.

---

## Pendências
- KMS de nuvem real: quando o dono pedir.
- Ruído opcional no aggregate (§10): fica no "Depois" do roadmap.
- Exportação de dados do titular (direito de acesso): 0.7, como Operation `export`.
- Da 0.3 (D-0100): agenda de handler que saiu do catálogo fica parada em `schedules` (o app não tem `DELETE`); varrê-la pelo papel de shredding ou de manutenção.
- Da 0.4 (RV2-7, D-0136): `aprumo.confirmations.input` guarda dado de titular (o input da Operation proposta): entra no `SHRED_INVENTORY` e no teste de varredura. Até lá, a retenção é `CONFIRMATION_RETENTION` (30 d).
- Da 0.4 (RV4-8, RV4-10, RV4-12; D-0169, D-0171): apagar dado de titular de uma confirmação é apagar a linha inteira de `aprumo.confirmations` (o AP012 não deixa editar `input`; vistas e step-ups saem em cascata), pelo papel de limpeza (`confirmation_views` guarda só confirmação, pessoa, `display_hash` e os instantes, nenhum `sub`); o erro de `agents: confirm` com `reveals`/`unique` sobre `personal` se estende aos atributos `personal` de tipo.
- Da 0.4 (revisão do C2a1, D-0224): o AP012 só deixa o shredder apagar uma confirmação 30 dias depois da criação (`aprumo.confirmation_retained_since()`), e o `input` guarda dado de titular; isso atrasa o apagamento pedido pelo titular em até 30 dias. A 0.6 precisa de caminho próprio (por exemplo, apagar o `input` sem esperar a retenção, deixando o resto da linha), decidido aqui, com os dois revisores; o AP012 não afrouxa antes disso.

---

## Decisões da revisão (rodada 1)

- **RV-1. Sintaxe do desenho** (§3.1/§9), não a do D1:
  - `email: Text personal(of: actor) unique(lookup) normalize(email)`;
  - `phone: Text personal(of: link ReportedBy)`;
  - `retain(legal, 5y)`;
  - `filter(exact) low_cardinality(accepted)` (ou `low_cardinality(no)`).
  
  `normalize(...)` entra no desenho como complemento (R30). Some `of: self` e `subject: true`.
- **RV-2. O titular é sempre um principal** (Person ou Contact):
  - `of: actor` é quem chama no create;
  - `of: link L` é o principal no `to` de um Link estrutural.
  
  **Perfil:** o app declara `define_profile! { Contact, attrs: { email: Text personal(of: owner) normalize(email) verified } }`, que gera **um** Object de perfil por principal, ligado por `aprumo.ProfileOf` (estrutural, da base).
  - O `deliver` por e-mail (0.8) e o `payment_data` (0.8) leem o perfil.
  - O e-mail só é destino depois de `verified` (link de confirmação).
- **RV-3. Chaves:**
  - a chave por raiz são 32 bytes aleatórios por época, embrulhados pela KMS e guardados no `DekStore`;
  - o HKDF só deriva subchaves (índice);
  - o cache de DEK tem TTL de 5 s e chave com o **epoch do titular**, que o shredding e o `rekey` incrementam na transação (lido no início de cada uso).
- **RV-4. Produção:**
  - `MemoryDekStore` fica atrás da feature de teste, como o `MemoryKms`;
  - o executor **recusa iniciar** se houver atributo `personal` e nenhum `Kms` e `DekStore` fora de teste;
  - o README marca `personal` como **experimental** até o dono decidir o `DekStore` (parada 5 já prevista), com um guia para implementar as traits.
- **RV-5. Busca sem valor na URL:** `POST /r/{raiz}/lookup/{tipo}/{attr}`, com `{"value": "..."}` no corpo, somente leitura.
  - `lookup` entra nos prefixos reservados.
  - Os dois caminhos (existe sem `read` e não existe) fazem o mesmo trabalho (decifrar um valor fictício), e o tempo é medido em teste (R7).
- **RV-6. Limites antes da 0.7:** `lookup`, `unique` violado e `erase` usam contadores com constantes nomeadas no mecanismo do aggregate da 0.2, contados numa **transação curta separada** (para o rollback não apagar o contador). A 0.7 os migra.
- **RV-7. Shredding:**
  - **Inventário fechado** de onde há dado de titular, numa lista no código (`SHRED_INVENTORY`), conferida por teste de varredura binária em **todos**:
    - Objects;
    - tabela redigível;
    - blind index;
    - outbox;
    - `confirmations.input` (0.4);
    - `aprumo.Draft` (0.9);
    - exportações (0.7);
    - Blobs pessoais, de importação e de quarentena (0.8);
    - `dimension_changes` (0.2).
  - Cada release que cria um lugar novo o acrescenta ao inventário e ao teste.
  - O passo 6 da D5 na 0.6 é só Event e outbox; o feed vem na 0.7.
- **RV-8. Retenção:**
  - antes de destruir as DEKs, os atributos `retain` são recifrados com uma **DEK de retenção** separada (por titular e prazo);
  - o prazo é fixado no pedido de shredding;
  - escrita posterior nesses atributos é recusada.
  - **Teste:** os outros atributos ficam ilegíveis.
- **RV-9. Sem shredding automático:** vencida a retenção, o titular fica "liberado para shredding" (Event), e o shredding continua exigindo humano com step-up (`sensitive` em `system` é proibido, §4). O shred automático é pergunta para o dono (parada 5).
- **RV-10. Exclusão sem `SECURITY DEFINER`:**
  - papel `aprumo_eraser` (NOLOGIN), como o de shredding, com `DELETE` concedido;
  - uma trigger só deixa apagar se o tombstone em `aprumo.erased` já estiver na mesma transação.
  - **Sintaxe:** `permissions: { erase: <grupo> }`.
  - O README traz a receita de **arquivamento** (`state` + `forbid`) como o jeito padrão de "apagar" do dia a dia.
  - Apagar uma subárvore: um Run com **uma** confirmação `sensitive`, cada folha reautorizada.
- **RV-11. Personal em read model:** `personal` passa a ser aceito em `fields` de read model `scope: read|owner`.
  - Decifrado por linha na entrega, **depois** do `read` da linha, sem nada guardado no read model.
  - `max_page` ≤ 50 nesses read models (custo cripto, B3).
  - Continua proibido em `filters`, `dims`, `order` e `aggregate`.
  - Isso atualiza a G4 da leitura.

## Decisões da revisão (rodada 2)

- **RV-12. `personal` sem `of`** em tipo que não é principal significa `of: actor` (quem escreveu no create). O mesmo vale para:
  - campo personalizado (§3.3);
  - input `personal`.
  
  No `define_profile!`, o titular é o principal do perfil, sem `of`. Atualizar §3.1 e §3.3 (R30).
- **RV-13. Retirado o "Run de subárvore com uma confirmação"** (contradiz a RV-9). Exclusão é uma Operation por folha, cada uma com step-up. O Run de subárvore fica pendência.
