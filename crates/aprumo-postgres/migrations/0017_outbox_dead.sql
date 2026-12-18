-- 0.3 R5: as linhas `dead` de uma raiz são lidas por página, da mais nova
-- para a mais velha (`Executor::dead_handler_rows` e `_after`, cursor
-- `(finished_at, id)`): o índice parcial deixa a página ler só o que
-- mostra, por muitas que sejam as linhas que nasceram mortas.
CREATE INDEX outbox_dead ON aprumo.outbox (root, finished_at DESC, id) WHERE state = 'dead';
