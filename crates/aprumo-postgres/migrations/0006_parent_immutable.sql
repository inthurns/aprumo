-- O pai de um Object nunca muda depois de criado (desenho §3): a subárvore
-- de um grant é a cadeia de `parent`, e mover um Object mudaria em silêncio
-- quem tem acesso a ele. SQLSTATE AP005.
CREATE FUNCTION aprumo.parent_unchanged() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF NEW.parent IS DISTINCT FROM OLD.parent THEN
        RAISE EXCEPTION 'aprumo: an Object''s parent never changes' USING ERRCODE = 'AP005';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION aprumo.parent_unchanged() OWNER TO aprumo_owner;

CREATE TRIGGER parent_unchanged BEFORE UPDATE OF parent ON aprumo.objects
    FOR EACH ROW EXECUTE FUNCTION aprumo.parent_unchanged();

-- Apagar e reinserir um Object com outro pai também o moveria: Objects não
-- são apagados (a exclusão definitiva virá com suas próprias regras).
-- SQLSTATE AP006.
CREATE FUNCTION aprumo.objects_kept() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    RAISE EXCEPTION 'aprumo: Objects are not deleted' USING ERRCODE = 'AP006';
END $$;
ALTER FUNCTION aprumo.objects_kept() OWNER TO aprumo_owner;

CREATE TRIGGER objects_kept BEFORE DELETE ON aprumo.objects
    FOR EACH ROW EXECUTE FUNCTION aprumo.objects_kept();
