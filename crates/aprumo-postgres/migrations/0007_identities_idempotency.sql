-- Identidades (desenho §12.1) e idempotência (desenho §11).
--
-- identities: (iss, sub) de um provedor ligado a um principal da raiz, único
-- na raiz. O tipo do principal vem do Object `aprumo.Principal`, nunca do
-- token. Ligar e desligar são passos estruturais da base (com Event).
--
-- idempotency: uma linha por (raiz, ator, Operation, chave), gravada na
-- mesma transação da Operation, só com o hash do corpo e os ids da
-- resposta. O app insere e atualiza; só o shredder apaga as vencidas.
CREATE TABLE aprumo.identities (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    iss text NOT NULL CHECK (length(iss) BETWEEN 1 AND 255),
    sub text NOT NULL CHECK (length(sub) BETWEEN 1 AND 255),
    principal uuid NOT NULL,
    PRIMARY KEY (root, iss, sub),
    FOREIGN KEY (root, principal) REFERENCES aprumo.objects (root, id)
);

CREATE TABLE aprumo.idempotency (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    actor_kind text NOT NULL,
    actor uuid NOT NULL,
    -- Em nome de quem o ator age ('' quando age por si; 'person:<id>' ou
    -- 'role:<id>' para um agente): a mesma chave de um agente por duas
    -- pessoas são chamadas diferentes.
    on_behalf_of text NOT NULL,
    operation text NOT NULL,
    key text NOT NULL CHECK (length(key) BETWEEN 1 AND 255),
    body_hash bytea NOT NULL CHECK (octet_length(body_hash) = 32),
    -- O `self` da chamada (nulo na criação): a mesma chave e corpo sobre
    -- outro Object é reuso, não repetição.
    target uuid,
    event bigint,
    created uuid,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (root, actor_kind, actor, on_behalf_of, operation, key)
);

ALTER TABLE aprumo.identities OWNER TO aprumo_owner;
ALTER TABLE aprumo.idempotency OWNER TO aprumo_owner;

ALTER TABLE aprumo.identities ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.identities FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.identities
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

ALTER TABLE aprumo.idempotency ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.idempotency FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.idempotency
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);

GRANT SELECT, INSERT, DELETE ON aprumo.identities TO aprumo_app;
GRANT SELECT, INSERT, UPDATE ON aprumo.idempotency TO aprumo_app;
GRANT SELECT, DELETE ON aprumo.idempotency TO aprumo_shredder;

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.identities
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.idempotency
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.identities
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.idempotency
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');
