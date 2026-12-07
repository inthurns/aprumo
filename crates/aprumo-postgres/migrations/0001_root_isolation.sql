-- Isolamento por raiz (desenho B1).
--
-- Roda como superusuário (cria papéis), dentro da transação do migrador.
-- Toda tabela de raiz: dona aprumo_owner, FORCE ROW LEVEL SECURITY, policy
-- por app.root em USING e WITH CHECK, FKs e unique sempre com a raiz.

-- Papéis. São do cluster: criados se faltarem e, existindo ou não, têm os
-- atributos impostos aqui (um papel pré-existente com BYPASSRLS é corrigido).
DO $$
BEGIN
    CREATE ROLE aprumo_owner;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;
DO $$
BEGIN
    CREATE ROLE aprumo_app;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;
DO $$
BEGIN
    CREATE ROLE aprumo_shredder;
EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
END $$;

ALTER ROLE aprumo_owner NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
ALTER ROLE aprumo_app LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
ALTER ROLE aprumo_shredder LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;

-- Configurações por papel herdadas de antes (ex.: session_replication_role
-- = replica desligaria triggers e FKs) são apagadas; as nossas vêm abaixo.
ALTER ROLE aprumo_owner RESET ALL;
ALTER ROLE aprumo_app RESET ALL;
ALTER ROLE aprumo_shredder RESET ALL;
-- Também as configurações por papel nesta base (ALTER ROLE ... IN DATABASE),
-- que valem antes das do papel.
DO $$
BEGIN
    EXECUTE format('ALTER ROLE aprumo_owner IN DATABASE %I RESET ALL', current_database());
    EXECUTE format('ALTER ROLE aprumo_app IN DATABASE %I RESET ALL', current_database());
    EXECUTE format('ALTER ROLE aprumo_shredder IN DATABASE %I RESET ALL', current_database());
END $$;

-- Os papéis da base não pertencem a nenhum papel, e ninguém pertence a
-- aprumo_owner (um membro poderia desligar o RLS das tabelas). Desde o
-- Postgres 16 cada concessão tem seu concedente, então cada uma é revogada
-- em nome de quem a concedeu.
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
        WHERE m.rolname IN ('aprumo_owner', 'aprumo_app', 'aprumo_shredder')
           OR g.rolname = 'aprumo_owner'
    LOOP
        -- CASCADE também revoga o que foi concedido com base nessa concessão,
        -- inclusive a papéis de fora; cada revogação fica registrada.
        RAISE NOTICE 'aprumo: revoking % from % (granted by %)',
            grant_row.role_name, grant_row.member_name, grant_row.grantor_name;
        EXECUTE format('REVOKE %I FROM %I GRANTED BY %I CASCADE',
                       grant_row.role_name, grant_row.member_name, grant_row.grantor_name);
    END LOOP;
END $$;

-- Nenhuma transação longa (B1): os dois prazos valem por sessão desses papéis.
ALTER ROLE aprumo_app SET transaction_timeout = '5s';
ALTER ROLE aprumo_app SET idle_in_transaction_session_timeout = '5s';
ALTER ROLE aprumo_shredder SET transaction_timeout = '5s';
ALTER ROLE aprumo_shredder SET idle_in_transaction_session_timeout = '5s';

ALTER SCHEMA aprumo OWNER TO aprumo_owner;
ALTER TABLE aprumo.migrations OWNER TO aprumo_owner;
REVOKE ALL ON SCHEMA aprumo FROM PUBLIC;
GRANT USAGE ON SCHEMA aprumo TO aprumo_app, aprumo_shredder;

-- Tabelas de raiz.
CREATE TABLE aprumo.roots (
    id uuid PRIMARY KEY
);

CREATE TABLE aprumo.objects (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    id uuid NOT NULL,
    type text NOT NULL,
    parent uuid,
    attrs jsonb NOT NULL DEFAULT '{}',
    PRIMARY KEY (root, id),
    FOREIGN KEY (root, parent) REFERENCES aprumo.objects (root, id)
);

CREATE TABLE aprumo.links (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    id uuid NOT NULL,
    type text NOT NULL,
    from_id uuid NOT NULL,
    to_id uuid NOT NULL,
    attrs jsonb NOT NULL DEFAULT '{}',
    PRIMARY KEY (root, id),
    FOREIGN KEY (root, from_id) REFERENCES aprumo.objects (root, id),
    FOREIGN KEY (root, to_id) REFERENCES aprumo.objects (root, id)
);

CREATE TABLE aprumo.events (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    seq bigint NOT NULL CHECK (seq > 0),
    kind text NOT NULL,
    PRIMARY KEY (root, seq)
);

-- Valor e sal de cada campo de Event, redigíveis juntos (desenho §1.4).
CREATE TABLE aprumo.event_values (
    root uuid NOT NULL,
    seq bigint NOT NULL,
    field text NOT NULL,
    salt bytea NOT NULL CHECK (octet_length(salt) = 16),
    value bytea NOT NULL,
    PRIMARY KEY (root, seq, field),
    FOREIGN KEY (root, seq) REFERENCES aprumo.events (root, seq)
);

ALTER TABLE aprumo.roots OWNER TO aprumo_owner;
ALTER TABLE aprumo.objects OWNER TO aprumo_owner;
ALTER TABLE aprumo.links OWNER TO aprumo_owner;
ALTER TABLE aprumo.events OWNER TO aprumo_owner;
ALTER TABLE aprumo.event_values OWNER TO aprumo_owner;

-- RLS: sem app.root (ou vazio) nada é visível nem gravável.
ALTER TABLE aprumo.roots ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.roots FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.roots
    USING (id = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (id = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.objects ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.objects FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.objects
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.links ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.links FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.links
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.events ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.events FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.events
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.event_values ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.event_values FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.event_values
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

-- Grants: o mínimo de cada papel. events e event_values sem UPDATE/DELETE
-- para o app; só o shredder apaga valores.
GRANT SELECT, INSERT ON aprumo.roots TO aprumo_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON aprumo.objects TO aprumo_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON aprumo.links TO aprumo_app;
GRANT SELECT, INSERT ON aprumo.events TO aprumo_app;
GRANT SELECT, INSERT ON aprumo.event_values TO aprumo_app;
GRANT SELECT, DELETE ON aprumo.event_values TO aprumo_shredder;

-- Append-only, também contra o dono e o superusuário: events nunca muda;
-- event_values só perde linhas, e só pelo shredder. SQLSTATE AP002.
CREATE FUNCTION aprumo.refuse_change() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_TABLE_NAME = 'event_values' AND TG_OP = 'DELETE' AND current_user = 'aprumo_shredder' THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'aprumo: % is append-only', TG_TABLE_NAME USING ERRCODE = 'AP002';
END $$;
ALTER FUNCTION aprumo.refuse_change() OWNER TO aprumo_owner;

CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON aprumo.events
    FOR EACH ROW EXECUTE FUNCTION aprumo.refuse_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON aprumo.events
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.refuse_change();
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON aprumo.event_values
    FOR EACH ROW EXECUTE FUNCTION aprumo.refuse_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON aprumo.event_values
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.refuse_change();

-- Uma transação escreve numa raiz só: a primeira escrita guarda a raiz em
-- aprumo.tx_root (local à transação) e qualquer escrita noutra raiz falha na
-- hora. Não é adiável: tornar as constraints imediatas não a contorna.
-- SQLSTATE AP001.
CREATE FUNCTION aprumo.one_root_per_transaction() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
DECLARE
    written uuid;
    first_root uuid;
BEGIN
    IF TG_OP = 'DELETE' THEN
        written := (to_jsonb(OLD) ->> TG_ARGV[0])::uuid;
    ELSE
        written := (to_jsonb(NEW) ->> TG_ARGV[0])::uuid;
    END IF;
    first_root := nullif(current_setting('aprumo.tx_root', true), '')::uuid;
    IF first_root IS NULL THEN
        PERFORM set_config('aprumo.tx_root', written::text, true);
    ELSIF first_root <> written THEN
        RAISE EXCEPTION 'aprumo: one transaction wrote to two roots' USING ERRCODE = 'AP001';
    END IF;
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.one_root_per_transaction() OWNER TO aprumo_owner;

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.roots
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('id');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.objects
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.links
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.events
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.event_values
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');

-- app.root não pode mudar no meio da transação: no commit, toda linha
-- escrita precisa pertencer ao app.root vigente. SQLSTATE AP001.
-- TG_ARGV[0] é a coluna da raiz (id em roots, root nas demais).
CREATE FUNCTION aprumo.root_unchanged() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
DECLARE
    written uuid;
BEGIN
    IF TG_OP = 'DELETE' THEN
        written := (to_jsonb(OLD) ->> TG_ARGV[0])::uuid;
    ELSE
        written := (to_jsonb(NEW) ->> TG_ARGV[0])::uuid;
    END IF;
    IF written IS DISTINCT FROM nullif(current_setting('app.root', true), '')::uuid THEN
        RAISE EXCEPTION 'aprumo: app.root changed during the transaction' USING ERRCODE = 'AP001';
    END IF;
    RETURN NULL;
END $$;
ALTER FUNCTION aprumo.root_unchanged() OWNER TO aprumo_owner;

CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.roots
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('id');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.objects
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.links
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.events
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.event_values
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
