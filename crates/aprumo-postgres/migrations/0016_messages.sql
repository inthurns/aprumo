-- Mensagens de `deliver` (plano 0.3, R3: D9, RV-33; D-0088). Migração nova
-- (R10): nenhuma anterior muda. Nenhuma tabela nova: a mensagem é um Object
-- da base (`aprumo.Message`, sem pai) com dois Links da base,
-- `aprumo.MessageTo` (para a pessoa) e `aprumo.MessageAbout` (para o
-- Object de que trata). A FK composta (root, id) dos Links já impede um
-- destinatário em outra raiz; os gatilhos abaixo são a defesa em
-- profundidade do que o executor garante:
--
-- * só o worker (`aprumo_worker_<n>`) cria mensagens e os seus Links: o
--   app nunca forja uma (SQLSTATE AP010);
-- * uma mensagem nasce não lida e não arquivada, sem pai, com `kind` (o
--   handler) texto e `fields` uma lista de textos; depois, só `read` e
--   `archived` mudam, e só de false para true; o resto (o id, o pai, o
--   tipo, o handler, os campos, a proveniência) nunca (AP010);
-- * `aprumo.MessageTo` sai de uma mensagem para uma pessoa da raiz, uma
--   por mensagem; `aprumo.MessageAbout` sai de uma mensagem, uma por
--   mensagem; nenhum dos dois muda nem é apagado (AP011).
--
-- Um índice parcial lê a caixa de uma pessoa em ordem, sem ordenar todas
-- as suas mensagens (revisão R3-5). Ele não é criado aqui: `CREATE INDEX`
-- leria todo `aprumo.links` dentro da transação das migrações, segurando as
-- escritas; `migrate()` o cria depois do commit, `CONCURRENTLY` (I4 da
-- revisão final da 0.3).
--
-- Sem backfill: nenhuma linha antiga é mensagem.

CREATE FUNCTION aprumo.message_written() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
DECLARE
    kept_old jsonb;
    kept_new jsonb;
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF aprumo.worker_partition() IS NULL THEN
            RAISE EXCEPTION 'aprumo: only the worker writes an aprumo.Message' USING ERRCODE = 'AP010';
        END IF;
        IF NEW.parent IS NOT NULL
           OR NEW.attrs -> 'read' IS DISTINCT FROM 'false'::jsonb
           OR NEW.attrs -> 'archived' IS DISTINCT FROM 'false'::jsonb THEN
            RAISE EXCEPTION 'aprumo: an aprumo.Message is born unread, not archived, with no parent'
                USING ERRCODE = 'AP010';
        END IF;
        IF jsonb_typeof(NEW.attrs -> 'kind') IS DISTINCT FROM 'string'
           OR jsonb_typeof(NEW.attrs -> 'fields') IS DISTINCT FROM 'array'
           OR EXISTS (SELECT 1 FROM jsonb_array_elements(NEW.attrs -> 'fields') f
                      WHERE jsonb_typeof(f) IS DISTINCT FROM 'string') THEN
            RAISE EXCEPTION 'aprumo: an aprumo.Message has a text kind and a list of text fields'
                USING ERRCODE = 'AP010';
        END IF;
        RETURN NEW;
    END IF;
    IF NEW.type IS DISTINCT FROM OLD.type OR NEW.attr_meta IS DISTINCT FROM OLD.attr_meta
       OR NEW.id IS DISTINCT FROM OLD.id OR NEW.parent IS DISTINCT FROM OLD.parent
       OR NEW.root IS DISTINCT FROM OLD.root THEN
        RAISE EXCEPTION 'aprumo: an aprumo.Message changes only read and archived' USING ERRCODE = 'AP010';
    END IF;
    kept_old := OLD.attrs - 'read' - 'archived';
    kept_new := NEW.attrs - 'read' - 'archived';
    IF kept_new IS DISTINCT FROM kept_old
       OR jsonb_typeof(NEW.attrs -> 'read') IS DISTINCT FROM 'boolean'
       OR jsonb_typeof(NEW.attrs -> 'archived') IS DISTINCT FROM 'boolean' THEN
        RAISE EXCEPTION 'aprumo: an aprumo.Message changes only read and archived' USING ERRCODE = 'AP010';
    END IF;
    IF (OLD.attrs -> 'read' = 'true'::jsonb AND NEW.attrs -> 'read' = 'false'::jsonb)
       OR (OLD.attrs -> 'archived' = 'true'::jsonb AND NEW.attrs -> 'archived' = 'false'::jsonb) THEN
        RAISE EXCEPTION 'aprumo: a read or archived aprumo.Message stays so' USING ERRCODE = 'AP010';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.message_written() OWNER TO aprumo_owner;

CREATE TRIGGER message_born BEFORE INSERT ON aprumo.objects
    FOR EACH ROW WHEN (NEW.type = 'aprumo.Message')
    EXECUTE FUNCTION aprumo.message_written();
CREATE TRIGGER message_kept BEFORE UPDATE ON aprumo.objects
    FOR EACH ROW WHEN (OLD.type = 'aprumo.Message' OR NEW.type = 'aprumo.Message')
    EXECUTE FUNCTION aprumo.message_written();

CREATE FUNCTION aprumo.message_link_written() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        RAISE EXCEPTION 'aprumo: the Links of an aprumo.Message never change' USING ERRCODE = 'AP011';
    END IF;
    IF aprumo.worker_partition() IS NULL THEN
        RAISE EXCEPTION 'aprumo: only the worker writes the Links of an aprumo.Message' USING ERRCODE = 'AP011';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM aprumo.objects o
                   WHERE o.root = NEW.root AND o.id = NEW.from_id AND o.type = 'aprumo.Message') THEN
        RAISE EXCEPTION 'aprumo: % starts from an aprumo.Message', NEW.type USING ERRCODE = 'AP011';
    END IF;
    IF EXISTS (SELECT 1 FROM aprumo.links l
               WHERE l.root = NEW.root AND l.type = NEW.type AND l.from_id = NEW.from_id) THEN
        RAISE EXCEPTION 'aprumo: an aprumo.Message has one %', NEW.type USING ERRCODE = 'AP011';
    END IF;
    IF NEW.type = 'aprumo.MessageTo' AND NOT EXISTS (
           SELECT 1 FROM aprumo.objects o
           WHERE o.root = NEW.root AND o.id = NEW.to_id AND o.type = 'aprumo.Principal'
             AND o.attrs ->> 'kind' = 'person') THEN
        RAISE EXCEPTION 'aprumo: an aprumo.Message goes to a person of its root' USING ERRCODE = 'AP011';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.message_link_written() OWNER TO aprumo_owner;

CREATE TRIGGER message_link_born BEFORE INSERT ON aprumo.links
    FOR EACH ROW WHEN (NEW.type IN ('aprumo.MessageTo', 'aprumo.MessageAbout'))
    EXECUTE FUNCTION aprumo.message_link_written();
CREATE TRIGGER message_link_kept BEFORE UPDATE ON aprumo.links
    FOR EACH ROW WHEN (OLD.type IN ('aprumo.MessageTo', 'aprumo.MessageAbout')
                       OR NEW.type IN ('aprumo.MessageTo', 'aprumo.MessageAbout'))
    EXECUTE FUNCTION aprumo.message_link_written();
CREATE TRIGGER message_link_kept_delete BEFORE DELETE ON aprumo.links
    FOR EACH ROW WHEN (OLD.type IN ('aprumo.MessageTo', 'aprumo.MessageAbout'))
    EXECUTE FUNCTION aprumo.message_link_written();
