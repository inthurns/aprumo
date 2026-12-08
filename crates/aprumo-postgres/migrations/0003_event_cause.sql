-- Referência do Event de um Object/Link ao Event da Operation que o causou
-- (`cause` no cabeçalho, coberto pelo hash).
--
-- A codificação do cabeçalho passa a incluir `cause`, então Events gravados
-- antes não verificariam: a migração exige `events` vazia.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM aprumo.events) THEN
        RAISE EXCEPTION 'aprumo: migration 3 needs an empty events table';
    END IF;
END $$;

ALTER TABLE aprumo.events
    ADD COLUMN cause_seq bigint,
    ADD CONSTRAINT cause_before CHECK (cause_seq < seq),
    ADD CONSTRAINT cause_exists FOREIGN KEY (root, cause_seq) REFERENCES aprumo.events (root, seq);
