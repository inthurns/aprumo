-- Outbox, índice de trabalho e papéis de worker (plano 0.3, R1b: D2, RV-17,
-- RV-20, RV-21, RV-26; desenho B1).
--
-- outbox: uma linha por (Event, handler) cujo `on` casa (RV-23), gravada
-- pelo executor na mesma transação da Operation. O worker arrenda uma linha
-- por vez (lease_id, leased_until) e roda o handler numa transação só.
--
-- work_index: uma linha por raiz com o contador de pendentes e o próximo
-- vencimento, sem conteúdo (RV-21). É o que o worker lê sem app.root para
-- descobrir raízes, e só as da sua partição.
--
-- Papéis: aprumo_worker (grupo, NOLOGIN) e um aprumo_worker_<n> por partição
-- (LOGIN), nenhum com BYPASSRLS. O grupo é membro de aprumo_app (o worker
-- roda Operations como o app), com SET FALSE em toda a cadeia: um worker
-- nunca troca de papel para aprumo_app nem para o grupo, então a policy restritiva
-- de partição sempre vale para ele.

-- O número de partições é a constante PARTITION_COUNT de aprumo-postgres
-- (worker.rs): os dois mudam juntos, numa migração nova.
CREATE FUNCTION aprumo.partition_of(root uuid) RETURNS integer
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE SET search_path = pg_catalog AS $$
    -- Os 8 primeiros bytes de sha256(uuid_send(root)), inteiro sem sinal
    -- big-endian (numeric: nunca negativo), mod 4. Nunca hashtext.
    SELECT (sum(get_byte(h, i)::numeric * (256::numeric ^ (7 - i))) % 4)::integer
    FROM (SELECT sha256(uuid_send(root)) AS h) AS digest, generate_series(0, 7) AS i
$$;
ALTER FUNCTION aprumo.partition_of(uuid) OWNER TO aprumo_owner;

-- A partição do papel corrente: n para aprumo_worker_<n>, nulo para
-- qualquer outro (a policy restritiva então não deixa ver nada).
CREATE FUNCTION aprumo.worker_partition() RETURNS integer
    LANGUAGE sql STABLE PARALLEL SAFE SET search_path = pg_catalog AS $$
    SELECT substring(current_user::text FROM '^aprumo_worker_([0-9]{1,4})$')::integer
$$;
ALTER FUNCTION aprumo.worker_partition() OWNER TO aprumo_owner;

-- Papéis, criados se faltarem e com atributos impostos (como na 0001).
DO $$
BEGIN
    CREATE ROLE aprumo_worker;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;
DO $$
BEGIN
    CREATE ROLE aprumo_worker_0;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;
DO $$
BEGIN
    CREATE ROLE aprumo_worker_1;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;
DO $$
BEGIN
    CREATE ROLE aprumo_worker_2;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;
DO $$
BEGIN
    CREATE ROLE aprumo_worker_3;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;

ALTER ROLE aprumo_worker NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
ALTER ROLE aprumo_worker_0 LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
ALTER ROLE aprumo_worker_1 LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
ALTER ROLE aprumo_worker_2 LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
ALTER ROLE aprumo_worker_3 LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;

ALTER ROLE aprumo_worker RESET ALL;
ALTER ROLE aprumo_worker_0 RESET ALL;
ALTER ROLE aprumo_worker_1 RESET ALL;
ALTER ROLE aprumo_worker_2 RESET ALL;
ALTER ROLE aprumo_worker_3 RESET ALL;
DO $$
BEGIN
    EXECUTE format('ALTER ROLE aprumo_worker IN DATABASE %I RESET ALL', current_database());
    EXECUTE format('ALTER ROLE aprumo_worker_0 IN DATABASE %I RESET ALL', current_database());
    EXECUTE format('ALTER ROLE aprumo_worker_1 IN DATABASE %I RESET ALL', current_database());
    EXECUTE format('ALTER ROLE aprumo_worker_2 IN DATABASE %I RESET ALL', current_database());
    EXECUTE format('ALTER ROLE aprumo_worker_3 IN DATABASE %I RESET ALL', current_database());
END $$;

-- Nenhuma pertença herdada de antes: os papéis de worker não pertencem a
-- nada nem têm membros, salvo as três concessões abaixo.
DO $$
DECLARE
    grant_row record;
BEGIN
    FOR grant_row IN
        SELECT g.rolname AS role_name, m.rolname AS member_name, c.rolname AS grantor_name
        FROM pg_auth_members a
        JOIN pg_roles g ON g.oid = a.roleid
        JOIN pg_roles m ON m.oid = a.member
        JOIN pg_roles c ON c.oid = a.grantor
        WHERE m.rolname IN ('aprumo_worker', 'aprumo_worker_0', 'aprumo_worker_1',
                            'aprumo_worker_2', 'aprumo_worker_3')
           OR g.rolname IN ('aprumo_worker', 'aprumo_worker_0', 'aprumo_worker_1',
                            'aprumo_worker_2', 'aprumo_worker_3')
    LOOP
        RAISE NOTICE 'aprumo: revoking % from % (granted by %)',
            grant_row.role_name, grant_row.member_name, grant_row.grantor_name;
        EXECUTE format('REVOKE %I FROM %I GRANTED BY %I CASCADE',
                       grant_row.role_name, grant_row.member_name, grant_row.grantor_name);
    END LOOP;
END $$;

GRANT aprumo_app TO aprumo_worker WITH INHERIT TRUE, SET FALSE;
GRANT aprumo_worker TO aprumo_worker_0 WITH INHERIT TRUE, SET FALSE;
GRANT aprumo_worker TO aprumo_worker_1 WITH INHERIT TRUE, SET FALSE;
GRANT aprumo_worker TO aprumo_worker_2 WITH INHERIT TRUE, SET FALSE;
GRANT aprumo_worker TO aprumo_worker_3 WITH INHERIT TRUE, SET FALSE;

-- Os mesmos prazos do app (B1): cada transação do worker dura até 5 s.
ALTER ROLE aprumo_worker_0 SET transaction_timeout = '5s';
ALTER ROLE aprumo_worker_0 SET idle_in_transaction_session_timeout = '5s';
ALTER ROLE aprumo_worker_1 SET transaction_timeout = '5s';
ALTER ROLE aprumo_worker_1 SET idle_in_transaction_session_timeout = '5s';
ALTER ROLE aprumo_worker_2 SET transaction_timeout = '5s';
ALTER ROLE aprumo_worker_2 SET idle_in_transaction_session_timeout = '5s';
ALTER ROLE aprumo_worker_3 SET transaction_timeout = '5s';
ALTER ROLE aprumo_worker_3 SET idle_in_transaction_session_timeout = '5s';

CREATE TABLE aprumo.outbox (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    id uuid NOT NULL,
    -- O Event que acordou o handler (nulo só para Tick, no R2).
    event_seq bigint,
    tick_at timestamptz,
    -- O tipo do Event e o Object dele (o `self` do handler): referências,
    -- nunca valores.
    kind text NOT NULL CHECK (length(kind) BETWEEN 1 AND 255),
    subject uuid,
    handler text NOT NULL CHECK (length(handler) BETWEEN 1 AND 255),
    state text NOT NULL CHECK (state IN ('pending', 'done', 'skipped', 'dead')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    due_at timestamptz NOT NULL,
    leased_until timestamptz,
    lease_id uuid,
    depth integer NOT NULL CHECK (depth >= 1),
    authority_snapshot jsonb CHECK (authority_snapshot IS NULL OR authority_snapshot ->> 'v' = '1'),
    confirmed_set jsonb CHECK (confirmed_set IS NULL OR confirmed_set ? 'v'),
    -- Código do motivo de `dead` ou `skipped` (nunca valores).
    reason text CHECK (length(reason) BETWEEN 1 AND 64),
    -- Quando deixou de ser `pending` (para OUTBOX_RETENTION).
    finished_at timestamptz,
    PRIMARY KEY (root, id),
    FOREIGN KEY (root, event_seq) REFERENCES aprumo.events (root, seq),
    CHECK ((event_seq IS NULL) <> (tick_at IS NULL)),
    CHECK ((state = 'pending') = (finished_at IS NULL))
);
CREATE INDEX outbox_pending ON aprumo.outbox (root, due_at, id) WHERE state = 'pending';
CREATE INDEX outbox_finished ON aprumo.outbox (root, finished_at) WHERE state IN ('done', 'skipped');

CREATE TABLE aprumo.work_index (
    root uuid NOT NULL PRIMARY KEY REFERENCES aprumo.roots (id),
    partition integer NOT NULL GENERATED ALWAYS AS (aprumo.partition_of(root)) STORED,
    next_due timestamptz,
    pending bigint NOT NULL DEFAULT 0 CHECK (pending >= 0)
);
CREATE INDEX work_index_due ON aprumo.work_index (partition, next_due) WHERE pending > 0;

ALTER TABLE aprumo.outbox OWNER TO aprumo_owner;
ALTER TABLE aprumo.work_index OWNER TO aprumo_owner;

ALTER TABLE aprumo.outbox ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.outbox FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.outbox
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.work_index ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.work_index FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.work_index
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);
-- Só leitura, sem app.root, e só a própria partição (a restritiva abaixo
-- vale junto).
CREATE POLICY worker_discovery ON aprumo.work_index FOR SELECT TO aprumo_worker
    USING (partition = (SELECT aprumo.worker_partition()));

GRANT SELECT, INSERT, UPDATE ON aprumo.outbox TO aprumo_app;
GRANT SELECT, INSERT, UPDATE ON aprumo.work_index TO aprumo_app;
-- A retenção (OUTBOX_RETENTION) apaga linhas `done` e `skipped` antigas.
GRANT SELECT, DELETE ON aprumo.outbox TO aprumo_shredder;

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.outbox
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.work_index
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.outbox
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.work_index
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

-- Partição em toda tabela de raiz (RV-21): para os papéis de worker, além
-- de app.root, a raiz precisa ser da sua partição. Restritiva: soma-se às
-- permissivas, nunca as substitui. Um worker comprometido não alcança raiz
-- de outra partição nem com app.root dela.
-- Confere a partição do app.root, não a de cada linha: a permissiva já
-- exige root = app.root, então é o mesmo, e os subselects viram InitPlan,
-- calculados uma vez por consulta (por linha, o SHA-256 custava ~20 µs em
-- cada linha lida). Sem app.root, nada passa (partition_of é STRICT).
CREATE POLICY worker_partition ON aprumo.roots AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.objects AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.links AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.events AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.event_values AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.event_commitments AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.erasures AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.identities AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.idempotency AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.dimension_changes AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.aggregate_queries AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.outbox AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));
CREATE POLICY worker_partition ON aprumo.work_index AS RESTRICTIVE TO aprumo_worker
    USING (partition = (SELECT aprumo.worker_partition()))
    WITH CHECK (partition = (SELECT aprumo.worker_partition()));

-- Vetor fixo (o mesmo do teste em Rust, `partition_of_matches_the_vector`):
-- a função não muda por engano. 0x0b: 8 bytes acima de 2^63 (sem sinal).
DO $$
BEGIN
    IF aprumo.partition_of('00000000-0000-0000-0000-000000000000') <> 1
       OR aprumo.partition_of('00000000-0000-0000-0000-00000000000a') <> 3
       OR aprumo.partition_of('00000000-0000-0000-0000-00000000000b') <> 0
       OR aprumo.partition_of('00000000-0000-0000-0000-00000000000e') <> 2
       OR aprumo.partition_of('ffffffff-ffff-ffff-ffff-ffffffffffff') <> 1 THEN
        RAISE EXCEPTION 'aprumo: partition_of does not match its fixed vector';
    END IF;
END $$;
