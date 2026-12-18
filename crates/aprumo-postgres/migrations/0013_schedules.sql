-- Agendas de `Tick` e o `after` (plano 0.3, R2: D5, RV-4, RV-25; desenho B1).
--
-- schedules: uma linha por (raiz, handler `Tick`) com o próximo disparo
-- (`next_at`). O executor semeia a linha no `create_root` (e
-- `Executor::schedule` nas raízes que já existiam); o worker da partição da
-- raiz, na mesma transação, grava a linha do outbox do disparo e avança
-- `next_at` para o primeiro instante depois de agora (disparos perdidos
-- viram um disparo só). Sem conteúdo: só o nome do handler e um instante.
--
-- work_index.next_tick: o menor `next_at` das agendas da raiz, para o worker
-- descobrir raízes com disparo vencido sem `app.root` (como `next_due`).
--
-- outbox: no máximo uma linha por (raiz, handler, tick_at): o mesmo disparo
-- nunca entra duas vezes, nem com dois workers (RV-4).

CREATE TABLE aprumo.schedules (
    root uuid NOT NULL REFERENCES aprumo.roots (id),
    handler text NOT NULL CHECK (length(handler) BETWEEN 1 AND 255),
    next_at timestamptz NOT NULL,
    PRIMARY KEY (root, handler)
);
ALTER TABLE aprumo.schedules OWNER TO aprumo_owner;

ALTER TABLE aprumo.schedules ENABLE ROW LEVEL SECURITY;
ALTER TABLE aprumo.schedules FORCE ROW LEVEL SECURITY;
CREATE POLICY root_isolation ON aprumo.schedules
    USING (root = nullif(current_setting('app.root', true), '')::uuid)
    WITH CHECK (root = nullif(current_setting('app.root', true), '')::uuid);
CREATE POLICY worker_partition ON aprumo.schedules AS RESTRICTIVE TO aprumo_worker
    USING ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
           = (SELECT aprumo.worker_partition()))
    WITH CHECK ((SELECT aprumo.partition_of(nullif(current_setting('app.root', true), '')::uuid))
                = (SELECT aprumo.worker_partition()));

-- Sem DELETE: uma agenda de handler que saiu do catálogo fica parada (o
-- worker só dispara handlers que conhece).
GRANT SELECT, INSERT, UPDATE ON aprumo.schedules TO aprumo_app;

CREATE TRIGGER one_root_per_transaction BEFORE INSERT OR UPDATE OR DELETE ON aprumo.schedules
    FOR EACH ROW EXECUTE FUNCTION aprumo.one_root_per_transaction('root');
CREATE CONSTRAINT TRIGGER root_unchanged AFTER INSERT OR UPDATE OR DELETE ON aprumo.schedules
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION aprumo.root_unchanged('root');

ALTER TABLE aprumo.work_index ADD COLUMN next_tick timestamptz;
CREATE INDEX work_index_tick ON aprumo.work_index (partition, next_tick)
    WHERE next_tick IS NOT NULL;

CREATE UNIQUE INDEX outbox_tick_once ON aprumo.outbox (root, handler, tick_at)
    WHERE tick_at IS NOT NULL;
