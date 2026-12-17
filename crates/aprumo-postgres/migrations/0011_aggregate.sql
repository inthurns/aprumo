-- Agregados (plan-leitura L4).
--
-- dimension_changes: cada mudança de uma dimensão de algum `aggregate` (ou
-- do Link titular) depois da criação do Object, gravada pelo executor na
-- mesma transação da escrita. O valor que vale num agregado consultado em
-- `t` é o atual, salvo mudança com `changed_at > t - grace`: aí vale o
-- `old_value` da mais antiga delas (carência, decisão do dono 11). Para o
-- app é só acréscimo; o `changed_at` é sempre o do banco.
--
-- aggregate_queries: consultas de agregado por pessoa e hora cheia, para o
-- teto `MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR` (a pessoa e os agentes
-- dela somam juntos). Incrementado com INSERT ... ON CONFLICT na mesma
-- transação da consulta.
CREATE TABLE aprumo.dimension_changes (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    object_id uuid NOT NULL,
    attr text NOT NULL CHECK (length(attr) BETWEEN 1 AND 255),
    old_value jsonb,
    new_value jsonb,
    changed_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    FOREIGN KEY (root, object_id) REFERENCES aprumo.objects (root, id)
);
CREATE INDEX dimension_changes_lookup
    ON aprumo.dimension_changes (root, object_id, attr, changed_at);

CREATE TABLE aprumo.aggregate_queries (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    person uuid NOT NULL,
    window_start timestamptz NOT NULL,
    queries integer NOT NULL CHECK (queries >= 1),
    PRIMARY KEY (root, person, window_start),
    FOREIGN KEY (root, person) REFERENCES aprumo.objects (root, id)
);

ALTER TABLE aprumo.dimension_changes OWNER TO aprumo_owner;
ALTER TABLE aprumo.aggregate_queries OWNER TO aprumo_owner;

ALTER TABLE aprumo.dimension_changes ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.dimension_changes FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.dimension_changes
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.aggregate_queries ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.aggregate_queries FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.aggregate_queries
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

-- Só acréscimo para o app; o contador o app também atualiza.
GRANT SELECT, INSERT ON aprumo.dimension_changes TO aprumo_app;
GRANT SELECT, INSERT, UPDATE ON aprumo.aggregate_queries TO aprumo_app;

-- O `changed_at` é sempre o do banco: um valor vindo do cliente (para
-- antecipar o fim da carência) é recusado.
CREATE FUNCTION aprumo.changed_at_from_the_database() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.changed_at IS DISTINCT FROM statement_timestamp() THEN
        RAISE EXCEPTION 'changed_at is set by the database'
            USING ERRCODE = 'AP009';
    END IF;
    RETURN NEW;
END;
$$;
ALTER FUNCTION aprumo.changed_at_from_the_database() OWNER TO aprumo_owner;
CREATE TRIGGER changed_at_from_the_database BEFORE INSERT ON aprumo.dimension_changes
    FOR EACH ROW EXECUTE FUNCTION aprumo.changed_at_from_the_database();

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.dimension_changes
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.aggregate_queries
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.dimension_changes
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.aggregate_queries
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
