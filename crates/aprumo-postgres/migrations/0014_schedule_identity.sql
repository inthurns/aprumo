-- Revisão 1 do R2 (plano 0.3): identidade da agenda, quem a escreveu por
-- último e as linhas que esperam (`after`) contadas à parte (D-0067,
-- D-0068). Migração nova (R10): a 0013 não muda.
--
-- schedules.spec: a identidade do `Tick` que calculou `next_at` (SHA-256,
-- em hex, do cron e do fuso, domínio `aprumo/tick-spec/v1`). Um binário
-- só dispara a agenda cuja identidade é a sua; com outra, deixa para quem
-- a lê igual. Sem conteúdo: só um hash de texto do catálogo.
--
-- work_index.ticks_since: o início (µs desde 1970) do processo que alinhou
-- por último as agendas da raiz com os seus `Tick`s. Um processo que
-- começou depois realinha (semeia as que faltam, recalcula as de
-- identidade diferente a partir de agora); um que começou antes não mexe:
-- dois binários de um deploy em andamento nunca se reescrevem sem fim.
--
-- work_index.waiting e outbox.waits: as linhas de handler com `after`
-- contam em `waiting` (teto MAX_WAITING_PER_ROOT), não em `pending` (teto
-- MAX_PENDING_PER_ROOT, a fila): `waits` diz em qual contador a linha está
-- até deixar de ser `pending`.

ALTER TABLE aprumo.schedules ADD COLUMN spec text NOT NULL DEFAULT ''
    CHECK (spec = '' OR spec ~ '^[0-9a-f]{64}$');
-- '' só nas linhas de antes desta migração: identidade nenhuma, então o
-- próximo processo que as alinhar recalcula.
ALTER TABLE aprumo.schedules ALTER COLUMN spec DROP DEFAULT;

ALTER TABLE aprumo.work_index ADD COLUMN ticks_since bigint;
CREATE INDEX work_index_ticks ON aprumo.work_index (partition, ticks_since);

ALTER TABLE aprumo.work_index ADD COLUMN waiting bigint NOT NULL DEFAULT 0
    CHECK (waiting >= 0);
CREATE INDEX work_index_waiting ON aprumo.work_index (partition, next_due) WHERE waiting > 0;

-- O padrão é a fila: a base sempre escreve `waits`; uma linha de antes
-- desta migração (ou escrita à mão) conta em `pending`, como contava.
ALTER TABLE aprumo.outbox ADD COLUMN waits boolean NOT NULL DEFAULT false;
