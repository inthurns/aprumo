-- O caminho de cada Object pela cadeia de `parent` (ltree), para listar a
-- subárvore de um grant sem percorrê-la (plano de leitura, L2). Rótulos =
-- o id em 32 dígitos hex, sem hífens. Imutável como o `parent` (AP005): é
-- a subárvore de todo grant acima dele. SQLSTATE AP007.
CREATE EXTENSION IF NOT EXISTS ltree WITH SCHEMA aprumo;

ALTER TABLE aprumo.objects ADD COLUMN path aprumo.ltree;

-- Backfill direto (a 0.1 não tem bases grandes; o CHANGELOG avisa). Um
-- UPDATE em várias raízes de uma vez: as duas travas de raiz de `objects`
-- ficam desligadas só durante este comando, dentro desta transação.
ALTER TABLE aprumo.objects DISABLE TRIGGER one_root_per_transaction;
ALTER TABLE aprumo.objects DISABLE TRIGGER root_unchanged;
WITH RECURSIVE chain AS (
    SELECT root, id, aprumo.text2ltree(replace(id::text, '-', '')) AS path
    FROM aprumo.objects
    WHERE parent IS NULL
    UNION ALL
    SELECT o.root, o.id, chain.path OPERATOR(aprumo.||) aprumo.text2ltree(replace(o.id::text, '-', ''))
    FROM aprumo.objects o
    JOIN chain ON o.root = chain.root AND o.parent = chain.id
)
UPDATE aprumo.objects o SET path = chain.path
FROM chain WHERE o.root = chain.root AND o.id = chain.id;
ALTER TABLE aprumo.objects ENABLE TRIGGER root_unchanged;
ALTER TABLE aprumo.objects ENABLE TRIGGER one_root_per_transaction;

ALTER TABLE aprumo.objects ALTER COLUMN path SET NOT NULL;
-- Só o caminho: a RLS já restringe à raiz, e os ids são únicos.
CREATE INDEX objects_path ON aprumo.objects USING gist (path);

-- Na criação: o caminho do pai mais o próprio id (o app não o escolhe).
CREATE FUNCTION aprumo.object_path() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, aprumo AS $$
DECLARE
    own aprumo.ltree := aprumo.text2ltree(replace(NEW.id::text, '-', ''));
BEGIN
    IF NEW.parent IS NULL THEN
        NEW.path := own;
        RETURN NEW;
    END IF;
    SELECT p.path OPERATOR(aprumo.||) own INTO NEW.path
    FROM aprumo.objects p
    WHERE p.root = NEW.root AND p.id = NEW.parent;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.object_path() OWNER TO aprumo_owner;

CREATE TRIGGER object_path BEFORE INSERT ON aprumo.objects
    FOR EACH ROW EXECUTE FUNCTION aprumo.object_path();

CREATE FUNCTION aprumo.object_path_kept() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, aprumo AS $$
BEGIN
    IF NEW.path IS DISTINCT FROM OLD.path THEN
        RAISE EXCEPTION 'aprumo: an Object''s path never changes' USING ERRCODE = 'AP007';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.object_path_kept() OWNER TO aprumo_owner;

CREATE TRIGGER object_path_kept BEFORE UPDATE OF path ON aprumo.objects
    FOR EACH ROW EXECUTE FUNCTION aprumo.object_path_kept();
