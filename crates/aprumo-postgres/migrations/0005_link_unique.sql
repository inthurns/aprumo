-- Um Link por (raiz, tipo, from, to): criar de novo o mesmo Link é
-- conflito, e remover um Link inexistente não gera Event.
--
-- Não apaga nada: se já houver Links repetidos, a migração para e pede que
-- sejam resolvidos à mão (cada repetido tem seu Event).
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM aprumo.links
        GROUP BY root, type, from_id, to_id
        HAVING count(*) > 1
    ) THEN
        RAISE EXCEPTION 'aprumo: migration 5 needs links without duplicates (root, type, from_id, to_id)';
    END IF;
END $$;

ALTER TABLE aprumo.links
    ADD CONSTRAINT link_once UNIQUE (root, type, from_id, to_id);
