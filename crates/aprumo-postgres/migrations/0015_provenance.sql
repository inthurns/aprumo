-- Proveniência por atributo e por Link (plano 0.3, R4: D11, RV-6, RV-31;
-- D-0073). Migração nova (R10): nenhuma anterior muda.
--
-- objects.attr_meta: por atributo, a origem e os autores da última escrita,
-- e quem a escreveu: {"<attr>": {"origin": "direct|by_agent|system|imported",
-- "authors": ["<kind>:<uuid>", ...] | "many", "by": "<kind>:<uuid>"}}.
-- links.provenance: o mesmo formato, para o `to` do Link (RV-31: `by` é o
-- `created_by`, `origin` a origem).
--
-- Sem backfill aqui: preencher exige ler os Events de cada raiz, e uma
-- migração não entra numa raiz (one_root_per_transaction) sem desligar
-- gatilhos, o que fica proibido. Linha antiga fica com NULL (ou sem a
-- chave do atributo), que o executor lê como `"authors": "many"`: não
-- confiável em tudo, nunca mais limpa do que era. O backfill é
-- `Executor::backfill_provenance`, por raiz, em lotes curtos e retomável
-- (CHANGELOG). Objects e Links da própria base (principais, cargos,
-- delegações) ficam NULL.
--
-- Quantos atributos ainda não sabem os autores, por raiz (a consulta que a
-- RV-31 pede documentada):
--   SELECT root, count(*) FROM aprumo.objects o, jsonb_object_keys(o.attrs) k
--   WHERE o.attr_meta IS NULL OR NOT o.attr_meta ? k
--      OR o.attr_meta -> k ->> 'authors' = 'many' GROUP BY root;
-- e quantos vieram de agente:
--   SELECT root, count(*) FROM aprumo.objects o, jsonb_each(o.attr_meta) m
--   WHERE m.value ->> 'origin' = 'by_agent' GROUP BY root;

-- As colunas entram sem CHECK e o CHECK entra NOT VALID: um CHECK
-- validado na hora leria todas as linhas de uma tabela da 0.2 dentro da
-- transação das migrações, segurando as escritas (I4 da revisão final da
-- 0.3). NOT VALID vale para toda escrita nova; as linhas antigas (todas
-- NULL nas colunas novas) são validadas por `migrate()` depois do commit,
-- sem bloquear escritas (VALIDATE CONSTRAINT).
ALTER TABLE aprumo.objects ADD COLUMN attr_meta jsonb;
ALTER TABLE aprumo.objects ADD CONSTRAINT objects_attr_meta_check
    CHECK (attr_meta IS NULL OR jsonb_typeof(attr_meta) = 'object') NOT VALID;
ALTER TABLE aprumo.links ADD COLUMN provenance jsonb;
ALTER TABLE aprumo.links ADD CONSTRAINT links_provenance_check
    CHECK (provenance IS NULL OR jsonb_typeof(provenance) = 'object') NOT VALID;
