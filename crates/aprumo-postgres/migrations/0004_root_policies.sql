-- Policies de cada raiz (desenho §7), em texto Cedar, conferidas pelo
-- executor ao criar a raiz e lidas em toda execução. Raízes anteriores
-- ficam sem policies próprias; raízes novas escrevem as suas.
ALTER TABLE aprumo.roots ADD COLUMN policies text NOT NULL DEFAULT '';
ALTER TABLE aprumo.roots ALTER COLUMN policies DROP DEFAULT;
