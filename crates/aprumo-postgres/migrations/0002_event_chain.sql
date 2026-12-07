-- Cadeia de Events (desenho §1.4, B4).
--
-- Cada Event guarda o cabeçalho e o hash da cadeia; cada campo, o
-- compromisso e os autores (cobertos pela cadeia) em event_commitments, e o
-- valor com o sal (apagáveis) em event_values. A lista de apagamento assinada fica em
-- erasures: um valor só pode ser apagado se a entrada já estiver lá.
--
-- Esta migração exige que events esteja vazia (colunas NOT NULL novas sem
-- padrão): Events anteriores não têm hash e não entram numa cadeia.

-- format_version: lido pelo verify, que recusa versões que não conhece.
-- on_behalf_of: humano delegante ou cargo dono (agente, handler system).
ALTER TABLE aprumo.events
    ADD COLUMN format_version smallint NOT NULL CHECK (format_version > 0),
    ADD COLUMN actor_kind text NOT NULL
        CHECK (actor_kind IN ('person', 'agent', 'integration', 'contact', 'system', 'external')),
    ADD COLUMN actor_id uuid NOT NULL,
    ADD COLUMN on_behalf_kind text CHECK (on_behalf_kind IN ('person', 'role')),
    ADD COLUMN on_behalf_id uuid,
    ADD COLUMN origin text NOT NULL
        CHECK (origin IN ('direct', 'by_agent', 'system', 'imported')),
    ADD COLUMN hash bytea NOT NULL CHECK (octet_length(hash) = 32),
    ADD CONSTRAINT on_behalf_complete CHECK ((on_behalf_kind IS NULL) = (on_behalf_id IS NULL));

-- Autores por campo, junto do compromisso e cobertos pelo hash; o verify
-- exige que venham ordenados e sem repetição.
CREATE TABLE aprumo.event_commitments (
    root uuid NOT NULL,
    seq bigint NOT NULL,
    field text NOT NULL,
    commitment bytea NOT NULL CHECK (octet_length(commitment) = 32),
    author_kinds text[] NOT NULL
        CHECK (author_kinds <@ ARRAY['person', 'agent', 'integration', 'contact', 'system', 'external']),
    author_ids uuid[] NOT NULL,
    CONSTRAINT authors_aligned CHECK (cardinality(author_kinds) = cardinality(author_ids)),
    -- Listas simples: uma dimensão e sem NULL.
    CONSTRAINT authors_flat CHECK (
        coalesce(array_length(author_kinds, 1), 0) = cardinality(author_kinds)
        AND coalesce(array_length(author_ids, 1), 0) = cardinality(author_ids)
        AND array_position(author_kinds, NULL) IS NULL
        AND array_position(author_ids, NULL) IS NULL
    ),
    PRIMARY KEY (root, seq, field),
    UNIQUE (root, seq, field, commitment),
    FOREIGN KEY (root, seq) REFERENCES aprumo.events (root, seq)
);

-- Todo valor guardado pertence a um compromisso.
ALTER TABLE aprumo.event_values
    ADD FOREIGN KEY (root, seq, field) REFERENCES aprumo.event_commitments (root, seq, field);

-- Lista de apagamento: cada entrada é assinada (Ed25519) sobre raiz,
-- sequência, campo e compromisso. A FK de quatro colunas prende a entrada ao
-- compromisso que a cadeia guarda. A assinatura é conferida pelo verify.
CREATE TABLE aprumo.erasures (
    root uuid NOT NULL,
    seq bigint NOT NULL,
    field text NOT NULL,
    commitment bytea NOT NULL,
    public_key bytea NOT NULL CHECK (octet_length(public_key) = 32),
    signature bytea NOT NULL CHECK (octet_length(signature) = 64),
    PRIMARY KEY (root, seq, field),
    FOREIGN KEY (root, seq, field, commitment)
        REFERENCES aprumo.event_commitments (root, seq, field, commitment)
);

ALTER TABLE aprumo.event_commitments OWNER TO aprumo_owner;
ALTER TABLE aprumo.erasures OWNER TO aprumo_owner;

ALTER TABLE aprumo.event_commitments ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.event_commitments FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.event_commitments
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.erasures ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.erasures FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.erasures
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

-- O app grava Events; só o shredder grava na lista (e apaga valores, M1).
GRANT SELECT, INSERT ON aprumo.event_commitments TO aprumo_app;
GRANT SELECT ON aprumo.erasures TO aprumo_app;
GRANT SELECT ON aprumo.event_commitments TO aprumo_shredder;
GRANT SELECT, INSERT ON aprumo.erasures TO aprumo_shredder;

-- Append-only para todos (refuse_change só abre exceção para apagar valores).
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON aprumo.event_commitments
    FOR EACH ROW EXECUTE FUNCTION aprumo.refuse_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON aprumo.event_commitments
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.refuse_change();
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON aprumo.erasures
    FOR EACH ROW EXECUTE FUNCTION aprumo.refuse_change();
CREATE TRIGGER append_only_truncate BEFORE TRUNCATE ON aprumo.erasures
    FOR EACH STATEMENT EXECUTE FUNCTION aprumo.refuse_change();

-- Uma raiz por transação e app.root inalterado até o commit (M1).
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.event_commitments
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.erasures
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.event_commitments
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.erasures
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

-- Cada redação entra na lista antes de executar: apagar um valor sem a
-- entrada correspondente falha. SQLSTATE AP003.
CREATE FUNCTION aprumo.require_erasure() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM aprumo.erasures e
        WHERE e.root = OLD.root AND e.seq = OLD.seq AND e.field = OLD.field
    ) THEN
        RAISE EXCEPTION 'aprumo: value erased without an erasure entry' USING ERRCODE = 'AP003';
    END IF;
    RETURN OLD;
END $$;
ALTER FUNCTION aprumo.require_erasure() OWNER TO aprumo_owner;

CREATE TRIGGER require_erasure BEFORE DELETE ON aprumo.event_values
    FOR EACH ROW EXECUTE FUNCTION aprumo.require_erasure();

-- Apagado é para sempre: um valor cujo campo está na lista não volta (nem o
-- mesmo, nem outro sob o mesmo compromisso). SQLSTATE AP004.
CREATE FUNCTION aprumo.refuse_erased_value() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM aprumo.erasures e
        WHERE e.root = NEW.root AND e.seq = NEW.seq AND e.field = NEW.field
    ) THEN
        RAISE EXCEPTION 'aprumo: field was erased' USING ERRCODE = 'AP004';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.refuse_erased_value() OWNER TO aprumo_owner;

CREATE TRIGGER refuse_erased_value BEFORE INSERT ON aprumo.event_values
    FOR EACH ROW EXECUTE FUNCTION aprumo.refuse_erased_value();
