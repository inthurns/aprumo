# aprumo-postgres

Postgres 17+ storage for [aprumo](https://github.com/inthurns/aprumo): the base
schema, its migrations and the per-root transaction.

## Isolation between roots

Postgres enforces it, not application code:

- Every root table (`roots`, `objects`, `links`, `events`, `event_values`) is
  owned by `aprumo_owner` and has `FORCE ROW LEVEL SECURITY`. Its policy
  compares the row's root with `nullif(current_setting('app.root', true), '')`
  in both `USING` and `WITH CHECK`. Without `app.root`, nothing is visible or
  writable.
- Foreign keys are composite `(root, id)`, and every unique key includes the
  root. A Link cannot point to an Object of another root, even through
  hand-written SQL.
- `begin_root` sets `app.root` for one transaction only
  (`set_config(..., true)`) and checks that the server sees it. A deferred
  constraint trigger refuses the commit if `app.root` changed in between.
- `events` is append-only for everyone, owner and superuser included. Rows of
  `event_values` can only be deleted, and only by `aprumo_shredder`.
- A lint test fails the build on session-level `SET`/`RESET` of `app.root`,
  `set_config(..., false)`, `SECURITY DEFINER`, `ALTER ROLE/DATABASE ... SET
  app.root` and `CREATE FUNCTION ... SET app.root`.

## Roles

The first migration creates the roles and enforces their attributes. It must
run as a superuser.

| Role | Login | Purpose |
|---|---|---|
| `aprumo_owner` | no | Owns every table. Nobody logs in as it. |
| `aprumo_app` | yes | The application. No `BYPASSRLS`; owns nothing. |
| `aprumo_shredder` | yes | The only role that deletes redactable Event values. |

`aprumo_app` and `aprumo_shredder` get `transaction_timeout = 5s` and
`idle_in_transaction_session_timeout = 5s` through `ALTER ROLE`. Credentials
are not part of the migration: set them out of band (password, certificate or
IAM). Use a dedicated database.

## Required server log settings

Postgres can write row values to its logs (error details, statement
parameters). Configure the server with:

```text
log_error_verbosity = terse
log_parameter_max_length = 0
log_parameter_max_length_on_error = 0
auto_explain.log_parameter_max_length = 0   # if auto_explain is loaded
```

On the client side, `aprumo_postgres::Error` keeps only the SQLSTATE and
schema names (table, constraint) of a server error. It never keeps the
message, detail or hint, which can carry row values.
