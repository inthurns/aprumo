-- Um dono por Object (plan-leitura L3). A migração não sabe quais tipos de
-- Link são `cedar_attr: owner` (isso está no catálogo Rust): o executor
-- grava `owner_slot = true` ao criar um, e confere antes, sob a trava de
-- escrita do `from` (o `self`: um Link dono vai para uma Person), que não
-- há outro. O índice único parcial é a última barreira (409 também).
--
-- Links antigos ficam com `owner_slot = false`: dados da 0.1 com dois
-- donos não quebram a migração; o executor trata o Object como sem dono
-- (nenhum permit de dono vale) até alguém limpar (CHANGELOG).
ALTER TABLE aprumo.links
    ADD COLUMN owner_slot boolean NOT NULL DEFAULT false;

CREATE UNIQUE INDEX link_one_owner
    ON aprumo.links (root, type, from_id)
    WHERE owner_slot;

-- O pré-filtro do read model `owner`: as linhas de que uma pessoa é dona.
CREATE INDEX link_to ON aprumo.links (root, type, to_id);
