-- Id interno de cada raiz para os advisory locks de dois inteiros
-- (namespace, id interno da raiz), como pede o desenho (B1). Com
-- hashtext(raiz), duas raízes podiam cair no mesmo lock e uma esperar a
-- outra.
--
-- Raízes que já existem recebem o seu id aqui; as novas, ao serem criadas
-- (o app não escolhe nem altera o valor: GENERATED ALWAYS). Teto escrito:
-- 2^31 - 1 raízes (integer, o tipo dos advisory locks de dois inteiros).
ALTER TABLE aprumo.roots
    ADD COLUMN lock_id integer GENERATED ALWAYS AS IDENTITY;

ALTER TABLE aprumo.roots
    ADD CONSTRAINT root_lock_id UNIQUE (lock_id);
