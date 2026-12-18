-- 0.3 R5: as linhas `dead` de uma raiz são lidas por página, da mais nova
-- para a mais velha (`Executor::dead_handler_rows` e `_after`, cursor
-- `(finished_at, id)`): o índice parcial deixa a página ler só o que
-- mostra, por muitas que sejam as linhas que nasceram mortas.
CREATE INDEX outbox_dead ON aprumo.outbox (root, finished_at DESC, id) WHERE state = 'dead';

-- O backfill da proveniência devolve a `pending` uma linha morta por
-- `provenance_unknown` uma vez só (revisão do R5): se ela morrer de novo
-- pelo mesmo motivo, fica `dead` para o admin, em vez de voltar a cada
-- chamada do backfill.
ALTER TABLE aprumo.outbox ADD COLUMN backfill_requeued boolean NOT NULL DEFAULT false;

-- Revisão do PR #35 (rodada 2): até quando uma raiz tem uma linha em
-- trabalho (o lease a marca; o fim da linha a limpa). Se a conexão cai no
-- meio da linha, a marca fica até o lease acabar, e a volta seguinte deixa
-- essa raiz por último: as outras da partição são atendidas antes dela.
ALTER TABLE aprumo.work_index ADD COLUMN busy_until timestamptz;
