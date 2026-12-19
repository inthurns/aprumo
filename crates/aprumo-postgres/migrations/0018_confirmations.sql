-- Confirmação humana síncrona (plano 0.4, C2a; D-0176 a D-0217, D-0224). Migração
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
-- Retenção (sweep_confirmations).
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

ALTER TABLE aprumo.confirmation_views ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.confirmation_views FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.confirmation_views
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);
CREATE POLICY worker_partition ON aprumo.confirmation_views AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));

ALTER TABLE aprumo.confirmation_step_ups ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.confirmation_step_ups FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.confirmation_step_ups
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);
CREATE POLICY worker_partition ON aprumo.confirmation_step_ups AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));

ALTER TABLE aprumo.confirmation_counts ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.confirmation_counts FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.confirmation_counts
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);
CREATE POLICY worker_partition ON aprumo.confirmation_counts AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmations
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.confirmations
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmation_views
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.confirmation_views
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmation_step_ups
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.confirmation_step_ups
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.confirmation_counts
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.confirmation_counts
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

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
-- contagem (pelo início) pode sair. Uma função só, usada pelo INSERT, pelo
-- UPDATE e pelo DELETE dos gatilhos abaixo (D-0224).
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
-- funções não são SECURITY DEFINER): veem só a raiz do app.root, que o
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
