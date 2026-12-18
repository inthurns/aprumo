# aprumo-postgres

Postgres 17+ storage for [aprumo](https://github.com/inthurns/aprumo): the base
schema, its migrations and the per-root transaction.

## Isolation between roots

Postgres enforces it, not application code:

- Every root table (`roots`, `objects`, `links`, `events`,
  `event_commitments`, `event_values`, `erasures`, `identities`,
  `idempotency`, `dimension_changes`, `aggregate_queries`, `outbox`,
  `work_index`, `schedules`) is
  owned by `aprumo_owner` and has `FORCE ROW LEVEL SECURITY`. Its policy
  compares the row's root with `nullif(current_setting('app.root', true), '')`
  in both `USING` and `WITH CHECK`. Without `app.root`, nothing is visible or
  writable.
- Foreign keys are composite `(root, id)`, and every unique key includes the
  root. A Link cannot point to an Object of another root, even through
  hand-written SQL.
- Each Object keeps its `path` (an `ltree` of its ancestors' ids, set by a
  trigger from its parent and never changed): lists and aggregates find a
  subtree by its index.
- A GET and a list run in `begin_root_read_only` (`READ ONLY`); an
  aggregate query writes its Event, so it runs in `begin_root`.
- `begin_root` sets `app.root` for one transaction only
  (`set_config(..., true)`) and checks that the server sees it. It also
  refuses a session that weakens isolation, with `UnsafeSession` and a
  `UnsafeReason` naming why: one running as a superuser or a `BYPASSRLS`
  role (they ignore row-level security even with `FORCE`, so a database URL
  pointing at `postgres` by mistake fails loudly); one whose login (the
  authenticated user, whatever role it switched to) can get around
  row-level security — it reaches a superuser, `BYPASSRLS` or
  `REPLICATION` role or one of `ESCAPING_ROLES` (`aprumo_owner` and the
  server file and program roles); it can use a grant on the `aprumo`
  schema, its tables, sequences or columns that is not in `BASE_GRANTS`
  (the migrations' own grants: its own, a role's it can become even
  without inheriting, `PUBLIC`'s, or one added to its base role later); or
  it belongs to both or neither of `aprumo_app` and `aprumo_shredder`; and,
  wherever the setting came from (role, database, startup options, an
  earlier `SET`), triggers turned off by `session_replication_role` or
  transaction/idle limits missing or above 5 s. Writes are
  checked twice: a trigger refuses at once a write to a second root in the
  same transaction, and a deferred constraint trigger refuses the commit if a
  written row no longer matches `app.root`.
- `events` is append-only for everyone, owner and superuser included. Rows of
  `event_values` can only be deleted, and only by `aprumo_shredder`.
- A lint test fails the build on any change to protected settings outside
  `begin_root` and the migration: `SET`/`RESET`/`set_config` of `app.root`
  (any spelling), `aprumo.tx_root`, the timeouts,
  `session_replication_role` and `row_security`; also `SECURITY DEFINER`,
  `SET ROLE`, `SET SESSION AUTHORIZATION` and `SET CONSTRAINTS`.

### Limits

These guarantees protect against mistakes in application code, not against
code that deliberately subverts them while holding `aprumo_app`:

- `app.root` is a setting the session controls. Code that changes it in the
  middle of a transaction can read another root's rows; only writes are
  checked. The lint is the control: it forbids any such change outside
  `begin_root`. It sees literal SQL only, not names built at run time.
- The 5 s limits are role defaults, checked when the transaction opens. A
  session can still lift them inside the transaction; again the lint forbids
  it in code.
- To limit the impact of a compromised process, the worker that runs
  handlers is split by partition of the roots (design B1): each
  `aprumo_worker_<n>` reaches only the roots of its partition, by a
  restrictive policy on every root table, even with another root's
  `app.root`.

## Event chain

`aprumo_postgres::chain` stores the per-root Event chain of
[`aprumo::event`](https://docs.rs/aprumo):

- `append` takes the root's chain lock, seals the draft (fresh 128-bit salt
  per field), and writes the header and chain hash to `events`, each field's
  commitment and authors to `event_commitments` and value plus salt to
  `event_values`. The chain hash never depends on a value in clear.
- The header holds `format_version`, root, sequence, type, the actor (kind
  and id, plus an optional `on_behalf_of`: the delegating person or the role
  that owns an agent or `system` handler) and the origin (`direct`,
  `by_agent`, `system`, `imported`). Authors are per field, sorted and
  without repeats, next to the commitment. All of it is covered by the hash;
  `verify` refuses a `format_version` it does not know.
- `erase` (as `aprumo_shredder`) signs an entry (Ed25519 over root,
  sequence, field and commitment), puts it on the list in `erasures`, and
  only then deletes the value and its salt, in one transaction. A trigger
  refuses deleting a value whose entry is not on the list.
- `verify` reads Events in batches of short transactions, then the list, and
  checks the chain without reading any value: hashes, sequence, and that
  every missing value has a validly signed entry from a trusted key. A
  missing value without one is reported as that Event and field.

`event_commitments` and `erasures` are append-only for everyone, like
`events`, and an erased field never gets a value again (a trigger refuses
the insert). The private signing key is never stored in the database.
`append` requires READ COMMITTED, the Postgres default: it reads the chain
head after taking the chain lock.

The list itself is not chained, and does not need to be. An entry only
matters for a value that is missing; if someone removes the entry, the value
is still missing, so `verify` raises the alarm for that Event and field
anyway. Adding a forged entry is caught by its signature.

That argument holds within what `verify` checks: it never compares a stored
value with its commitment. Someone able to delete an entry (a superuser with
triggers off) could also put a value back, and `verify` would pass; that is a
value substitution, the same class as replacing any stored value, and
outside what `verify` detects.

The list fails closed: one entry with a bad signature, from an untrusted
key or from another root makes `verify` refuse the whole list. The list is
append-only, so that alarm stays on until someone investigates; keys
retired after signing entries must stay in `trusted`.
Truncating the end of a chain is not visible to `verify` alone; the anchor
(design B4) covers it.

Migration 2 adds `NOT NULL` columns to `events` without defaults, so it
requires the table to be empty (Events written before it have no hash).

## Roles

The first migration creates the roles and enforces their attributes. It must
run as a superuser. Pre-existing roles with the same names are reset: their
per-role settings are cleared (also those set `IN DATABASE` for this
database) and every membership they hold, or that anyone
holds in `aprumo_owner`, is revoked with `CASCADE` (grants made on top of
it, even to unrelated roles, go too; each revocation is logged as a
`NOTICE`). Roles are shared by the whole server:
never migrate two databases of one server at the same time.

| Role | Login | Purpose |
|---|---|---|
| `aprumo_owner` | no | Owns every table. Nobody logs in as it. |
| `aprumo_app` | yes | The application. No `BYPASSRLS`; owns nothing. |
| `aprumo_shredder` | yes | The only role that deletes redactable Event values. |
| `aprumo_worker` | no | The group of the workers: a member of `aprumo_app` that can never switch to it. |
| `aprumo_worker_0` to `aprumo_worker_3` | yes | One worker per partition of the roots (`aprumo_postgres::worker`). |

Log in as `aprumo_app` or `aprumo_shredder` (the worker as its
`aprumo_worker_<n>`), or as a role that is a member
of one of them and reaches nothing above: `begin_root` refuses any other login
(see above), a superuser that switched to `aprumo_app` included. Migrate
with a separate login.

`aprumo_app`, `aprumo_shredder` and the workers get `transaction_timeout = 5s` and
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
