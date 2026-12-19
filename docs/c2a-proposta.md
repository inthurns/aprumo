# aprumo — C2a: proposta de formato persistido e API pública (passo 3)

**O que é:** o passo 3 ("Dúvidas antes de codar") do marco C2a de `docs/plan-0.4-confirmacao.md`. Fixa, antes do código, tudo o que o C2a grava no banco e expõe na API pública, para os **dois revisores** do procedimento "Dúvida nova" (`docs/regras-de-decisao.md`) conferirem contra o desenho. Só docs: nenhum código, nenhuma mudança no `docs/design.md` (o desenho muda no PR de cada parte, R30).

**Base:** branch `c2a-confirmacao`, empilhado sobre `c1-delegacao` (8009d2b). Nada daqui entra na `main` antes da tag `v0.3.0` (parada 1).

**Precedência usada:** desenho → decisões do dono → plano 0.4 (RV4 > RV3 > RV2) → regras de decisão. Cada escolha que o plano deixou aberta tem uma decisão em `docs/decisoes.md` (**D-0176 a D-0194**), todas marcadas "conferir com os dois revisores". A rodada 1 dos dois revisores (segurança S, correção e DX U) foi aplicada nas **D-0195 a D-0209**, e a rodada 2 nas **D-0210 a D-0217**; cada decisão revista ganhou a linha "Revista pela D-...".

**Paradas:** nenhuma. Nenhuma escolha abaixo relaxa garantia do desenho. As leituras de trechos contraditórios do plano estão na seção 0 e cada uma ficou com a opção mais restritiva. O bloqueador da rodada 1 (S-B1: o valor `via = "confirmation"` deixaria de aplicar um `forbid` da raiz escrito com `via == "direct"`) foi resolvido sem relaxar nada: o valor não existe mais (L8, D-0195).

---

## 0. Leituras do plano (contradições e lacunas resolvidas)

| # | Trecho | Problema | Leitura escolhida | Decisão |
|---|---|---|---|---|
| L1 | RV4-8: "o gatilho recusa DELETE de linha `pending`" | A confirmação síncrona vencida **nunca** sai de `pending` (D3: expiração calculada na consulta, sem estado). Lida ao pé da letra, nunca seria apagada: cresce sem teto e guarda dado de titular para sempre. | "Pendente", na limpeza, é a **viva**: `state = 'pending' AND expires_at > now()`, a mesma definição que a D3 usa para os tetos. O gatilho recusa as duas condições literalmente (viva, ou mais nova que `CONFIRMATION_RETENTION`); como `CONFIRMATION_RETENTION` (30 d) > `CONFIRM_TTL` (24 h), toda linha apagável já venceu há 29 dias. | D-0180 |
| L2 | RV3-13 ("`confirmation_views` só aceita INSERT") × RV4-7 (`last_shown_at`) | `last_shown_at` muda a cada vista. | RV4 vence: a vista aceita INSERT e UPDATE **só** de `last_shown_at`, monotônico e escrito pelo banco; o resto é imutável. | D-0181 |
| L3 | RV4-8: "vistas e step-ups em cascata" | `confirmation_step_ups` é por pessoa (RV3-9: "cada `(principal, auth_time)` confirma uma só"), não por confirmação: não há de onde cascatear. | Cascata só nas vistas (FK para a confirmação). Step-ups: uma linha por pessoa, limitada pelo número de pessoas, nunca apagada (pessoas não são apagadas, AP006). | D-0181 |
| L4 | C2a, teste "`propose` de Operation que escreve `access` liberando `sensitive` ... passa à confirmação" (RV3-7) × D6 (agente escrevendo `access` só atrás de `confirm-access`, C4, parada 5) | No C2a a feature não existe. Aceitar a proposta de `access` sem a feature implementaria uma mudança de decisão do dono sem a trava. | No C2a, `agents: confirm` com `writes_access` (dela ou de aninhada) **não compila** (é o estado "feature desligada" da D6); a recusa em execução continua como segunda barreira. O teste da RV3-7 muda para o C4, com a feature ligada (contradição D6 × C2a registrada; o plano já traz o teste na lista do C4, D-0209). `agents: allow` com `writes_access` segue compilando até o C4, como o plano diz (recusado em execução). | D-0190 |
| L5 | `display_hash` como coluna de `aprumo.confirmations` (D3) | O hash depende de quem vê (RV4-10: `sub` de terceiros só com `role_admin`), então não existe um único antes da confirmação. | O hash vive em `confirmation_views` (por pessoa e conteúdo). A coluna da confirmação guarda o hash **confirmado**, gravado no confirm (nula antes). | D-0179 |
| L6 | "`allocate` na proposta não gasta número" (C2a, RV3-10) | `allocate`/`sequence` ainda não existem no código (nada em `aprumo`, `aprumo-macros` nem `aprumo-postgres`). | O teste vira pendência do marco que trouxer `sequence(...)`, com a mesma regra e a exigência de que `allocate` seja transacional, numa linha de tabela e nunca num `SEQUENCE` do Postgres (que não volta no `ROLLBACK`; D-0209): a proposta roda numa transação desfeita, então a numeração volta junto, e o número faz parte dos efeitos comparados no confirm. | D-0194 |
| L7 | C2b: "vistas com primeira e última; linha inicial de `confirmation_step_ups`; `shown_at` em `ConfirmationView`" × D3: "Confirmar: só pessoa, com step-up preso a esta confirmação" (C2a) | Se o C2a entregar o `confirm` da biblioteca sem a amarra, haveria um intervalo (C2a → C2b) em que qualquer step-up recente confirma qualquer coisa. | A amarra é lógica do executor (compara `Caller.step_up_at` com as vistas), então entra já no C2a (mais restritiva, R1). O C2b acrescenta só o que é HTTP (lista de clientes de UI, `client_claim`, rotas, README). | D-0192 |
| L8 | D1: "Operation em `agents: allow \| confirm`" × §7 "Base como `forbid`: agentes fora de `agents: allow`" | Com o `forbid` da base inteiro, a proposta e a reexecução do agente seriam negadas pelo próprio Cedar. A primeira versão (um valor novo `via = "confirmation"`) quebrava toda policy da raiz escrita com `when { context.via == "direct" }`, que deixaria de valer na chamada confirmada (S-B1). | A isenção é **da base, por entrada**, e a raiz não a vê: o `Authorizer` compila **dois** conjuntos de policies da base e o executor escolhe um pela entrada tipada (`authz::Entry`): `Direct` e `Handler` usam o de hoje (`base:agents` nega agentes fora de `agents: allow`); `Proposal` e `Confirmed` usam o da confirmação (`base:agents` nega só `agents: never`). O resto da base e **todas** as policies da raiz são as mesmas nos dois. A chamada confirmada segue com `context.via == "direct"`; o que a distingue para a raiz é só `context has confirmed_by`. Os dois textos aparecem no snapshot das policies da base. | D-0195, D-0196 (revisam D-0189) |
| L9 | D4 e RV4-10: "`iss` e rótulo do app" na vista, entregue e testado no C2a | O rótulo vem da configuração dos emissores (`HttpSettings`, `aprumo-axum`), que a biblioteca não lê (R18). | O rótulo é **função pura do `iss`**, e o `iss` já está no corpo que entra no `display_hash`: acrescentá-lo na camada HTTP não muda o que foi confirmado. A biblioteca entrega `iss` e `sub`; o rótulo, sua entrega e seu teste vão para o C2b (plano ajustado). Resíduo (Known limits do C2b, D-0217): trocar o rótulo na configuração entre o GET e o confirm não muda o `display_hash`, então quem confirma pode ter visto um rótulo que já não é o atual. | D-0203 |
| L10 | RV3-10 e desenho §3.1 ("violação de `unique` em `personal` também entra no rate limit e na auditoria") × código | A auditoria e o rate limit de `unique` sobre `personal` não existem no código: o `personal` de tipo (com `unique` e blind index) chega na 0.6. Não há o que gravar depois do `ROLLBACK` na 0.4. | Na 0.4 a barreira é a recusa de compilação (a)–(e) de 3.5, que fecha todo caminho de um campo `personal` do input até `unique`. A regra "a auditoria e o rate limit são gravados depois do `ROLLBACK` da proposta, numa transação própria" fica escrita e vai, com o teste "a auditoria sobrevive ao `ROLLBACK`", para as pendências da 0.6. | D-0215 (revisa D-0197) |

---

## 1. Migração 0018

**Arquivo:** `crates/aprumo-postgres/migrations/0018_confirmations.sql`. Entra em `MIGRATIONS` (18 itens).

### 1.1 Como respeita a D-0107

Nenhum comando da 0018 lê uma tabela que uma base anterior (0.2 ou 0.3) já tem, dentro da transação das migrações:

- `ALTER TABLE aprumo.objects ADD COLUMN version bigint` e `ALTER TABLE aprumo.idempotency ADD COLUMN confirmation uuid`: sem `DEFAULT`, sem reescrita nem varredura (só catálogo).
- O único `CHECK` em tabela antiga (`objects_version_check`) entra `NOT VALID` e vai para `LATE_CHECKS` (validado por `migrate()` depois do commit, `VALIDATE CONSTRAINT`).
- `CREATE TRIGGER` em `objects` e `links` não varre a tabela.
- Índices só nas tabelas novas (vazias). Nenhum índice novo em tabela antiga, então `CONCURRENT_INDEXES` não muda.
- As FKs das tabelas novas **para** `objects`, `events` e `roots` validam só a tabela nova (vazia); a referenciada leva uma trava curta, sem varredura.
- Sem backfill: Object anterior à 0.4 fica com `version` nula até a primeira escrita (RV2-5).

O teste `no_migration_after_0_2_scans_a_table_of_0_2` passa a ler também a 0018, e a lista de tabelas "anteriores" ganha as da 0.3 (`outbox`, `work_index`, `schedules`). Nome mantido (renomear teste é mexer em teste de garantia); a doc do teste diz "tabela de base anterior".

### 1.2 SQL completo

```sql
-- Confirmação humana síncrona (plano 0.4, C2a; D-0176 a D-0209). Migração
-- nova (R10): nenhuma anterior muda.
--
-- Nenhum comando lê uma tabela de base anterior dentro desta transação
-- (D-0107): as colunas novas em objects e idempotency entram sem DEFAULT
-- (só catálogo); o CHECK de objects.version entra NOT VALID e é validado
-- por migrate() depois do commit (LATE_CHECKS); gatilhos não varrem; os
-- índices são todos de tabelas novas. Sem backfill.

-- 1. objects.version (RV2-5, RV3-5, RV4-14; D-0177).
--
-- Conta as escritas de um Object desde a 0.4: nula na criação e em todo
-- Object de antes da 0.4, +1 a cada UPDATE. Quem escreve nunca escolhe o
-- valor: o gatilho o reescreve. Objects da base (`aprumo.*`: Principal,
-- Role, Message) nunca mudam de versão. Criar, remover ou mudar as pontas
-- de um Link do app incrementa a ponta `from` (nunca a `to`); Links da
-- base (`aprumo.*`) não incrementam nada.
ALTER TABLE aprumo.objects ADD COLUMN version bigint;
ALTER TABLE aprumo.objects ADD CONSTRAINT objects_version_check
    CHECK (version IS NULL OR version >= 1) NOT VALID;

CREATE FUNCTION aprumo.object_version() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        NEW.version := NULL;
        RETURN NEW;
    END IF;
    IF starts_with(OLD.type, 'aprumo.') OR starts_with(NEW.type, 'aprumo.') THEN
        NEW.version := OLD.version;
        RETURN NEW;
    END IF;
    NEW.version := coalesce(OLD.version, 0) + 1;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.object_version() OWNER TO aprumo_owner;

CREATE TRIGGER object_version BEFORE INSERT OR UPDATE ON aprumo.objects
    FOR EACH ROW EXECUTE FUNCTION aprumo.object_version();

CREATE FUNCTION aprumo.link_bumps_from() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP <> 'INSERT' AND NOT starts_with(OLD.type, 'aprumo.') THEN
        UPDATE aprumo.objects SET version = version
         WHERE root = OLD.root AND id = OLD.from_id AND NOT starts_with(type, 'aprumo.');
    END IF;
    IF TG_OP <> 'DELETE' AND NOT starts_with(NEW.type, 'aprumo.')
       AND (TG_OP = 'INSERT' OR NEW.from_id IS DISTINCT FROM OLD.from_id
            OR NEW.root IS DISTINCT FROM OLD.root) THEN
        UPDATE aprumo.objects SET version = version
         WHERE root = NEW.root AND id = NEW.from_id AND NOT starts_with(type, 'aprumo.');
    END IF;
    RETURN NULL;
END $$;
ALTER FUNCTION aprumo.link_bumps_from() OWNER TO aprumo_owner;

CREATE TRIGGER link_bumps_from AFTER INSERT OR DELETE OR UPDATE OF type, from_id, to_id
    ON aprumo.links FOR EACH ROW EXECUTE FUNCTION aprumo.link_bumps_from();

-- 2. aprumo.confirmations (D3, RV2-7, RV3-2, RV3-13, RV4-8; D-0179).
--
-- Uma linha por confirmação. O que ela pede (op, input, versões, efeitos,
-- quem) nunca muda; o estado só sai de `pending` uma vez (AP012). O input
-- guarda dado de titular: entra no SHRED_INVENTORY da 0.6 (apagar = apagar
-- a linha inteira).
CREATE TABLE aprumo.confirmations (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    id uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('sync', 'worker')),
    -- A linha do outbox que espera (só `worker`; sem FK: a retenção do
    -- outbox não pode esperar pela da confirmação).
    outbox uuid,
    -- A Operation (sync) ou o handler (worker, conteúdo fixado no C2c).
    op text NOT NULL CHECK (length(op) BETWEEN 1 AND 255),
    self_ref uuid,
    -- O input canônico (forma do fio, todo campo declarado; D-0185).
    input jsonb NOT NULL CHECK (jsonb_typeof(input) = 'object'),
    op_hash bytea NOT NULL CHECK (octet_length(op_hash) = 32),
    -- {"<uuid>": "<versão>" | null}: Objects escritos ou ligados (D-0185).
    target_versions jsonb NOT NULL CHECK (jsonb_typeof(target_versions) = 'object'),
    -- O mesmo, para todo outro Object que a computação travou.
    read_versions jsonb NOT NULL CHECK (jsonb_typeof(read_versions) = 'object'),
    -- Destinatários pedidos (só `worker`, C2c).
    recipients jsonb CHECK (recipients IS NULL OR jsonb_typeof(recipients) = 'array'),
    -- O conjunto inteiro de efeitos resolvidos (formato v1, D-0185).
    effects jsonb NOT NULL CHECK (jsonb_typeof(effects) = 'object' AND effects ->> 'v' = '1'),
    agent uuid NOT NULL,
    behalf_kind text NOT NULL CHECK (behalf_kind IN ('person', 'role')),
    behalf uuid NOT NULL,
    -- O id do Link `aprumo.Delegation` (sem FK: removido na revogação,
    -- a confirmação continua presa ao id e não ressuscita).
    delegation uuid,
    -- O cargo cujos membros confirmam (agente por cargo; handler `system`).
    owner_role uuid,
    -- Retrato reduzido (só `worker`, formato v2 do C2c).
    authority_snapshot jsonb CHECK (authority_snapshot IS NULL
                                    OR (jsonb_typeof(authority_snapshot) = 'object'
                                        AND authority_snapshot ? 'v')),
    -- O `display_hash` confirmado (o mostrado a quem confirmou).
    display_hash bytea CHECK (display_hash IS NULL OR octet_length(display_hash) = 32),
    state text NOT NULL CHECK (state IN ('pending', 'confirmed', 'rejected',
                                         'cancelled', 'expired', 'failed')),
    confirmed_by uuid,
    confirmed_at timestamptz,
    rejected_by uuid,
    -- O Event que fechou: o da Operation (sync) ou o `.confirmed` (worker).
    event bigint,
    -- Código do motivo de `cancelled`, `expired` ou `failed` (nunca valor).
    reason text CHECK (reason IS NULL OR length(reason) BETWEEN 1 AND 64),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    closed_at timestamptz,
    PRIMARY KEY (root, id),
    FOREIGN KEY (root, self_ref) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, agent) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, behalf) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, owner_role) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, confirmed_by) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, rejected_by) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, event) REFERENCES aprumo.events (root, seq),
    -- CONFIRM_TTL (o mesmo valor da constante; teste confere).
    CHECK (expires_at = created_at + interval '24 hours'),
    CHECK ((kind = 'worker') = (outbox IS NOT NULL)),
    CHECK (kind = 'worker' OR (recipients IS NULL AND authority_snapshot IS NULL)),
    CHECK (kind = 'worker' OR (behalf_kind = 'person') = (owner_role IS NULL)),
    -- Agente por cargo (sync): quem confirma são os membros do próprio cargo
    -- representado; os tetos contam pelo id do cargo (D-0198).
    CHECK (kind = 'worker' OR behalf_kind = 'person' OR owner_role = behalf),
    CHECK ((behalf_kind = 'person') = (delegation IS NOT NULL)),
    CHECK (state <> 'expired' OR kind = 'worker'),
    CHECK ((state = 'pending') = (closed_at IS NULL)),
    CHECK ((state = 'confirmed') = (confirmed_by IS NOT NULL)),
    CHECK ((state = 'confirmed') = (confirmed_at IS NOT NULL)),
    CHECK ((state = 'confirmed') = (display_hash IS NOT NULL)),
    CHECK ((state = 'confirmed') = (event IS NOT NULL)),
    CHECK ((state = 'rejected') = (rejected_by IS NOT NULL)),
    CHECK ((state IN ('cancelled', 'expired', 'failed')) = (reason IS NOT NULL))
);
-- Tetos de pendentes vivas (contam só `pending AND expires_at > now()`).
CREATE INDEX confirmations_live_agent ON aprumo.confirmations (root, agent, expires_at)
    WHERE state = 'pending';
CREATE INDEX confirmations_live_behalf ON aprumo.confirmations (root, behalf, expires_at)
    WHERE state = 'pending';
CREATE INDEX confirmations_live_role ON aprumo.confirmations (root, owner_role, expires_at)
    WHERE state = 'pending' AND owner_role IS NOT NULL;
-- Cancelamento ao remover ou mudar uma delegação.
CREATE INDEX confirmations_delegation ON aprumo.confirmations (root, delegation)
    WHERE state = 'pending' AND delegation IS NOT NULL;
-- Retenção (CONFIRMATION_RETENTION).
CREATE INDEX confirmations_created ON aprumo.confirmations (root, created_at);

-- 3. aprumo.confirmation_views (RV2-3, RV3-9, RV4-7; D-0181).
--
-- A primeira vista (`shown_at`, piso do `auth_time`) e a última
-- (`last_shown_at`) de cada pessoa por conteúdo mostrado. Os dois tempos
-- são do banco. Some só junto com a confirmação (cascata).
CREATE TABLE aprumo.confirmation_views (
    root uuid NOT NULL,
    confirmation uuid NOT NULL,
    person uuid NOT NULL,
    display_hash bytea NOT NULL CHECK (octet_length(display_hash) = 32),
    shown_at timestamptz NOT NULL,
    last_shown_at timestamptz NOT NULL,
    PRIMARY KEY (root, confirmation, person, display_hash),
    FOREIGN KEY (root, confirmation) REFERENCES aprumo.confirmations (root, id) ON DELETE CASCADE,
    FOREIGN KEY (root, person) REFERENCES aprumo.objects (root, id),
    CHECK (last_shown_at >= shown_at)
);
-- "A confirmação vista por último antes de auth_time" (D-0192).
CREATE INDEX confirmation_views_person ON aprumo.confirmation_views (root, person, last_shown_at);

-- 4. aprumo.confirmation_step_ups (RV3-9, RV4-7; D-0181).
--
-- O último `auth_time` (segundos inteiros) que cada pessoa gastou numa
-- confirmação: só cresce. A linha nasce vazia (INSERT ... ON CONFLICT DO
-- NOTHING) e é consumida por UPDATE ... WHERE last_step_up IS NULL OR
-- last_step_up < $auth_time RETURNING.
CREATE TABLE aprumo.confirmation_step_ups (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    person uuid NOT NULL,
    last_step_up bigint CHECK (last_step_up IS NULL OR last_step_up >= 0),
    PRIMARY KEY (root, person),
    FOREIGN KEY (root, person) REFERENCES aprumo.objects (root, id)
);

-- 5. aprumo.confirmation_counts (RV2-14, RV4-3; D-0182, D-0198).
--
-- Por representado (`behalf`: a pessoa, ou o cargo de um agente por
-- cargo, contado pelo id do cargo) e hora cheia: propostas que passaram
-- do 403 de `aprumo.confirmations_own` (MAX_PROPOSALS_PER_PERSON_PER_HOUR,
-- contadas numa transação curta antes da execução desfeita) e
-- confirmações criadas (MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR, na
-- transação que grava). Contador só sobe; a janela é a hora do banco.
CREATE TABLE aprumo.confirmation_counts (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    behalf uuid NOT NULL,
    window_start timestamptz NOT NULL CHECK (window_start = date_trunc('hour', window_start, 'UTC')),
    proposals integer NOT NULL DEFAULT 0 CHECK (proposals >= 0),
    created integer NOT NULL DEFAULT 0 CHECK (created >= 0),
    PRIMARY KEY (root, behalf, window_start),
    FOREIGN KEY (root, behalf) REFERENCES aprumo.objects (root, id)
);

-- Retenção (sweep_confirmations; D-0224).
CREATE INDEX confirmation_counts_window ON aprumo.confirmation_counts (root, window_start);

-- 6. A resposta guardada de uma proposta (202) diz a confirmação (D-0183).
ALTER TABLE aprumo.idempotency ADD COLUMN confirmation uuid;

-- 7. Donos, RLS, partição, uma raiz por transação.
ALTER TABLE aprumo.confirmations OWNER TO aprumo_owner;
ALTER TABLE aprumo.confirmation_views OWNER TO aprumo_owner;
ALTER TABLE aprumo.confirmation_step_ups OWNER TO aprumo_owner;
ALTER TABLE aprumo.confirmation_counts OWNER TO aprumo_owner;

ALTER TABLE aprumo.confirmations ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.confirmations FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.confirmations
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);
CREATE POLICY worker_partition ON aprumo.confirmations AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
-- (o mesmo par de policies, com o mesmo texto, em confirmation_views,
-- confirmation_step_ups e confirmation_counts)

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmations
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.confirmations
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
-- (o mesmo par nas outras três tabelas novas)

-- 8. GRANTs: o mínimo de cada papel. Os workers herdam os do app
-- (aprumo_worker é membro de aprumo_app, SET FALSE) e a policy restritiva
-- os prende à partição. Ninguém tem DELETE em views e step_ups: as vistas
-- só saem em cascata (a ação referencial roda como o dono da tabela).
GRANT SELECT, INSERT, UPDATE ON aprumo.confirmations TO aprumo_app;
GRANT SELECT, DELETE ON aprumo.confirmations TO aprumo_shredder;
GRANT SELECT, INSERT, UPDATE ON aprumo.confirmation_views TO aprumo_app;
GRANT SELECT, INSERT, UPDATE ON aprumo.confirmation_step_ups TO aprumo_app;
GRANT SELECT, INSERT, UPDATE ON aprumo.confirmation_counts TO aprumo_app;
GRANT SELECT, DELETE ON aprumo.confirmation_counts TO aprumo_shredder;

-- CONFIRMATION_RETENTION (o mesmo valor da constante; teste confere): o
-- instante antes do qual uma confirmação (pela criação) ou uma janela de
-- contagem (pelo início) pode sair. Uma função só, usada pelos gatilhos
-- abaixo e por sweep_confirmations (D-0224).
CREATE FUNCTION aprumo.confirmation_retained_since() RETURNS timestamptz
    LANGUAGE sql STABLE SET search_path = pg_catalog AS $$
    SELECT statement_timestamp() - interval '30 days'
$$;
ALTER FUNCTION aprumo.confirmation_retained_since() OWNER TO aprumo_owner;

-- 9. AP012 (RV2-7, RV3-2, RV3-13, RV4-8; D-0180, D-0181). Vale para todo
-- papel, inclusive o dono; desligá-lo numa migração futura pede entrada
-- sancionada na lint (do dono). Restore pela B4 traz linhas finais
-- (resíduo, como no AP010).
--
-- Os EXISTS sobre aprumo.objects rodam com o RLS de quem escreve (as
-- funções rodam com os direitos de quem chama): veem só a raiz do app.root, que o
-- WITH CHECK já obriga a ser a da linha escrita, então só acham um
-- principal da própria raiz. O superusuário passa pelo RLS e vê todas as
-- raízes, mas o filtro por o.root = NEW.root vale do mesmo jeito. Na
-- cascata (vistas que saem com a confirmação) a ação referencial roda como
-- o dono da tabela, ainda sob FORCE RLS e o app.root do shredder.
CREATE FUNCTION aprumo.confirmation_kept() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.created_at > now() THEN
            RAISE EXCEPTION 'aprumo: a confirmation is not created in the future'
                USING ERRCODE = 'AP012';
        END IF;
        IF NEW.state <> 'pending' OR NEW.confirmed_by IS NOT NULL OR NEW.confirmed_at IS NOT NULL
           OR NEW.rejected_by IS NOT NULL OR NEW.display_hash IS NOT NULL
           OR NEW.event IS NOT NULL OR NEW.reason IS NOT NULL OR NEW.closed_at IS NOT NULL THEN
            RAISE EXCEPTION 'aprumo: a confirmation is born pending' USING ERRCODE = 'AP012';
        END IF;
        -- Quem propõe é um agente; o representado é do tipo que diz
        -- behalf_kind (U-5 da revisão do C2a1).
        IF NOT EXISTS (
               SELECT 1 FROM aprumo.objects o
               WHERE o.root = NEW.root AND o.id = NEW.agent AND o.type = 'aprumo.Principal'
                 AND o.attrs ->> 'kind' = 'agent') THEN
            RAISE EXCEPTION 'aprumo: the agent of a confirmation is an agent'
                USING ERRCODE = 'AP012';
        END IF;
        IF NEW.behalf_kind = 'person' AND NOT EXISTS (
               SELECT 1 FROM aprumo.objects o
               WHERE o.root = NEW.root AND o.id = NEW.behalf AND o.type = 'aprumo.Principal'
                 AND o.attrs ->> 'kind' = 'person') THEN
            RAISE EXCEPTION 'aprumo: a confirmation for a person is for a person'
                USING ERRCODE = 'AP012';
        END IF;
        IF NEW.behalf_kind = 'role' AND NOT EXISTS (
               SELECT 1 FROM aprumo.objects o
               WHERE o.root = NEW.root AND o.id = NEW.behalf AND o.type = 'aprumo.Role') THEN
            RAISE EXCEPTION 'aprumo: a confirmation for a role is for a role'
                USING ERRCODE = 'AP012';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        IF current_user <> 'aprumo_shredder' THEN
            RAISE EXCEPTION 'aprumo: only the shredder deletes a confirmation'
                USING ERRCODE = 'AP012';
        END IF;
        IF (OLD.state = 'pending' AND OLD.expires_at > now())
           OR OLD.created_at >= aprumo.confirmation_retained_since() THEN
            RAISE EXCEPTION 'aprumo: a confirmation is kept until its retention ends'
                USING ERRCODE = 'AP012';
        END IF;
        RETURN OLD;
    END IF;
    IF OLD.state <> 'pending' THEN
        RAISE EXCEPTION 'aprumo: a closed confirmation never changes' USING ERRCODE = 'AP012';
    END IF;
    IF NEW.state = 'pending' THEN
        RAISE EXCEPTION 'aprumo: a confirmation changes only to close' USING ERRCODE = 'AP012';
    END IF;
    IF (NEW.root, NEW.id, NEW.kind, NEW.outbox, NEW.op, NEW.self_ref, NEW.input, NEW.op_hash,
        NEW.target_versions, NEW.read_versions, NEW.recipients, NEW.effects, NEW.agent,
        NEW.behalf_kind, NEW.behalf, NEW.delegation, NEW.owner_role, NEW.authority_snapshot,
        NEW.created_at, NEW.expires_at)
       IS DISTINCT FROM
       (OLD.root, OLD.id, OLD.kind, OLD.outbox, OLD.op, OLD.self_ref, OLD.input, OLD.op_hash,
        OLD.target_versions, OLD.read_versions, OLD.recipients, OLD.effects, OLD.agent,
        OLD.behalf_kind, OLD.behalf, OLD.delegation, OLD.owner_role, OLD.authority_snapshot,
        OLD.created_at, OLD.expires_at) THEN
        RAISE EXCEPTION 'aprumo: what confirmation % asks never changes', OLD.id
            USING ERRCODE = 'AP012';
    END IF;
    -- Confirmar: só antes de vencer, e só por pessoa (S-M1; D-0207).
    IF NEW.state = 'confirmed' AND OLD.expires_at <= statement_timestamp() THEN
        RAISE EXCEPTION 'aprumo: an expired confirmation is never confirmed'
            USING ERRCODE = 'AP012';
    END IF;
    IF NEW.state = 'confirmed' AND NOT EXISTS (
           SELECT 1 FROM aprumo.objects o
           WHERE o.root = NEW.root AND o.id = NEW.confirmed_by AND o.type = 'aprumo.Principal'
             AND o.attrs ->> 'kind' = 'person') THEN
        RAISE EXCEPTION 'aprumo: only a person confirms' USING ERRCODE = 'AP012';
    END IF;
    IF NEW.state = 'rejected' AND NOT EXISTS (
           SELECT 1 FROM aprumo.objects o
           WHERE o.root = NEW.root AND o.id = NEW.rejected_by AND o.type = 'aprumo.Principal'
             AND o.attrs ->> 'kind' = 'person') THEN
        RAISE EXCEPTION 'aprumo: only a person rejects' USING ERRCODE = 'AP012';
    END IF;
    -- Os instantes do fechamento são do banco.
    NEW.closed_at := statement_timestamp();
    IF NEW.state = 'confirmed' THEN
        NEW.confirmed_at := NEW.closed_at;
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.confirmation_kept() OWNER TO aprumo_owner;

CREATE FUNCTION aprumo.confirmation_view_kept() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NOT EXISTS (
               SELECT 1 FROM aprumo.objects o
               WHERE o.root = NEW.root AND o.id = NEW.person AND o.type = 'aprumo.Principal'
                 AND o.attrs ->> 'kind' = 'person') THEN
            RAISE EXCEPTION 'aprumo: a confirmation is shown to a person' USING ERRCODE = 'AP012';
        END IF;
        NEW.shown_at := statement_timestamp();
        NEW.last_shown_at := NEW.shown_at;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        -- Só a cascata: quando a confirmação já não existe.
        IF EXISTS (SELECT 1 FROM aprumo.confirmations c
                   WHERE c.root = OLD.root AND c.id = OLD.confirmation) THEN
            RAISE EXCEPTION 'aprumo: a confirmation view goes only with its confirmation'
                USING ERRCODE = 'AP012';
        END IF;
        RETURN OLD;
    END IF;
    IF (NEW.root, NEW.confirmation, NEW.person, NEW.display_hash, NEW.shown_at)
       IS DISTINCT FROM (OLD.root, OLD.confirmation, OLD.person, OLD.display_hash, OLD.shown_at) THEN
        RAISE EXCEPTION 'aprumo: a confirmation view changes only its last_shown_at'
            USING ERRCODE = 'AP012';
    END IF;
    NEW.last_shown_at := greatest(OLD.last_shown_at, statement_timestamp());
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.confirmation_view_kept() OWNER TO aprumo_owner;

CREATE FUNCTION aprumo.confirmation_step_up_kept() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.last_step_up IS NOT NULL THEN
            RAISE EXCEPTION 'aprumo: a step-up row is born empty' USING ERRCODE = 'AP012';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'aprumo: a step-up row is kept' USING ERRCODE = 'AP012';
    END IF;
    IF NEW.root IS DISTINCT FROM OLD.root OR NEW.person IS DISTINCT FROM OLD.person
       OR NEW.last_step_up IS NULL
       OR (OLD.last_step_up IS NOT NULL AND NEW.last_step_up <= OLD.last_step_up) THEN
        RAISE EXCEPTION 'aprumo: a step-up spent only grows' USING ERRCODE = 'AP012';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.confirmation_step_up_kept() OWNER TO aprumo_owner;

-- Contadores dos tetos (S-M2; D-0198, D-0224): a janela é a hora cheia em
-- UTC pelo relógio do banco, nunca no fuso da sessão (S-N4; D-0213). Só a
-- janela corrente nasce e cresce; uma janela mais velha que a retenção
-- pode nascer (já apagável, nunca guarda teto). Os contadores só sobem,
-- as chaves não mudam, só o shredder apaga e só janela mais velha que a
-- retenção.
CREATE FUNCTION aprumo.confirmation_count_kept() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.window_start <> date_trunc('hour', statement_timestamp(), 'UTC')
           AND NEW.window_start >= aprumo.confirmation_retained_since() THEN
            RAISE EXCEPTION 'aprumo: a count opens only the current hour' USING ERRCODE = 'AP012';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        IF current_user <> 'aprumo_shredder' THEN
            RAISE EXCEPTION 'aprumo: only the shredder deletes a count' USING ERRCODE = 'AP012';
        END IF;
        IF OLD.window_start >= aprumo.confirmation_retained_since() THEN
            RAISE EXCEPTION 'aprumo: a count is kept until its retention ends'
                USING ERRCODE = 'AP012';
        END IF;
        RETURN OLD;
    END IF;
    IF (NEW.root, NEW.behalf, NEW.window_start) IS DISTINCT FROM (OLD.root, OLD.behalf, OLD.window_start) THEN
        RAISE EXCEPTION 'aprumo: the key of a count never changes' USING ERRCODE = 'AP012';
    END IF;
    IF OLD.window_start <> date_trunc('hour', statement_timestamp(), 'UTC') THEN
        RAISE EXCEPTION 'aprumo: only the current hour of a count grows' USING ERRCODE = 'AP012';
    END IF;
    IF NEW.proposals < OLD.proposals OR NEW.created < OLD.created THEN
        RAISE EXCEPTION 'aprumo: a count only grows' USING ERRCODE = 'AP012';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.confirmation_count_kept() OWNER TO aprumo_owner;

CREATE FUNCTION aprumo.confirmation_truncate_refused() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    RAISE EXCEPTION 'aprumo: % is never truncated', TG_TABLE_NAME USING ERRCODE = 'AP012';
END $$;
ALTER FUNCTION aprumo.confirmation_truncate_refused() OWNER TO aprumo_owner;

CREATE TRIGGER confirmation_kept BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmations
    FOR EACH ROW EXECUTE FUNCTION aprumo.confirmation_kept();
CREATE TRIGGER confirmation_view_kept BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmation_views
    FOR EACH ROW EXECUTE FUNCTION aprumo.confirmation_view_kept();
CREATE TRIGGER confirmation_step_up_kept BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmation_step_ups
    FOR EACH ROW EXECUTE FUNCTION aprumo.confirmation_step_up_kept();
CREATE TRIGGER confirmation_kept_truncate BEFORE TRUNCATE ON aprumo.confirmations
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.confirmation_truncate_refused();
CREATE TRIGGER confirmation_kept_truncate BEFORE TRUNCATE ON aprumo.confirmation_views
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.confirmation_truncate_refused();
CREATE TRIGGER confirmation_kept_truncate BEFORE TRUNCATE ON aprumo.confirmation_step_ups
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.confirmation_truncate_refused();
CREATE TRIGGER confirmation_count_kept BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmation_counts
    FOR EACH ROW EXECUTE FUNCTION aprumo.confirmation_count_kept();
CREATE TRIGGER confirmation_kept_truncate BEFORE TRUNCATE ON aprumo.confirmation_counts
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.confirmation_truncate_refused();
```

### 1.3 O que muda fora do SQL (Rust, mesmo PR)

- `lib.rs`: `MIGRATIONS` com 18 itens; `LATE_CHECKS` ganha `("objects", "objects_version_check")`; `BASE_GRANTS` ganha as dez linhas novas (`APP_ROLE` × `confirmations`/`confirmation_views`/`confirmation_step_ups`/`confirmation_counts` × `SELECT`/`INSERT`/`UPDATE`; `SHREDDER_ROLE` × `confirmations`/`confirmation_counts` × `SELECT`/`DELETE`). `begin_root` recusa login que alcance qualquer outra (confere só o excesso; a falta de um GRANT aparece no uso).
- `sweep_confirmations(shredder, root) -> Result<ConfirmationSweep, Error>` (função livre pública de `aprumo_postgres::executor`, como `sweep_idempotency`; não é método do `Executor`): apaga, em lotes de `CONFIRMATION_SWEEP_BATCH`, as confirmações que o AP012 deixa apagar e as janelas de `confirmation_counts` mais velhas que `CONFIRMATION_RETENTION` (o limite de `aprumo.confirmation_retained_since()`, o mesmo dos gatilhos), e devolve os dois números (`confirmations`, `count_windows`; D-0226). As vistas vão em cascata.
- Executor: o `from` de todo Link que a Operation cria ou remove é travado com `Strength::Update` na ordem canônica (o gatilho `link_bumps_from` o atualiza; sem isso, duas execuções que leem o mesmo `from` com `FOR SHARE` e depois criam Links dele subiriam a trava ao mesmo tempo e entrariam em deadlock). D-0178. Caminhos que apagam ou criam Link **fora** do executor (revogação de principal no C5, destruição de dados na 0.6) terão de travar o `from` do mesmo jeito, em ordem canônica: pendência no plano (D-0209).

### 1.4 Testes de esquema (resumo)

| Teste | Confere |
|---|---|
| `schema.rs`: tabelas, colunas, CHECKs, índices, donos, `FORCE RLS`, policies, gatilhos | o SQL acima, item a item |
| `objects_version_*` | nula na criação e antes da 0.4; +1 por UPDATE; valor do app ignorado (INSERT e UPDATE); tipos `aprumo.*` nunca mudam; Link novo, removido ou com `from_id` trocado incrementa só o `from`; `to` não muda; Links `aprumo.*` não incrementam; a comparação `IS NOT DISTINCT FROM` com nula vai para o C2a3, onde a comparação existe (D-0226) |
| `ap012_*` (por `aprumo_app`, `aprumo_worker_<n>`, dono, `integration`, `system`) | INSERT só `pending` e sem campos de fechamento; `created_at` no futuro recusado; `agent` que não é agente, `behalf` de tipo diferente de `behalf_kind`, vista de quem não é pessoa recusados (D-0225); `expires_at` errado recusado pelo CHECK; colunas imutáveis (todas as 20 listadas) recusadas uma a uma, numa linha `sync` e numa `worker` com `outbox`, `recipients`, `authority_snapshot` e `owner_role`, só AP012 (nunca o CHECK), pendente e no fechamento; fechada não muda; voltar a `pending` recusado; `pending → confirmed` com `expires_at` vencido recusado; `confirmed_by` ou `rejected_by` que não é Person (agente, integração, sistema, Object qualquer) recusado; DELETE por app, worker e dono recusado; DELETE pelo shredder de linha viva ou mais nova que a retenção recusado; TRUNCATE recusado; vista: só `last_shown_at` muda, nunca recua, nunca sai sem a confirmação; step-up: nasce vazio, só cresce, nunca sai; contadores (D-0224): INSERT só da hora corrente em UTC ou de janela anterior à retenção (futura, a hora passada e a janela dentro da retenção recusadas); só a janela corrente cresce (a anterior à retenção não cresce); contador que desce recusado (subir a 2 e tentar 1, só AP012); chave trocada recusada; DELETE só pelo shredder e só de janela anterior à retenção (`retention + 1 h` passa); TRUNCATE recusado; a hora corrente em UTC mesmo com a sessão em `Asia/Kolkata` |
| `confirmation_intervals_match_the_constants` | `24 hours` do CHECK = `CONFIRM_TTL`; `aprumo.confirmation_retained_since()` = `CONFIRMATION_RETENTION`; a borda das três regras dos contadores (INSERT, crescimento, DELETE) e da confirmação, inserindo dos dois lados |
| `link_from_lock_*` (determinístico) | duas conexões intercaladas passo a passo, sem `sleep`: (controle) com a trava de hoje no `from` (`FOR SHARE` nas duas, depois cada uma cria um Link dele), uma das duas recebe 40P01; com a guarda (`Strength::Update` na ordem canônica), a segunda espera na trava e as duas terminam. O controle prova que o teste enxerga o deadlock (D-0206) |
| `isolation.rs` (só acréscimo) e `confirmation_schema` | as quatro tabelas novas: outra raiz não lê, não escreve e o shredder dela não apaga; worker de outra partição, com o `app.root` da raiz semeada: SELECT 0, INSERT recusado, UPDATE 0 linhas |
| `no_migration_after_0_2_scans_a_table_of_0_2` (estendido) | a 0018 não indexa nem confere `CHECK` sem `NOT VALID` em tabela de base anterior (0.2 e 0.3) |
| `perf`: `objects_version_cost` | custo do gatilho por UPDATE e por Link criado, contra a mesma carga numa base migrada só até a 0017 (número no CHANGELOG, RV3-5) |

---

## 2. API pública Rust

### 2.1 Onde mora cada tipo

- **`aprumo::confirmation`** (módulo novo, só tipos e funções puras, sem banco): `ConfirmationId`, `DisplayHash`, os domínios e as funções de hash (públicas). O `jcs` é **privado** do módulo (`fn jcs`, testado por dentro): ninguém de fora precisa dele, e tirá-lo da API evita prometer um JCS geral. Usado pelo executor e, no C2b, pelo `aprumo-axum`.
- **`aprumo_postgres::executor`** (submódulo novo `executor/confirmation.rs`, para a localidade): os métodos do `Executor`, `Proposal`, `ConfirmationView` e o resto da vista, `ConfirmationState`, `ConfirmationRow`, `ConfirmationPage`, `ConfirmationLimit`, as constantes.

### 2.2 Métodos do `Executor`

Seguem o padrão de `execute`/`execute_once`/`execute_call` e de `read_message`. Todos começam por `same_root(root, caller)?`.

```rust
impl Executor {
    /// Runs `O` for `caller`, or asks a person to confirm it.
    ///
    /// - A caller that is not an agent, or an agent on an Operation with
    ///   `agents: allow`: this is `execute`, plain (same checks, same
    ///   order, same Event) → `Proposal::Done`.
    /// - An agent on an Operation with `agents: confirm`: runs it whole
    ///   with the agent's authority in a transaction that is undone, and
    ///   records a confirmation → `Proposal::Pending`. Whatever the run
    ///   would refuse (403, 404, 409, 422, 429) is refused the same way:
    ///   never `Pending`.
    /// - `agents: never`: `Denied`, as `execute`.
    pub async fn propose<O: Operation>(
        &self, client: &mut Client, root: RootId, caller: Caller,
        this: Option<u128>, input: &O::Input,
    ) -> Result<Proposal, ExecError>;

    /// Like `propose`, at most once per `once.key`: a repeated call with
    /// the same body gets the first answer (a `Pending` reads its
    /// `expires_at` again from the confirmation). Within
    /// `IDEMPOTENCY_WINDOW` (24 h) the confirmation always exists (it is
    /// kept `CONFIRMATION_RETENTION`, 30 d); a key whose confirmation is
    /// gone counts as expired, like any key past the window, and the call
    /// runs as new.
    pub async fn propose_once<O: Operation>(
        &self, client: &mut Client, root: RootId, caller: Caller,
        this: Option<u128>, input: &O::Input, once: Once<'_>,
    ) -> Result<Proposal, ExecError>;

    /// `propose` for a call a transport decoded (`aprumo::wire`).
    pub async fn propose_call(&self, client: &mut Client, call: Call<'_>)
        -> Result<Proposal, ExecError>;

    /// `aprumo.confirmation.confirm`: a person confirms what it was shown
    /// (`display_hash`), with a step-up bound to this confirmation. Runs
    /// the Operation again and authorizes it again, in the transaction that
    /// closes the confirmation. Always a final result (`Outcome`).
    pub async fn confirm(
        &self, client: &mut Client, root: RootId, caller: Caller,
        id: ConfirmationId, display_hash: DisplayHash,
    ) -> Result<Outcome, ExecError>;

    /// Like `confirm`, at most once per `once.key`.
    pub async fn confirm_once(
        &self, client: &mut Client, root: RootId, caller: Caller,
        id: ConfirmationId, display_hash: DisplayHash, once: Once<'_>,
    ) -> Result<Outcome, ExecError>;

    /// `aprumo.confirmation.reject`: whoever could confirm it closes it,
    /// without step-up. Returns the seq of `aprumo.confirmation.rejected`.
    pub async fn reject(
        &self, client: &mut Client, root: RootId, caller: Caller, id: ConfirmationId,
    ) -> Result<u64, ExecError>;

    /// Like `reject`, at most once per `once.key`.
    pub async fn reject_once(
        &self, client: &mut Client, root: RootId, caller: Caller,
        id: ConfirmationId, once: Once<'_>,
    ) -> Result<u64, ExecError>;

    /// What a confirmation asks, whole, for whoever could confirm it, with
    /// its `display_hash`. Records the view (first and last) in a short
    /// transaction of its own. The caller must hold now, on every Object
    /// the view shows, the mode it is shown in (root forbids included);
    /// else `NotFound`, the same as for an id that does not exist. If the
    /// catalog changed since the proposal (`op_hash`), this call closes
    /// the confirmation: it is cancelled (`catalog_changed`, with its
    /// Event, the caller as actor) and the answer is `NotFound`. So a read
    /// may write: the cancellation and its Event.
    pub async fn confirmation(
        &self, client: &mut Client, root: RootId, caller: Caller, id: ConfirmationId,
    ) -> Result<ConfirmationView, ExecError>;

    /// One page of `aprumo.confirmations_pending`: the live confirmations
    /// the caller could confirm (exactly those `confirmation` answers),
    /// newest first. Read-only. Reads at most `MAX_CONFIRMATIONS_SCAN`
    /// candidates, keeps those the caller may confirm and reads whole,
    /// and returns at most `MAX_CONFIRMATIONS_PAGE`. `next` is the last
    /// row *examined* (returned or filtered out), so the list always moves
    /// on; the transport hands it out only inside a cursor the base seals,
    /// and `ListFrom::After` takes only a sealed cursor, as for every list
    /// (design §10): the id of a filtered row never reaches the caller.
    pub async fn pending_confirmations(
        &self, client: &mut Client, root: RootId, caller: Caller, from: ListFrom,
    ) -> Result<ConfirmationPage, ExecError>;

    /// For the agent that proposed it (and for whom): where its proposal
    /// stands. Anyone else, and any `worker` confirmation: `NotFound`.
    pub async fn confirmation_state(
        &self, client: &mut Client, root: RootId, caller: Caller, id: ConfirmationId,
    ) -> Result<ConfirmationState, ExecError>;

}

/// Deletes what CONFIRMATION_RETENTION lets go (see §1.3). Runs as
/// `aprumo_shredder`. A free function, like `sweep_idempotency`.
pub async fn sweep_confirmations(shredder: &mut Client, root: RootId) -> Result<u64, Error>;
```

**Ordem das recusas** (a mesma da tabela da RV2-13, já na biblioteca; R2):

| Método | Ordem |
|---|---|
| `propose` | raiz (`Denied`) → autenticação (`Unauthenticated`) → `agents: never` ou fora de `callers` (`Denied`) → sem `aprumo.confirmations_own` na pessoa (ou no cargo dono), só em `agents: confirm` (`Denied`, antes de ler Object; RV3-8, RV4-13) → contador de propostas (`TooManyConfirmations(Proposals)`, transação curta própria; RV4-3) → a Operation inteira, desfeita (os erros dela) → gravação: delegação que já não existe (`Unauthenticated`, como o agente sem delegação válida, D-0175) ou com outros grupos (`Conflict`), versões relidas (`Conflict`), tetos de pendentes e de criadas (`TooManyConfirmations(..)`) |
| `confirm` | raiz → autenticação (`Unauthenticated`) → quem chama não é pessoa agindo por si (`Denied`) → sem `aprumo.confirmations_own` por cargo (`Denied`) → step-up ausente ou fora de `STEP_UP_WINDOW` (`StepUpRequired`, antes de olhar o id) → confirmação inexistente, de outra raiz, fechada, vencida, delegação ou identidade que não vale mais, ou quem chama não pode confirmá-la, não tem **agora** o modo mostrado em cada Object da vista, não lê tudo o que a computação leu ou não lê um campo do input (critério em "Quem pode confirmar", abaixo) (`NotFound`, um só) → step-up não preso a esta confirmação (`StepUpRequired`) → catálogo (`op_hash`), versões ou conjunto travado mudaram (`Conflict`, cancela) → `display_hash` divergente (`ConfirmationStale`, cancela) → reexecução: efeitos diferentes (`Conflict`, cancela); 403/409/422 da reexecução (o mesmo erro, `failed`); 429 do outbox ou falha transitória (o mesmo erro, segue `pending`) |
| `reject` | raiz → autenticação (`Unauthenticated`) → não é pessoa por si (`Denied`) → sem o grupo (`Denied`) → como no `confirm` (`NotFound`) |
| `confirmation` | raiz → autenticação (`Unauthenticated`) → não é pessoa por si (`Denied`) → sem o grupo (`Denied`) → `NotFound` como no `confirm` → catálogo mudou (`NotFound`, cancela com Event) |
| `pending_confirmations` | raiz → autenticação (`Unauthenticated`) → não é pessoa por si (`Denied`) → sem o grupo (`Denied`) → cursor (`BadCursor`) |
| `confirmation_state` | raiz → autenticação (`Unauthenticated`) → não é o agente que propôs, pela mesma pessoa ou cargo, ou confirmação `worker` (`NotFound`) |

"Pessoa agindo por si" = `caller.actor.principal.kind == Person` e `on_behalf_of == None`. Um agente que chama `confirm`, `reject`, `confirmation` ou `pending_confirmations` recebe `Denied` (403, plano C2a).

**Transações do `propose` (agente, `agents: confirm`):**
1. curta: autentica, confere `aprumo.confirmations_own`, incrementa `confirmation_counts.proposals` do representado (`behalf`: a pessoa, ou o cargo pelo id) na janela `date_trunc('hour', statement_timestamp(), 'UTC')` (`INSERT ... ON CONFLICT DO UPDATE ... RETURNING`) e faz commit, mesmo que a contagem passe do teto (o teto vale para a própria proposta: N+1 dá 429);
2. a execução inteira pela entrada `authz::Entry::Proposal` (`context.via == "direct"`, sem `confirmed_by`; conjunto da base da confirmação, D-0195), recolhendo efeitos e versões (as de `target_versions` lidas na trava, **antes** de qualquer escrita da própria Operation, D-0207), e `ROLLBACK` (nada gravado, nenhum Event). Não há gravação de auditoria de `unique` sobre `personal` aqui na 0.4: ela não existe no código (leitura L10); a barreira é a recusa de compilação (3.5). Quando existir (0.6), será gravada depois do `ROLLBACK`, numa transação própria;
3. nova: trava em ordem canônica as linhas do agente, do representado (`behalf`: a pessoa, ou o cargo) e do cargo dono (`FOR NO KEY UPDATE`, serializa os tetos), relê a delegação (o mesmo Link e os mesmos grupos: sumiu = `Unauthenticated`, outros grupos = `Conflict`), relê as versões (`FOR SHARE`, `IS NOT DISTINCT FROM`; mudou = `Conflict`), confere os tetos, grava a confirmação, o Event `aprumo.confirmation.requested`, a linha de idempotência e faz commit.

**`confirm`:** uma transação (`SELECT ... FOR UPDATE` da confirmação). A reexecução roda dentro de um `SAVEPOINT`; em 403/409/422 volta ao savepoint, fecha `failed` (Event `aprumo.confirmation.failed`) e faz commit, devolvendo o mesmo erro. Cancelamento (catálogo, versões, efeitos, stale): fecha `cancelled` com Event e faz commit antes de devolver o erro. Autoridade da reexecução: o agente agora (D1) ∩ quem confirma, **os dois lados pela entrada `authz::Entry::Confirmed(quem confirma)`** (`context.via == "direct"`, `context.confirmed_by` = quem confirma, conjunto da base da confirmação; o `base:agents` não se aplica a Person, então o lado da pessoa é avaliado como em `Direct`, e `confirmed_by` aparece para toda a avaliação; D-0211). O método `confirm` só constrói `Confirmed` **depois** de todas as checagens de `NotFound` e de step-up; "si mesmo", "não escalar" e `granted_by` são de quem confirma (RV2-10). O `self` criado tem o id gravado na proposta. A linha de idempotência do efeito usa a chave `aprumo/confirmation/v1:<id>`, do agente por P.

**Quem pode confirmar (o critério do `NotFound`):** pessoa por si, com `aprumo.confirmations_own` (por cargo), que é o representado (`behalf_kind = 'person'`) ou membro do cargo dono; que passa **agora**, em cada Object da vista, a mesma autorização que o executor faz para um alvo do modo em que ele é mostrado (`Read`: ler; `Reference`: referenciar), com as policies da raiz (inclusive `forbid`); e que lê cada campo do input. "Não lê um campo do input" = o campo é `Id` ou `[Id]` e algum id nomeia Object que ela não passa no modo que a Operation declara para o caminho que começa nele (os outros campos são valores que o agente mandou pela pessoa e aparecem sempre). Tudo isso é refeito a cada `confirmation`, `confirm` e `reject`: perder o grant entre a proposta e o GET dá `NotFound` idêntico (D-0199).

**Cancelamento com Event fora do confirm (C2a):** `revoke_delegation` e `delegate` com grupos diferentes cancelam as pendentes daquela delegação (índice `confirmations_delegation`); `remove_identity` que deixa P sem identidade cancela as de P; `take_role` que tira o cargo de um agente por cargo cancela as dele. Renovação com os mesmos grupos não cancela.

### 2.3 Tipos novos

```rust
// aprumo::confirmation

/// A confirmation's id (UUIDv7, made by the server).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConfirmationId(u128);
impl ConfirmationId {
    pub const fn from_raw(raw: u128) -> Self;
    pub const fn raw(self) -> u128;
}

/// SHA-256 of what a confirmation showed one person (D-0184).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayHash([u8; 32]);
impl DisplayHash {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self;
    pub const fn as_bytes(&self) -> &[u8; 32];
    /// 64 lowercase hex digits; anything else is `None`.
    pub fn from_hex(hex: &str) -> Option<Self>;
    pub fn to_hex(&self) -> String;
}
// Debug escreve o hex (não é segredo).
```

```rust
// aprumo_postgres::executor

/// What `propose` did.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proposal {
    /// It ran (nothing needed a person): as `execute`.
    Done(Outcome),
    /// A person must confirm it before `expires_at`; nothing changed.
    #[non_exhaustive]
    Pending {
        /// The confirmation.
        confirmation: ConfirmationId,
        /// `created_at + CONFIRM_TTL`.
        expires_at: SystemTime,
    },
}

/// Where a proposal stands, for the agent that made it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationState {
    /// Waiting for a person (and not expired).
    Pending,
    /// Confirmed: the seq of the Operation's Event.
    #[non_exhaustive]
    Confirmed { event: u64 },
    /// A person rejected it.
    Rejected,
    /// Expired, cancelled or failed (the agent learns no more).
    Closed,
}

/// What a confirmation shows whoever may confirm it (design §4.1: the
/// whole effect). `to_json` is the body of `GET .../confirmations/{id}`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmationView {
    pub id: ConfirmationId,
    /// `sync` in C2a (`worker` from C2c).
    pub kind: ConfirmationKind,
    /// The Operation (`account.freeze`).
    pub op: &'static str,
    /// Its `self`, when it does not create.
    pub this: Option<u128>,
    /// The input, canonical and whole (every declared field; an absent
    /// optional is `null`).
    pub input: serde_json::Value,
    /// Input fields whose text has characters of `SUSPICIOUS_CHARS`,
    /// with which ones (each once, in increasing code point order), for
    /// the person to judge.
    pub input_suspicious_chars: BTreeMap<&'static str, Vec<char>>,
    /// Everything it would do, resolved (D-0185).
    pub effects: Vec<ShownEffect>,
    /// Every Object the computation touched (`self`, targets, read,
    /// crossed by a path), with what the person may see of each by the
    /// declared mode. `self` is shown as `Reference` (its `display`
    /// attributes) unless the Operation declares `self => read`.
    pub objects: Vec<ShownObject>,
    /// Every principal it names (targets that are principals, the agent,
    /// on whose behalf; recipients from C2c).
    pub principals: Vec<ShownPrincipal>,
    /// The recipients the handler asked for (C2c; empty in `sync`).
    pub recipients: Vec<Principal>,
    pub agent: Principal,
    pub on_behalf_of: Delegator,
    pub expires_at: SystemTime,
    /// The first time this person saw this content (the floor of the
    /// step-up's `auth_time`). Not part of the hash. In a test, a step-up
    /// at `shown_at + 1 s` (whole seconds) is the first that may confirm
    /// it; one at `shown_at` itself may not.
    pub shown_at: SystemTime,
    /// What `confirm` must send back. Not part of the hash.
    pub display_hash: DisplayHash,
}
impl ConfirmationView { pub fn to_json(&self) -> serde_json::Value; }

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationKind { Sync, Worker }

/// An Object as the confirmation shows it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ShownObject {
    pub id: u128,
    pub type_name: &'static str,
    /// `Read`: every attribute; `Reference`: only the `display` ones.
    pub mode: ShownMode,
    pub attrs: BTreeMap<&'static str, Value>,
    /// As any read shows it (`origin`, author count; design §4).
    pub provenance: BTreeMap<&'static str, Provenance>,
    /// Attributes whose text has characters of `SUSPICIOUS_CHARS`, with
    /// which ones (each once, in increasing code point order).
    pub suspicious_chars: BTreeMap<&'static str, Vec<char>>,
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShownMode { Read, Reference }

/// A principal, by id and identities (the exception of `display`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownPrincipal {
    pub principal: Principal,
    pub identities: Vec<ShownIdentity>,
}

/// An identity as shown: `sub` only to whoever has `role_admin`, or of the
/// viewer itself (RV4-10). The app's label for `iss` is a pure function of
/// `iss` (the issuer's configured name), so it adds nothing the hash does
/// not already cover: the HTTP layer adds it (C2b), where the issuers are.
/// Names, where they are the catalog's, are `&'static str`; `iss` and `sub`
/// are data, so `String`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownIdentity {
    pub iss: String,
    pub sub: Option<String>,
}

/// One effect, resolved.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum ShownEffect {
    /// A new Object (its id is fixed at the proposal).
    #[non_exhaustive]
    Create { id: u128, type_name: &'static str, parent: Option<u128> },
    /// An attribute set (a setter; the value as written). `suspicious`:
    /// the characters of `SUSPICIOUS_CHARS` the text has, each once, in
    /// increasing code point order (empty when none).
    #[non_exhaustive]
    Set { object: u128, attr: &'static str, value: Value, suspicious: Vec<char> },
    /// An action (the delta, never the resulting value).
    #[non_exhaustive]
    Action { object: u128, action: &'static str, delta: Value },
    /// An Operation written through (its own effects are listed too).
    #[non_exhaustive]
    Nested { object: u128, op: &'static str },
    /// A Link created or removed.
    #[non_exhaustive]
    Link { create: bool, link: &'static str, from: u128, to: u128 },
}

/// A row of `aprumo.confirmations_pending`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationRow {
    pub id: ConfirmationId,
    pub kind: ConfirmationKind,
    pub op: &'static str,
    pub this: Option<u128>,
    pub agent: Principal,
    pub created_at: SystemTime,
    pub expires_at: SystemTime,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationPage {
    pub rows: Vec<ConfirmationRow>,
    /// The last row examined, when more remain. Hand it out only sealed
    /// (`aprumo_axum::cursor`); never build `ListFrom::After` from an id a
    /// client sent.
    pub next: Option<u128>,
}

/// Which ceiling a proposal or a confirmation hit (each a fixed 429).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationLimit {
    /// MAX_PENDING_CONFIRMATIONS, of the agent or of whom it acts for
    /// (a person, or a role counted by its id; one answer for both):
    /// `too_many_pending_confirmations`.
    Pending,
    /// MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR, per person or role acted
    /// for: `too_many_confirmations`.
    Created,
    /// MAX_PENDING_CONFIRMATIONS_PER_ROLE, of the role whose members
    /// confirm: `too_many_role_confirmations`.
    Role,
    /// MAX_PROPOSALS_PER_PERSON_PER_HOUR, per person or role acted for:
    /// `too_many_proposals`.
    Proposals,
}
impl ConfirmationLimit {
    /// The fixed body code.
    pub const fn code(self) -> &'static str;
}
```

`Outcome` **não muda** (`struct` de hoje; `execute` igual). `confirm` devolve `Outcome { event, created }`: no `sync`, o `seq` do Event da Operation e o id criado; no `worker` (C2c), o `seq` do `aprumo.confirmation.confirmed` e `created = None` (RV4-11).

### 2.4 `ExecError`

```rust
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecError {
    // ... todas as variantes de hoje, sem mudança ...
    /// The `display_hash` sent is not what the confirmation shows the
    /// caller now: it is cancelled. A 409 `confirmation_stale`.
    #[error("the confirmation changed since it was shown and is cancelled: the agent must propose again")]
    ConfirmationStale,
    /// A ceiling of proposals or confirmations: a fixed 429.
    #[error("too many confirmations ({}): wait for pending ones to close or for the next hour", .0.code())]
    TooManyConfirmations(ConfirmationLimit),
}
```

Sem variante para "agente em `agents: confirm` via `execute`": é o `Denied` de hoje (RV2-6, RV3-16). Sem variante para o 409 genérico do confirm: é o `Conflict`. Sem variante para o step-up preso: é o `StepUpRequired` (401 com `insufficient_user_authentication`).

### 2.5 Constantes e nomes públicos novos

Constantes com valor na seção 5. Nomes:

| Nome | Valor |
|---|---|
| `CONFIRMATIONS_OWN_GROUP` (`aprumo::handler`, ao lado de `INBOX_OWN_GROUP`) | `"aprumo.confirmations_own"` |
| `CONFIRMATIONS_PENDING` | `"aprumo.confirmations_pending"` (read model da base) |
| `CONFIRM_OPERATION`, `REJECT_OPERATION` | `"aprumo.confirmation.confirm"`, `"aprumo.confirmation.reject"` |
| `REQUESTED_EVENT`, `REJECTED_EVENT`, `CANCELLED_EVENT`, `FAILED_EVENT`, `CONFIRMED_EVENT`, `EXPIRED_EVENT` | `"aprumo.confirmation.requested"` etc. (`CONFIRMED_EVENT` e `EXPIRED_EVENT` só no `worker`, C2c) |
| `CONFIRMATION_FIELD`, `CONFIRMED_BY_FIELD` (ao lado de `HANDLER_FIELD`) | `"aprumo.confirmation"`, `"aprumo.confirmed_by"` |
| `aprumo::authz::CONFIRMED_BY` | `"confirmed_by"` (contexto reservado, como `VIA`) |
| `aprumo::authz::Entry` (enum, `#[non_exhaustive]`) | `Direct`, `Handler`, `Proposal`, `Confirmed(Principal)`: a porta por onde o pedido entrou (D-0195, D-0196, D-0210) |
| `Authorizer::authorize_entry(&self, &Request, &RootPolicies, Entry) -> Decision` | o `authorize` de hoje passa a ser `authorize_entry(.., Entry::Direct)` |
| `Authorizer::forbidden_entry`, `forbidden_for_agent_entry`, `forbid_checks_entry` (mesmos argumentos de hoje mais `Entry`) | `forbidden`, `forbidden_for_agent` e `forbid_checks` de hoje passam a ser as versões com `Entry::Direct` |
| `Authorizer::base_text_entry(&self, Entry) -> &str` | o texto do conjunto da base daquela entrada; `base_text()` segue = o de `Direct` |

**Não existe** `VIA_CONFIRMATION`: `context.via` continua só `"direct"` ou `"handler"` (D-0195).

```rust
// aprumo::authz

/// The door a request came through. It picks the base policy set and
/// writes `context.via` and `context.confirmed_by`; a request's own
/// `context` never carries them. Root policies see only those two values:
/// a confirmed call is `via == "direct"`, and only `context has
/// confirmed_by` tells a person confirmed it.
///
/// `Proposal` and `Confirmed` belong to the executor: only its `propose`
/// and `confirm` choose them, after their own checks. An app that passes
/// them to `authorize_entry` gets a decision and nothing else: no
/// confirmation, no step-up check, no record.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// `execute` and every call that is neither a handler run nor a
    /// confirmation: `via = "direct"`; base set of `execute`.
    Direct,
    /// A handler run: `via = "handler"`; base set of `execute`.
    Handler,
    /// The agent's run that `propose` undoes: `via = "direct"`; the
    /// confirmation base set (`base:agents` forbids only `agents: never`).
    Proposal,
    /// The run of `confirm`, for both sides (the agent and the person
    /// confirming): `via = "direct"`, `confirmed_by` = the person; the
    /// confirmation base set. The principal must be a `Person`; any other
    /// kind is a malformed request (denied).
    Confirmed(Principal),
}
```

- **A `Entry` vale em todo ponto de decisão sobre agentes (D-0210).** Não só no `authorize_entry`: chega a `forbidden_entry`, `forbidden_for_agent_entry`, `forbid_checks_entry`, à trava `decl.agents` que o executor confere fora do Cedar (`callable`, que passa a ler `Agents` e a `Entry`: `Confirm` só abre em `Proposal`/`Confirmed`) e às aninhadas (que herdam a `Entry` da de fora). O `Authorizer` pré-compila **quatro** conjuntos: (`forbids`, `agent_forbids`) × (`execute`, confirmação), e cada `Entry` escolhe o par dela.
- **Quem escolhe a `Entry`:** no executor, a `Entry` fica no `Scope` no lugar do `via: &'static str` de hoje, e quem a põe é o **método** (`execute*` → `Direct`, a corrida de handler → `Handler`, `propose` → `Proposal`, `confirm` → `Confirmed`), nunca um parâmetro público. `Confirmed` só é construído depois de todas as checagens de `NotFound` e de step-up do `confirm`.
- **Regra:** nenhuma camada acima do executor (o `aprumo-axum` no C2b incluído) chama `authorize_entry` (nem as outras `*_entry`) com uma entrada vinda de fora (do pedido HTTP, de um header, de um campo). Fica nas pendências do C2b, com teste de que as rotas só chegam à `Entry` pelos métodos do executor.
- `cedar_inputs` **escreve** `via` (e `confirmed_by`, só em `Confirmed`) a partir da `Entry`, por cima de qualquer coisa (`insert`, nunca `or_insert`). Um `Request.context` que já traga `via` ou `confirmed_by` é pedido malformado: `Decision::Deny(vec![])` (falha fechada). O `match` sobre `Entry` dentro do `authz` (e do executor) é **exaustivo, sem `_ =>`**: uma variante nova não compila até ser decidida (o `#[non_exhaustive]` vale só para quem está fora do crate).
- O executor nunca põe `via` nem `confirmed_by` no `context` que monta: a linha de hoje que grava `via` (`executor.rs`, `context.insert("via", scope.via)`, perto da linha 3248) sai no mesmo PR da D-0196 (C2a2); `cedar_context` só lê o `context:` declarado, que não pode ter esses nomes.
- `Catalog::check` (chamado por `Authorizer::new`) recusa `OperationDecl.context` com `via` (já hoje) **ou** `confirmed_by` (`CatalogError::Reserved`), para `Runnable` escrito à mão que pule a macro.
- **`Confirmed(Principal)`, não um tipo de pessoa:** a base não tem tipo próprio para id de pessoa (`Principal { kind, id }` é o que existe); criar um só para isto seria um tipo público novo de um uso. O `authz` confere `kind == Person` e nega qualquer outro (D-0216).
- **Para os revisores de código (PR do C2a2):** o `via` tipado entra pela `Entry`, em métodos novos, porque pôr um campo tipado em `authz::Request` (struct pública, sem `#[non_exhaustive]`) quebraria quem o monta. A mudança de comportamento do `authorize` público (contexto com `via`/`confirmed_by` passa a negar) está na tabela de quebras de 2.6 e é ponto a conferir.

### 2.6 `#[non_exhaustive]` e o que quebra em relação à 0.3.0

**Ficam `#[non_exhaustive]`:** `ExecError`; `authz::Entry`; `Proposal` e a variante `Proposal::Pending`; `ConfirmationState` e a variante `ConfirmationState::Confirmed`; `ShownEffect` e **cada uma** das suas variantes (`Create`, `Set`, `Action`, `Nested`, `Link`), como toda variante com campos de enum público novo (D-0216); `ConfirmationKind`; `ConfirmationLimit`; `ShownMode`; os structs de saída `ConfirmationView`, `ShownObject`, `ShownPrincipal`, `ShownIdentity`, `ConfirmationRow`, `ConfirmationPage`. **Não ficam:** `Outcome` (sem mudança), `Agents` (conjunto fechado pelo desenho; um `match` com curinga no executor seria um lugar para falhar aberto), `ConfirmationId`, `DisplayHash` (campos privados).

**Quebra (caminho no CHANGELOG do C6, parada 6):**

| O quê | Quem quebra | Caminho |
|---|---|---|
| `ExecError` `#[non_exhaustive]` e variantes novas | `match` exaustivo no app | acrescentar `_ =>` |
| `OperationDecl.agents: bool` → `Agents`; `OperationMeta` ganha `agents`, `writes_access`, `agent_structural`; `AttrMeta` ganha `display` | quem lê ou monta essas structs à mão (raro: são da macro) | ler `agents == Agents::Allow`; usar as macros |
| `agents: allow` em Operation estrutural por Link (ela ou aninhada) não compila | `examples/bank` `open`, `appoint`, `dismiss`; o `share` do fixture | `agents: confirm` (ou `never`) |
| (não quebra) `sales` `place` | hoje sem `agents:` (= `never`) | passa a `agents: confirm` por escolha (RV3-18), não por quebra |
| `agents: allow` que escreve através de Operation `confirm`/`never`, ou `confirm` que escreve através de `never` | quem aninha assim | igualar o `agents:` (3.1) |
| Escrever atributo `access` sem `writes_access`; `creates: true` com `access` no input; action sobre `access` | quem tem `access` (bank `freeze`) | `writes_access: [campo]` |
| `agents: confirm` exige `aprumo.confirmations_own` em algum cargo; dono de handler `system` com `deliver` também | apps com agentes | acrescentar o grupo no `define_role!` |
| `display` passa a valer | `agents: confirm` com alvo `reference` de tipo sem `display` | marcar `display` |
| `confirmed_by` no `context:` (macro e `Catalog::check`) | quem usava o nome | renomear |
| `context.confirmed_by?` no esquema Cedar de toda action | nada da raiz quebra (`via` não ganha valor novo); policy que queira exigir pessoa confirmando usa `context has confirmed_by` | — |
| `authz::Authorizer::authorize` com `Request.context` que traga `via` ou `confirmed_by` passa a negar | quem montava `via = "handler"` à mão: o executor (`executor.rs`, o `context.insert("via", ..)` perto da linha 3248; chamadores internos de `authorize`, como `executor/aggregate.rs` perto da linha 388, passam a `authorize_entry` com a `Entry` do `Scope`) e o teste `a_request_says_how_it_came_and_says_direct_unless_told` de `crates/aprumo/tests/authz.rs` (perto das linhas 236 a 256), reescrito no C2a2 (2.6, abaixo). O mesmo vale para `forbidden`, `forbidden_for_agent` e `forbid_checks` (e as `*_entry`): contexto com `via`/`confirmed_by` é malformado e falha fechado (`forbidden` e `forbidden_for_agent` devolvem `true`; `forbid_checks` nega) | `authorize_entry` com a `Entry` |
| snapshot das policies da base | `base:agents` agora lista `never` **e** `confirm` no conjunto de `execute`, e só `never` no da confirmação; o snapshot traz os dois textos | atualizar o snapshot (RV4-16, listado no PR) |
| mensagem de `callers` do `define_operation!` | `.stderr` que a cite | `(agents: allow governs agents)` vira ``(`agents:` governs agents)`` |
| Migração 0018 e `BASE_GRANTS` | todo banco | `migrate()` |

---

## 3. Sintaxe das macros

### 3.1 `agents:` no `define_operation!`

```rust
define_operation! { appoint on Transfer, group: payments,
    agents: confirm,                 // allow | confirm | never (omitido = never, como hoje)
    input: { approver: Id },
    uses: { who: input.approver => reference + link(Approver) },
    apply: |_transfer, _input, who| who.link_approver(),
}
```

- `agents: never` passa a ser aceito por escrito (R13); omitido continua `never` (sem quebra). A doc pública do `define_operation!` diz numa linha: "`agents:` omitted is `agents: never`".
- Gera `OperationMeta.agents: Agents` e `OperationDecl.agents: Agents`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Agents { Never, Allow, Confirm }
  ```
- `OperationMeta.agent_structural: Option<Structural>`, por `agent_structural_cause(links, writes_access, nested)` (const fn): Link criado ou removido de kind `grant` ou `member_of` ou com `cedar_attr`; `writes_access` não vazio (`Structural::Access`); aninhada com `agent_structural`. `parent` e `ref` sem `cedar_attr` não entram (D2: "cria ou remove `grant`, `member_of` ou `cedar_attr`"). O `OperationMeta.structural` de hoje fica com o critério de hoje, só para handlers `system` (RV4-1).
- Erro de parse: ``write `agents: allow`, `agents: confirm` or `agents: never` ``.

**Recusas (const, no `define_operation!` quando ela mesma sabe; no `catalog!` para aninhadas):**

| Caso | Mensagem (culpado e conserto) |
|---|---|
| `agents: allow` com `agent_structural` por Link | ``operation `transfer.appoint` creates `Approver`, a structural Link (`cedar_attr: role`): an agent may not run it unless a person confirms. Write `agents: confirm` (the agent's call waits for its person) or `agents: never` `` — o verbo é o real (`creates` ou `removes`) e o tipo é o real (`grant`, `member_of` ou `cedar_attr: <attr>`) |
| idem, por aninhada | ``operation `order.close_all` writes through `order.reassign`, which removes `Seller`, a structural Link (`cedar_attr: owner`): an agent may not run it unless a person confirms. Write `agents: confirm` or `agents: never` `` |
| `agents: confirm` com `writes_access` (dela ou de aninhada), C2a | ``operation `account.freeze` writes `frozen`, an `access` attribute, and says `agents: confirm`: an agent does not write `access` attributes in this release. Write `agents: never` `` |
| `agents: confirm` em Operation `sensitive` | ``operation `account.close` is `sensitive` and says `agents: confirm`: agents never run `sensitive` Operations, confirmed or not. Write `agents: never` `` |
| `agents: allow` que escreve através de Operation `agents: confirm` (transitividade, no `catalog!`) | ``operation `order.close_all` is `agents: allow` and writes through `order.reassign`, which is `agents: confirm`: an agent would skip the confirmation `order.reassign` asks. Write `agents: confirm` on `order.close_all`, or `agents: never` `` |
| `agents: allow` que escreve através de `agents: never` | ``operation `order.close_all` is `agents: allow` and writes through `order.purge`, which is `agents: never`: an agent would run what is closed to agents. Write `agents: never` on `order.close_all`, or open `order.purge` to agents `` |
| `agents: confirm` que escreve através de `agents: never` | ``operation `order.close_all` is `agents: confirm` and writes through `order.purge`, which is `agents: never`: a confirmation would let an agent run what is closed to agents. Write `agents: never` on `order.close_all`, or open `order.purge` with `agents: confirm` `` |

A transitividade é do `catalog!` (só ele vê a árvore inteira de aninhadas); cada linha tem seu trybuild. Em execução, as aninhadas passam pela mesma `Entry` da Operation de fora, então o `base:agents` de cada uma também vale (segunda barreira).

`agents: allow` com `writes_access` **compila** no C2a (recusa em execução para agentes); passa a não compilar no C4 (plano).

### 3.2 `writes_access: [campo, ...]`

```rust
define_operation! { freeze on Account, group: accounts, callers: [Person, System], agents: allow,
    writes_access: [frozen],
    apply: |account, _input| account.set_frozen(true),
}
```

- Lista atributos `access` do **tipo da própria Operation**, sem repetir. Gera `OperationMeta.writes_access: &'static [&'static str]`.
- O setter de um atributo `access` (`set_frozen`) leva o bound **no `where` do próprio método** (`where Op: WritesAccess<access::Account_frozen>`, com `Op` o marcador da Operation que o handle de `self` carrega), de modo que o erro é o E0277 apontando a chamada `account.set_frozen(..)`, com o texto do `#[diagnostic::on_unimplemented]`. O trait é selado e só o `define_operation!` que declara o campo o implementa. Os marcadores têm nome legível no erro (`access::Account_frozen` para o campo, `op::account_freeze` para a Operation); a macro emite `#[allow(non_camel_case_types)]` em cada marcador gerado, para o app não herdar aviso (anotado no C2a2). O `.stderr` real entra no PR do C2a2; o texto da tabela abaixo é o alvo, e o PR mostra a diferença, se houver.
- Em execução: `access_writes` não vazio sem `writes_access` que cubra cada campo recusa **qualquer** ator (`Denied`; num handler, a escrita não declarada faz a linha morrer `denied`, e uma Operation que declara `writes_access` chamada por handler `system` morre antes, `call_structural`; D-0232). Vale para `Runnable` escrito à mão (segunda barreira, RV4-1).
- Para agentes, declarar `writes_access` torna a Operation estrutural (`agent_structural`); o handler `system` mantém o critério de hoje e os trybuild `handler_access_*` não mudam.

| Caso | Mensagem |
|---|---|
| campo que não é `access` do tipo | ```writes_access` names `balance`, which is not an `access` attribute of `Account`: list only `access` attributes of the Operation's own type (`frozen`)`` |
| campo repetido | ```writes_access` names `frozen` twice`` |
| setter de `access` sem declarar | ``operation `account.freeze` sets `frozen`, an `access` attribute, without declaring it`` / nota: ``add `writes_access: [frozen]` to `define_operation! { freeze on Account, ... }` `` |
| `creates: true` com `access` no input | ``operation `account.open` creates an `Account` and its input has `frozen`, an `access` attribute: declare `writes_access: [frozen]`, or take `frozen` out of the input (an `init` stays the app's)`` |
| action sobre `access` (`define_type!`) | ``action `thaw` changes `frozen`, an `access` attribute: actions never write `access`. Write it in an Operation that declares `writes_access: [frozen]` `` |

### 3.3 `display` com efeito, e a exceção de Person

```rust
define_type! { Store {
    attrs: { name: Text display },
    ...
}}
```

- `AttrMeta.display: bool` (hoje aceito e ignorado).
- Na vista da confirmação, um alvo de modo `reference` (sem `read`) mostra só os atributos `display`; um de modo `read`, todos (RV-4).
- **Recusa do `catalog!`:** numa Operation `agents: confirm` (ela e as aninhadas), todo Object mostrado sem `read` precisa de algum atributo `display` no tipo. Conta como "sem `read`" todo modo que não inclui `read`: `reference`, `create` (criar por baixo de um alvo mostra o alvo pelo `display`), `link(..)`, `unlink(..)` e as actions. Vale também para o **`self`** da Operation (mostrado como `Reference`, salvo `self => read`). Texto, com o modo declarado de verdade:
  ``operation `order.place` is `agents: confirm` and shows `Store` (`store`, `create`) without `read`: the person confirming would see only an id. Mark the attributes that name a `Store` with `display` (e.g. `name: Text display`), or ask `read` on `store` ``; para o `self`: ``operation `account.rename` is `agents: confirm` and its `self` is an `Account` with no `display` attribute: the person confirming would see only an id. Mark the attributes that name an `Account` with `display`, or declare `self => read` ``.
- O Object **criado** (`creates: true`) não entra nessa regra: aparece no efeito `Create` e nos `Set` que o preenchem, com os valores inteiros.
- **Exceção escrita (RV3-12):** alvo que é principal (Person: `actor`, `input.x` que resolve um principal, `links(L).to` de um Link para Person) compila sem `display`; a vista o mostra pelo id e pelas identidades (`ShownPrincipal`). Trybuild dos dois casos.

### 3.4 `confirmed_by` reservado

`context: { confirmed_by: Text }` não compila: ``` `confirmed_by` is the base's context attribute (who confirmed a confirmed call): name this one otherwise ```; `Catalog::check` recusa o mesmo nome em `Runnable` escrito à mão. O esquema Cedar de toda action passa a `{ via: String, confirmed_by?: Person, <contexto do app> }`; só a entrada `Confirmed` o escreve (2.5). A doc do esquema (no `schema_text` gerado e na doc pública de `CONFIRMED_BY`) diz: "`context.via` is `\"direct\"` for a confirmed call too; only `context has confirmed_by` says a person confirmed it".

### 3.5 Recusas do `catalog!` (além das de 3.1 a 3.3)

| Caso | Mensagem |
|---|---|
| `agents: confirm` e nenhum cargo com `aprumo.confirmations_own` | ``operation `transfer.appoint` is `agents: confirm`, and no role includes `aprumo.confirmations_own`: nobody could confirm what an agent proposes. Add `aprumo.confirmations_own` to the roles of the people who delegate to agents (e.g. `define_role! { teller: [..., aprumo.confirmations_own] }`)`` |
| handler `system` com `deliver` cujo `owner` não tem o grupo, **só** quando o handler é alcançável a partir de uma Operation que não é `agents: never` (o Event do `on` sai de uma Operation `allow`/`confirm`, direto ou por uma cadeia de handlers; aproximação por cima dentro desse conjunto, R1) | ``handler `notify_large` (`system`, owner `manager`) delivers, and a delivery an agent sets off waits for a member of `manager` to confirm it: add `aprumo.confirmations_own` to role `manager` `` |
| `agents: confirm` com **qualquer caminho** de um campo `personal` do input até `unique` (D-0197): (a) alvo achado por `root.T[attr == input.f]`; (b) Operation com campo `personal` cujo tipo de `self`, tipo criado ou tipo de aninhada tem atributo `unique(lookup)` ou em `constraints: [unique(..)]` que um setter pode gravar (a macro não segue o valor dentro do `apply`: basta o setter existir, aproximação por cima); (c) `creates: true` que grava o campo em atributo `unique`; (d) Link criado com `constraints: [unique]` quando a Operation tem campo `personal`; (e) `reveals` sobre o campo ou sobre o atributo `unique` que ele alcança | um texto por caso, com o culpado; o de (a): ``operation `customer.merge` is `agents: confirm` and finds `other` by `input.tax_id`, a `personal` field: a proposal would reveal, try by try, whether that value exists. Write `agents: never`. If the target can be found otherwise, find it by `Id` and drop the lookup`` |
| idem, (c) | ``operation `customer.register` is `agents: confirm` and creates a `Customer` whose `tax_id` (unique) comes from `input.tax_id`, a `personal` field: a proposal would reveal, try by try, whether that value is taken. Write `agents: never`. Only if `tax_id` need not be unique, take `unique` off it`` |

Um trybuild por caso, (a) a (e). `agents: never` vem sempre primeiro na mensagem; tirar o `unique` só aparece com a ressalva "só se não precisa ser único". Na 0.4 esta recusa **é** a barreira: a auditoria e o rate limit de `unique` sobre `personal` (desenho §3.1) não existem no código e chegam com o `personal` de tipo, na 0.6 (leitura L10). A regra para lá fica escrita: a auditoria da violação na execução desfeita é gravada numa transação própria, depois do `ROLLBACK`; o teste "a auditoria sobrevive ao `ROLLBACK`" está nas pendências da 0.6 (D-0215).

- `define_role!` passa a aceitar dois nomes da base: `aprumo.inbox_own` e `aprumo.confirmations_own` (a mensagem de hoje cita os dois).
- `aprumo.confirmation.confirm`/`reject` num `ops` de handler ou num `op!`: já não compila (nome `aprumo*` não é Operation listada); o C2a acrescenta o caso trybuild. Em execução, `via == "handler"` também a recusa (RV2-29).
- `base explain <op>`: `agents: confirm — 202 on the call (creates structural Link `Approver`)`; `agents: allow` em Operation com `writes_access`: `agents: refused at run time (writes access `frozen`; agents do not write access in this release)`.

---

## 4. Hashes e formatos

### 4.1 JCS mínimo (privado de `aprumo::confirmation`)

`fn jcs(value: &serde_json::Value) -> Result<Vec<u8>, JcsError>` (privada; `JcsError` também), subconjunto do RFC 8785 sem dependência nova (R24):

- `null`, `true`, `false`;
- inteiros com |n| ≤ 2^53 − 1, escritos em decimal sem sinal `+` nem zeros à esquerda; qualquer número com fração, expoente ou fora da faixa: `JcsError::Number` (R12: o que é grande vai como string);
- strings: `"` e `\` escapados; U+0008, U+0009, U+000A, U+000C, U+000D como `\b \t \n \f \r`; os outros abaixo de U+0020 como `\u00xx` minúsculo; todo o resto literal em UTF-8 (inclusive U+2028/U+2029 e U+007F);
- arrays na ordem; objetos com chaves ordenadas pela sequência de unidades UTF-16 (RFC 8785 §3.2.3), sem espaço.

Vetores de teste: os exemplos do RFC 8785 que cabem no subconjunto (chaves com caracteres fora do BMP, escapes de controle) e a recusa de `1.0`, `1e3` e `2^53`.

Todo hash usa o enquadramento do código atual (`part` do `worker.rs`): `SHA-256(len‖domínio ‖ len‖JCS)`, com `len` em 8 bytes big-endian. Domínios (R27):

| Hash | Domínio | Conteúdo (JCS) |
|---|---|---|
| `decl_hash` | `aprumo/confirmation/decl/v1` | a declaração (4.2) |
| `op_hash` | `aprumo/confirmation/v1` | `{"decl": "<hex decl_hash>", "input": <input canônico>, "op": "<nome>", "self": "<uuid>" \| null}` |
| `display_hash` | `aprumo/confirmation/display/v1` | `ConfirmationView::to_json()` **sem** `display_hash` e `shown_at` |

### 4.2 O que entra no hash da declaração

Montado em execução pelo `Executor::new` a partir das metas (estável entre versões do compilador; o texto do `apply`/`check` não entra, porque o confirm compara o conjunto inteiro de efeitos, RV4-2), e guardado por Operation:

```json
{"agents": "confirm",
 "callers": ["Person"],
 "context": [{"name": "amount", "type": "Int"}],
 "creates": false,
 "group": "payments",
 "input": [{"kind": "Id", "max": null, "name": "approver", "optional": false, "personal": false}],
 "nested": [<a mesma estrutura de cada Operation escrita através, em ordem de nome>],
 "on": "bank::Transfer",
 "op": "transfer.appoint",
 "requires": [],
 "sensitive": false,
 "triggers": [],
 "uses": [{"modes": ["reference", "link(bank::Approver)"], "name": "who", "path": "input.approver"}],
 "writes_access": [],
 "links": [{"cedar_attr": "role", "constraints": [], "from": "bank::Transfer",
            "kind": "ref", "name": "bank::Approver", "to": "Person"}],
 "types": [{"attrs": [{"access": false, "display": true, "lookup": false, "name": "memo",
                       "personal": false, "type": "Text", "unique": false}],
            "name": "bank::Transfer"}]}
```

- `requires` e `sensitive`: o que a Operation exige de quem chama (step-up, grupos), como declarado.
- `links`: a declaração **resolvida** de cada Link que a Operation (ou aninhada) cria, remove ou atravessa por caminho: nome, pontas, kind (`ref`, `parent`, `grant`, `member_of`), `cedar_attr` e `constraints`, em ordem de nome. Trocar um Link de `ref` para `cedar_attr` cancela as pendentes.
- `types`: para cada tipo tocado (o de `self`, os de alvos, o criado, os de aninhadas), os atributos que a execução lê, escreve ou mostra, com as marcas `access`, `display`, `personal`, `lookup` e `unique`, em ordem de nome. Marcar ou desmarcar `display`, `personal` ou `access` muda o que a vista mostra ou o que a Operation pode, e cancela as pendentes (D-0200).

- `input` na ordem declarada; `kind` como no fio (`Id`, `Ids`, `Text`, `Bool`, `Int`, `Money(BRL)`, `Money`, `Money(BRL)+`, `Money+`, `Qty`, `Qty+`); `max` dos limitados.
- `uses` na ordem declarada; `path` e `modes` no texto canônico que o `base explain` já usa; Links e tipos pelo caminho (`module::Nome`).
- No tipo `worker` (C2c), o mesmo para o handler (`on`, `as`, `owner`, `ops`, `uses`, `deliver`), com os dois revisores no C2c.

### 4.3 Input canônico

`aprumo::wire::encode_input(values, fields) -> serde_json::Value` (pública, nova): objeto com **todo campo declarado**; opcional ausente = `null`; `Id` = UUID em texto minúsculo com hífens; `[Id]` = array na ordem do input; `Text` = string; `Bool`; `Int` = número JSON (já limitado a 2^53 − 1 no fio); `Money`/`Money+` = `{"currency", "minor": "<decimal>"}`; `Qty`/`Qty+` = string decimal. `decode_input(encode_input(v)) == v` é testado (proptest).

### 4.4 Versões (`target_versions`, `read_versions`)

```json
{"0193f1c2-...-...": "3", "0193f1c3-...-...": null}
```

- Chave: id do Object (UUID texto minúsculo). Valor: `objects.version` como string decimal (R12), ou `null` (nunca escrito desde a 0.4).
- As versões são lidas **no momento da trava**, antes de qualquer escrita da própria Operation (que as incrementaria na transação desfeita), para que o confirm compare com o banco como estava (D-0207).
- `target_versions`: `self` e todo Object que a Operation (e as aninhadas) escreve, cria por baixo (`create`) ou é ponta de Link criado ou removido. `read_versions`: todo outro Object que a execução travou (alvos só lidos ou referenciados, Objects atravessados por caminhos). Disjuntos.
- No confirm: (a) as versões de cada id comparadas com `IS NOT DISTINCT FROM`; (b) o **conjunto** de ids que a reexecução travou tem de ser igual ao das duas chaves somadas. Diferente em (a) ou (b) = `Conflict`, cancelada. (b) cobre o filho novo que muda o que a computação leu sem mexer na versão do pai (RV4-2), junto com a comparação dos efeitos.

### 4.5 Efeitos guardados (`effects`, v1)

```json
{"v": 1,
 "created": {"id": "<uuid>", "parent": "<uuid>" | null, "type": "bank::Account"} | null,
 "sets":    [{"attr": "frozen", "object": "<uuid>", "value": true}],
 "actions": [{"action": "credit", "delta": {"currency": "BRL", "minor": "100"}, "object": "<uuid>"}],
 "nested":  [{"object": "<uuid>", "op": "order.close"}],
 "links":   [{"create": true, "from": "<uuid>", "link": "bank::Approver", "to": "<uuid>"}]}
```

- Valores na forma de armazenamento (`Value::to_json`: inteiros e quantias como string; R12).
- Cada array ordenado pelos bytes do JCS de cada item (ordem total, sem empate entre itens diferentes); ids de Link nunca entram (são gerados de novo); o id do Object criado entra e é **reusado** pela reexecução (fixado na proposta).
- No confirm síncrono a comparação é do objeto inteiro (escritas, Links, aninhadas, ids de destino, argumentos; RV4-2). O relaxamento da E-M6 (só os efeitos que pediram confirmação) vale só no worker (C2c).
- `ShownEffect` é a mesma lista, tipada; na vista, cada `Set` ganha `suspicious`, a lista dos code points marcados (só na vista, não no formato guardado).

### 4.6 Corpo da vista (`ConfirmationView::to_json`)

```json
{"agent": {"id": "<uuid>", "kind": "agent"},
 "display_hash": "<64 hex>",
 "effects": [...],
 "expires_at": "2026-12-20T10:00:00.000000Z",
 "id": "<uuid>",
 "input": {...},
 "input_suspicious_chars": {"note": ["U+200D", "U+FE0F"]},
 "kind": "sync",
 "objects": [{"attrs": {...}, "id": "<uuid>", "mode": "reference", "provenance": {...},
              "suspicious_chars": {}, "type": "Store"}],
 "on_behalf_of": {"id": "<uuid>", "kind": "person"},
 "op": "order.place",
 "principals": [{"id": "<uuid>", "identities": [{"iss": "https://idp.example"}], "kind": "person"}],
 "recipients": [],
 "self": null,
 "shown_at": "2026-12-19T10:00:03.120000Z"}
```

- Datas em RFC 3339, UTC, com microssegundos (a precisão do banco); o hash usa exatamente este texto.
- `objects` em ordem de id; `effects` e `principals` em ordem dos bytes do JCS de cada item (como no formato guardado; D-0207); `suspicious_chars` presente sempre (objeto vazio quando não há); cada code point marcado escrito como `"U+XXXX"` (quatro a seis dígitos hexadecimais maiúsculos), cada um uma vez, em ordem crescente de code point.
- `sub` só aparece para quem tem `role_admin` ou na identidade do próprio leitor (RV4-10). Se aparecer, a vista entra no `SHRED_INVENTORY` (linha no plano 0.6).
- **Caracteres suspeitos** (`SUSPICIOUS_CHARS`): a união das propriedades `Bidi_Control` e `Default_Ignorable_Code_Point` do **Unicode 15.0**, escrita na constante como lista fixa de faixas (gerada uma vez a partir do UCD 15.0 e conferida por teste contra o arquivo do UCD guardado no repositório; nunca lida do sistema nem de crate em tempo de execução). Inclui os da primeira versão (U+061C, U+200B–U+200F, U+202A–U+202E, U+2060, U+2066–U+2069, U+FEFF) e o resto dos ignoráveis (U+00AD, U+034F, U+115F–U+1160, U+17B4–U+17B5, U+180B–U+180F, U+2061–U+2064, U+206A–U+206F, U+3164, U+FE00–U+FE0F, U+FFA0, U+FFF0–U+FFF8, U+1BCA0–U+1BCA3, U+1D173–U+1D17A, U+E0000–U+E0FFF). Marca o input, cada atributo de Object mostrado e cada `ShownEffect::Set` (D-0204), dizendo **quais** code points achou. Continua marcando ZWJ (U+200D) e os seletores de variação (VS16, U+FE0F), o mais restritivo: um emoji composto aparece marcado, e quem confirma vê que é só um ZWJ ou um VS16 e julga; o README do C2b diz isso (D-0216).

### 4.7 Events

| Kind | Ator | Campos |
|---|---|---|
| `aprumo.confirmation.requested` | o agente (por P) | `confirmation`, `op`, `self` (se houver); nunca o input |
| a Operation confirmada (`<tipo>.<op>`) | o agente (por P) | os de sempre + `aprumo.confirmation` e `aprumo.confirmed_by` |
| `aprumo.confirmation.rejected` | quem rejeitou | `confirmation` |
| `aprumo.confirmation.cancelled` | quem fez o ato (o confirmador, quem abriu o GET quando o catálogo mudou, o delegante, o admin) | `confirmation`, `reason` (`target_changed`, `read_changed`, `catalog_changed`, `effects_changed`, `stale`, `delegation_removed`, `delegation_changed`, `identity_removed`, `role_taken`) |
| `aprumo.confirmation.failed` | quem confirmou | `confirmation`, `reason`: código do motivo, nunca status HTTP (`denied`, `conflict`, `check_failed`), o mesmo que vai na coluna `reason` |
| `aprumo.confirmation.confirmed`, `.expired` | C2c (só `worker`) | — |

No `sync`, o confirm grava **só** o Event da Operation (com os dois campos); `Outcome.event` é o `seq` dele (RV4-11).

---

## 5. Constantes nomeadas (R14)

| Constante | Valor | Onde | Marco |
|---|---|---|---|
| `CONFIRM_TTL` | 24 h | `executor::confirmation` e CHECK da 0018 | C2a1 |
| `CONFIRMATION_RETENTION` | 30 d | idem e AP012 | C2a1 |
| `CONFIRMATION_SWEEP_BATCH` | 500 linhas por transação | `sweep_confirmations` | C2a1 |
| `MAX_PENDING_CONFIRMATIONS` | 50, por agente e por representado (vivas): a pessoa, ou o cargo de um agente por cargo, contado pelo id do cargo (`behalf`) | executor | C2a3 |
| `MAX_PROPOSALS_PER_PERSON_PER_HOUR` | 120 (hora cheia, por representado: pessoa, ou cargo pelo id; agentes somados) | executor | C2a3 |
| `MAX_CONFIRMATIONS_PER_PERSON_PER_HOUR` | 60 (criadas, hora cheia, por representado como acima) | executor | C2a3 |
| `MAX_PENDING_CONFIRMATIONS_PER_ROLE` | 200 (vivas que um cargo confirma: `owner_role`, que no agente por cargo é o próprio cargo representado) | executor | C2a3 |
| `MAX_CONFIRMATIONS_PAGE` | 50 linhas por página de `aprumo.confirmations_pending` | executor | C2a3 |
| `MAX_CONFIRMATIONS_SCAN` | 1 000 candidatas vivas lidas por página, antes do filtro "pode confirmar e lê tudo" (D-0205) | executor | C2a3 |
| `STEP_UP_WINDOW` (existe) | 5 min, também no confirm | executor | — |
| `SUSPICIOUS_CHARS` | `Bidi_Control` ∪ `Default_Ignorable_Code_Point` do Unicode 15.0, faixas fixas (4.6) | `aprumo::confirmation` | C2a1 |
| `MAX_JCS_INT` | 2^53 − 1 (= `wire::MAX_JSON_INT`) | `aprumo::confirmation` | C2a1 |
| `OP_HASH_DOMAIN`, `DECL_HASH_DOMAIN`, `DISPLAY_HASH_DOMAIN` | 4.1 | `aprumo::confirmation` | C2a1 |
| `CONFIRMATION_KEY_PREFIX` | `"aprumo/confirmation/v1:"` (chave de idempotência do efeito) | executor | C2a3 |
| `MAX_AWAITING_CONFIRMATION` | 50 | worker | C2c |
| `MAX_AWAITING_CONFIRMATION_PER_ROOT` | 500 | worker | C2c |
| `CONFIRMATION_WAIT_CEILING` | 24 h (total) | worker | C2c |
| `CONFIRMATION_WAIT_STEP_MAX` | 1 h por passo | worker | C2c |

Teto da vista: a vista mostra no máximo o que a execução travou, já limitado por `MAX_READS` (1 000) e `MAX_WRITES` (500); nenhum teto novo.

Teto da lista (D-0205, revista pela D-0214): cada página lê no máximo `MAX_CONFIRMATIONS_SCAN` candidatas (vivas, do representado ou de um cargo de quem chama, em ordem de id decrescente), aplica a cada uma o filtro do `NotFound` (pode confirmar **e** lê tudo, 2.2) **antes** de contar, e devolve até `MAX_CONFIRMATIONS_PAGE` das que passam. Segue o precedente do §10 do desenho (listas com `max_scan` e cursor selado): `next` é a última linha **examinada** (devolvida ou filtrada), e só sai num cursor selado pela base (`ListFrom::After` só de cursor selado, como em toda lista). Assim o id filtrado não vaza (o cliente só vê o selo) e a lista sempre avança, mesmo com uma página vazia. Resíduo, documentado (Known limits, C2b): uma página pode vir vazia com `next` presente quando as `MAX_CONFIRMATIONS_SCAN` candidatas lidas não renderam nenhuma visível; o cliente pede a seguinte. O proptest "lista × GET" (R21) não exclui caso nenhum: toda confirmação que o GET mostra aparece em alguma página, e nenhuma que ele nega aparece (D-0214).

---

## 6. Divisão do marco

O C2a junta esquema, macros, executor e exemplos: grande demais para um PR revisável (`docs/autonomia.md`, "Marco grande demais"). Proposta em três PRs empilhados, cada um com "Pronto quando" próprio, verificação padrão duas vezes, prova por mutação das guardas novas e os dois revisores. Entre um e outro, nenhum estado intermediário afrouxa nada: depois do C2a2, `agents: confirm` existe mas `propose` não, então o agente nessas Operations recebe o `Denied` de hoje.

### C2a1 — Esquema, versão e hashes

**Entrega:** migração 0018 inteira (seção 1, com o AP012 da S-M1 e o gatilho dos contadores); `LATE_CHECKS`, `BASE_GRANTS`; trava `Update` no `from` de Link criado ou removido; `sweep_confirmations` (função livre); módulo `aprumo::confirmation` (`ConfirmationId`, `DisplayHash`, `jcs` privado, domínios, `decl`/`op`/`display` hash como funções puras, `SUSPICIOUS_CHARS`); `wire::encode_input`; constantes de C2a1; desenho B1 (`objects.version`, AP012) e §4.1 (tabela, retenção).

**Testes de ataque (antes):** os de esquema de 1.4; AP012 por papel (app, worker, dono, shredder), inclusive confirmar vencida e `confirmed_by` agente; contadores (só sobem; nascem só na hora corrente do banco ou já fora da retenção; só a corrente cresce; só o shredder apaga janela velha; a janela é em UTC mesmo com a sessão em `TimeZone` `Asia/Kolkata`, de meia hora de diferença; D-0224); principais nomeados na criação (D-0225); worker de outra partição; `objects.version` (nula, valor do app ignorado, `aprumo.*`, só a ponta `from`); o teste determinístico de deadlock (`link_from_lock_*`: duas conexões intercaladas; sem a guarda dá 40P01, com ela não); JCS (vetores, recusas); hash da declaração muda com cada campo de 4.2 (um caso por campo: Link resolvido, `requires`, `sensitive`, marcas `access`/`display`/`personal`); `SUSPICIOUS_CHARS` = o UCD 15.0 guardado (D-0221: tabelas do `regex`, teste no módulo); `decode(encode(x)) == x`.

| Pronto quando | Como verificar |
|---|---|
| 0018, AP012, GRANTs, RLS, partição | `schema.rs`, `isolation.rs` (só acréscimo), `no_migration_after_0_2_scans_a_table_of_0_2` estendido |
| `objects.version` medida | job `perf`, número no PR (vai ao CHANGELOG) |
| JCS e hashes | testes de unidade com vetores fixos |
| prova por mutação | sem cada regra do AP012 (inclusive S-M1 e contadores), sem o filtro `aprumo.*`, sem a trava `Update` (o `link_from_lock_*` cai): um teste cai (lista no PR) |
| fixtures e `.stderr` sob CODEOWNERS editados (`schema.rs`, `isolation.rs`, o teste de varredura) | listados no PR, um a um, com o motivo (RV4-16) |
| desenho | B1 e §4.1 (tabela, retenção) no mesmo PR (R30) |
| doc pública | `aprumo::confirmation`, `encode_input`, `sweep_confirmations`, constantes: `cargo doc` sem aviso, cada item com doc |
| verificação padrão | duas vezes seguidas |
| exemplos | sem mudança de comportamento |

### C2a2 — Macros, catálogo e as duas bases

**Entrega:** `agents: allow | confirm | never` e `Agents`; `agent_structural`; transitividade de `agents:` nas aninhadas; `confirm` + `sensitive` recusado; `writes_access` (setter com bound no `where`, marcadores legíveis, recusa em execução para qualquer ator, `call_structural` no handler); `display` com efeito (inclusive `self` e modo `create`); `confirmed_by` reservado (macro e `Catalog::check`); recusas do `catalog!` (3.1 a 3.5, `personal` → `unique` inteiro); `aprumo.confirmations_own` no `define_role!`; **`authz::Entry`, `authorize_entry`, `forbidden_entry`, `forbidden_for_agent_entry`, `forbid_checks_entry`, `base_text_entry` e os quatro conjuntos pré-compilados** ((`forbids`, `agent_forbids`) × (`execute`, confirmação)); a `Entry` no `Scope` do executor no lugar do `via`, posta pelo método, chegando a `callable` e às aninhadas; a linha que grava `via` no `executor.rs` (perto da 3248) removida; o `match` sobre `Entry` exaustivo, sem `_ =>`; `#[allow(non_camel_case_types)]` nos marcadores gerados; `via` escrito pela entrada por cima de tudo, contexto com `via`/`confirmed_by` negado, `confirmed_by?` no esquema Cedar (ainda sem quem use a entrada da confirmação); `base explain`; fixtures e exemplos (`share` → `agents: confirm`, bank `open`/`appoint`/`dismiss` → `agents: confirm`, `freeze` com `writes_access: [frozen]` e `agents: allow`, sales `place` → `agents: confirm` (voluntário) e `Store.name` com `display`, `aprumo.confirmations_own` nos cargos); desenho §3.1 (`display`, `writes_access` no marcador `access`), §4 (`agents:`, omitido = `never`), §7 e §12.1 (a isenção de `agents: confirm` é **da base, por entrada**, invisível à raiz; a chamada confirmada é `via == "direct"` com `confirmed_by`).

**Testes de ataque (antes):**
- trybuild de cada recusa (3.1 a 3.5, um por linha e um por caso (a)–(e) de `personal` → `unique`, os três de transitividade, `confirm` + `sensitive`, `self` sem `display`, alvo `create` sem `display`) com o `.stderr` real;
- **S-B1:** policy da raiz `forbid (principal, action, resource) when { context.via == "direct" };` numa Operation `agents: confirm`: a entrada `Confirmed` é negada (e a `Proposal` também), pelo mesmo `RootPolicy`; teste de unidade no `authz` com o catálogo do fixture;
- **U-I6 (prova por mutação no C2a2):** teste de unidade do `authz` com os dois conjuntos: agente em `agents: confirm` → `Deny(base:agents)` em `Direct` e `Handler`, `Allow` em `Proposal` e `Confirmed`; agente em `agents: never` → `Deny` nas quatro; pessoa → igual nas quatro. Trocar o conjunto escolhido para `Direct` faz o teste cair;
- **U-N1:** o teste `a_request_says_how_it_came_and_says_direct_unless_told` de `crates/aprumo/tests/authz.rs` (perto das linhas 236 a 256), que hoje monta `via` à mão, é reescrito com `authorize_entry(.., Entry::Handler)`: `Deny` com `Grounds::RootPolicy(0)`; controle: `Allow` em `Entry::Direct`. A edição é listada no PR (RV4-16, se o arquivo estiver sob CODEOWNERS). Teste novo: um `Request.context` com `via` (ou com `confirmed_by`) dá `Deny(vec![])`, em `authorize` e em `authorize_entry`;
- `Entry::Confirmed` com principal que não é `Person`: `Deny(vec![])`;
- contexto malformado (com `via` ou `confirmed_by`) em `forbidden`, `forbidden_for_agent` e `forbid_checks` (e nas `*_entry`): um teste em cada, conferindo que falha fechado (`forbidden` devolve `true`); `Runnable` à mão com `context` declarando `confirmed_by`: `Authorizer::new` recusa (`Reserved`);
- `execute` de agente em `agents: confirm` = `Denied` de hoje e `an_agent_never_creates_structural_links` com as asserções intactas (RV3-16);
- `Runnable` à mão que escreve `access` sem `writes_access`: `Denied` para pessoa, agente e `System`; **S-M6:** `Runnable` à mão com `agents: Confirm` e `writes_access` não vazio (o que a macro recusa): `Denied` para o agente em toda entrada;
- `HandlerRun` à mão: `dead` `call_structural`; os trybuild `handler_access_*` sem mudança.

| Pronto quando | Como verificar |
|---|---|
| sintaxe e recusas | trybuild, um caso por linha das tabelas 3.1 a 3.5, com `.stderr` real no PR |
| `.stderr` e fixtures sob CODEOWNERS editados | listados no PR, um a um, com o motivo (RV4-16) |
| as duas bases | snapshot das policies da base com os **dois** textos; teste de `execute` intacto; teste S-B1 |
| `explain` | snapshot do bank |
| prova por mutação | sem a recusa de `agents: allow` estrutural, sem a transitividade, sem a barreira de `access_writes`, com `or_insert` no lugar do `insert` do `via`: um teste cai. **S-N1:** usar o conjunto da confirmação (de `forbids` ou de `agent_forbids`) em `Direct`, ou relaxar `callable` (deixar `Confirm` passar em `Direct`), derruba `an_agent_never_creates_structural_links` **e** o teste de `execute` de agente em `agents: confirm` |
| desenho | §3.1, §4, §7 e §12.1 no mesmo PR (R30) |
| doc pública | `Agents`, `Entry` (com a frase de que `Proposal` e `Confirmed` são do executor), `authorize_entry` e as outras `*_entry`, `base_text_entry`, `CONFIRMED_BY` (com a frase "only `context has confirmed_by` says a person confirmed it"), `define_operation!` (`agents:` omitido = `never`, `writes_access`) |
| verificação padrão e exemplos | duas vezes; bank e sales compilam e passam o `base check` |

### C2a3 — Executor

**Entrega:** os métodos de 2.2 e os tipos de 2.3; `ExecError` (2.4); tetos (por representado, cargo pelo id); cancelamentos (delegação, identidade, cargo, catálogo no GET); a vista com `display`, `self`, Person, identidades (`iss` e `sub`, RV4-10) e caracteres suspeitos; acesso atual exigido no GET, no confirm e no reject; lista com `MAX_CONFIRMATIONS_SCAN`; amarra do step-up na biblioteca (D-0192); Events (4.7); `examples/bank/tests/execution.rs` (agente chama `appoint` → `Pending` sem mudança; `confirmation` mostra o conteúdo e o `display_hash`; a pessoa confirma; rejeitar; alvo mudado); desenho §4.1 (proposta, versões, hashes, autoridade, Events) e §12.1 (recusa no executor, entrada própria, step-up preso).

**Testes de ataque (antes):** a lista do C2a do plano, menos o da RV3-7 (vai ao C4, D-0190, D-0209), o de `allocate` (pendência, D-0194) e o do rótulo do `iss` (vai ao C2b, D-0203), mais: "vê A, vê B, step-up, confirma A" = `StepUpRequired`; "GET, step-up, GET, confirm" passa; dez `confirm` concorrentes com o mesmo `auth_time`, um passa; conjunto travado diferente no confirm = `Conflict`; **S-I3:** a pessoa perde o grant (ou uma policy da raiz passa a negar) num Object da vista entre a proposta e o GET: `NotFound` idêntico em bytes ao de id inexistente, e o mesmo no confirm e no reject; **catálogo mudado no GET:** `NotFound` e a confirmação `cancelled` (`catalog_changed`) com Event; **cargo:** dois agentes do mesmo cargo somam no teto do cargo representado (51ª pendente, 121ª proposta, 61ª criada pelo id do cargo); a Operation confirmada com `forbid` da raiz por `via == "direct"` é negada no confirm (`failed`, `denied`); **S-N5:** o principal de `Entry::Confirmed(p)`, `confirmations.confirmed_by` e o campo `aprumo.confirmed_by` do Event da Operation coincidem (uma asserção no mesmo teste); `propose_once` repetido devolve o mesmo `Pending`; lista: candidatas invisíveis na frente não aparecem, a página vazia traz `next` e a seguinte continua, e o `next` só sai selado; lista × GET (proptest, R21, sem caso excluído).

| Pronto quando | Como verificar |
|---|---|
| API de 2.2 a 2.4 | doc pública, testes acima, dois revisores |
| ordem das recusas | um teste por linha da tabela de 2.2 (com `Unauthenticated` em todos os métodos), com o caso anterior e o seguinte |
| tetos com o corpo fixo | 51ª pendente, 61ª criada (dois agentes da pessoa), 201ª do cargo, proposta N+1 depois de N `Conflict`, os mesmos por cargo representado |
| lista × GET | proptest, sem caso excluído |
| prova por mutação | uma por guarda nova (lista no PR), inclusive sem o acesso atual no GET e sem a recomparação do `op_hash` no GET |
| `.stderr` e fixtures sob CODEOWNERS editados | listados no PR, um a um, com o motivo (RV4-16) |
| desenho | §4.1 e §12.1 no mesmo PR (R30) |
| doc pública | cada método e tipo de 2.2 a 2.5; a doc de `ConfirmationView::shown_at` traz o padrão de teste do step-up (`shown_at + 1 s`) |
| verificação padrão | duas vezes seguidas |
| exemplo | `examples/bank/tests/execution.rs` com o roteiro acima |

---

## 7. Perguntas diretas aos revisores

- **P1 (segurança, D-0195; respondida na rodada 1):** a primeira versão (`via = "confirmation"` num `unless` do `forbid`) foi recusada (S-B1): uma policy da raiz com `when { context.via == "direct" }` deixaria de valer na chamada confirmada. Agora a isenção é da base, por entrada (`authz::Entry`), em dois conjuntos compilados; a raiz vê a mesma coisa nas duas portas (`via == "direct"`, mais `confirmed_by` na confirmada). Para `execute` e handlers, o conjunto é o de hoje. Conferir no PR do C2a2 o texto dos dois conjuntos no snapshot.
- **P2 (formato, D-0177/D-0178):** `objects.version` nula na criação (não 0 nem 1); `UPDATE OF from_id` também incrementa; o executor sobe a trava do `from` para `Update`. Custo aceitável?
- **P3 (formato, D-0180):** "pendente" = viva na regra de DELETE (L1).
- **P4 (API, D-0186/D-0187):** `propose` devolve `Done` para quem não é agente e para `agents: allow` (um ponto de entrada para o transporte); `Proposal::Pending` também `#[non_exhaustive]`.
- **P5 (segurança, D-0192):** a regra exata da "última vista antes de `auth_time`" (abaixo), já no C2a.
- **P6 (formato, D-0184/D-0185):** a declaração entra no hash pelas metas, não pelo texto do `apply`; o confirm compara também o **conjunto** de Objects travados.

**Regra do step-up preso (D-0192), em segundos inteiros, `T = auth_time`:** existe a vista `v = (C, pessoa, display_hash enviado)` com `floor(v.shown_at) < T`; e, com `c = v.last_shown_at` se `floor(v.last_shown_at) < T`, senão `c = v.shown_at`, não existe vista da mesma pessoa de **outra** confirmação `D` com `floor(D.last_shown_at) < T` e `D.last_shown_at > c`; e `T > floor(C.created_at)`; e o consumo `UPDATE confirmation_step_ups ... WHERE last_step_up IS NULL OR last_step_up < T RETURNING` devolve a linha (antes, `INSERT ... ON CONFLICT DO NOTHING`). Resíduo (Known limits, RV4-7): uma vista posterior a `T` sobrescreve `last_shown_at`, então um script hostil na própria UI que reabre as duas depois do step-up escapa da regra; fecha só com RAR. Também para o Known limits (S-M12): `confirmation_step_ups` é por raiz (a pessoa é um principal da raiz), então o mesmo `auth_time` do IdP pode confirmar uma confirmação **em cada raiz** onde a pessoa existe.
