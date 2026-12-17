# Changelog

Every `0.x` may break the API: pin the exact version. This file says what
changed and how to move.

## Unreleased

- **Reading one Object** (plan-leitura L1): `Executor::read` reads an
  Object for whoever may `<type>.read` it, by the same rules as an
  Operation's `read` target, in a read-only transaction. A type opts in to
  `GET /r/{root}/<type>/{id}` with `expose: http(read)` (it needs a declared
  `read`). Refused, missing, of another type or root, or a malformed id: the
  same 404. Responses are never cached. The OpenAPI document and
  `base explain <type>.read` show the route.
- `TypeMeta` has a new field, `read_route`.
- Until `Tainted` exists, a read does not mark values an agent wrote: an
  app that shows them must treat them as untrusted.
- `aprumo_postgres::begin_root_read_only`: the read-only root transaction
  reads open. It is `REPEATABLE READ`: a read (the GET of one Object, or a
  page of a list) sees one snapshot.
- **Lists** (plan-leitura L2), listed in `catalog!` (`read_models: [...]`)
  and served at `GET /r/{root}/views/<name>`. Every key is required:

  ```rust
  define_read_model! { accounts on Account,
      scope: read, group: listing, order: id_asc,
      callers: [Person], agents: never,
      fields: [number, balance], filters: [number],
      max_page: 50, max_scan: 500,
  }
  ```

  - Calling a list needs `<name>.view`, in a group of views (other read
    models may share it; no Operation, permission or `role_admin`), and a
    caller kind in `callers` (agents: `agents: allow` and the group
    delegated): with no chance of it anywhere, 403 before any Object,
    whatever is asked. `scope: aggregate(...)` comes later in the 0.2
    (today a compile error).
  - Each row also needs `<type>.read` (Cedar, row by row); a `view` from a
    grant lists that subtree only.
  - Pages go in the declared order, at most `max_page` rows (ceiling 200)
    and `max_scan` examined (ceiling 2,000), with no total. The answer is
    `{"rows": [...], "next": <cursor> | null}`; rows and page may gain keys
    later (`provenance` is reserved). The cursor is encrypted
    (XChaCha20-Poly1305, domain `aprumo/cursor/v1`), bound to the root, the
    caller, the read model, its order and the filters, and expires after
    15 minutes.
  - `base new read_model <name> <Type> --group <g>` writes a full
    declaration; `base explain <name>` shows who calls, scope and order.
  - `Executor::list` is the same rules without HTTP.
- **Breaking:**
  - `HttpSettings` needs `cursor_key` (32 bytes, a secret), even in an app
    with no read model, and takes `previous_cursor_key` for a rotation.
  - `ExecError` has two new variants, `BadFilter` and `BadCursor` (a
    `match` on it needs the arms).
  - `aprumo_axum::BASE_ROUTES` is gone: `aprumo::decl::RESERVED_PREFIXES`
    lists the reserved prefixes.
  - `decl::role_groups_exist` and `decl::role_group_unknown` take the read
    models too.
  - `catalog!` now compiles with `operations: []`.
- **Migration 9** adds an `ltree` path to every Object (the extension in
  schema `aprumo`), filled in place for existing rows in one transaction:
  a large database needs a maintenance window.
- **One owner per Object** (plan-leitura L3): a `cedar_attr: owner` Link
  exists at most once per Object and Link type; a second one is the
  generic conflict (409). An Operation that changes the owner unlinks and
  links in one go. **Migration 10** adds `links.owner_slot` (with a unique
  index) and an index on `(root, type, to_id)`.
  - Old data with two owner Links of one type on one Object keeps working
    but counts as having no owner (no owner `permit` holds) until cleaned:
    keep one with an Operation that unlinks the others, or by hand
    (`DELETE FROM aprumo.links WHERE ...`, as `aprumo_owner`).
  - **Who writes an owner Link changed:** for oneself, only on an Object
    the same Operation creates; anything else (oneself on an existing
    Object, someone else, removing, even one's own) needs the manager group
    of every owner read model over that Link, valid on that Object (by a
    role, or a grant on it or an ancestor), and what root policies unlock
    through the attribute. Before, pointing an owner Link at oneself and
    removing one's own were always allowed: an app that relied on that
    gives its users the manager group, or creates the Object and its owner
    in one Operation.
- **Lists by owner** (plan-leitura L3): `scope: owner(<Link>)` with
  `own_group`. A row shows to its owner (by `own_group`, action
  `<name>.view_own`) or to a manager (by `group`, `<name>.view`: the whole
  root by a role, a subtree by a grant), never by `<type>.read`'s permits;
  any `forbid` on `<type>.read` or on either action hides it. Root policies
  never `permit` either action, and one that names one names both. An
  agent for a role gets 403. `base explain <name>` shows both paths, the
  roles with both groups and who may move the owner. New example:
  `examples/sales` (a seller, a regional manager, a director).
  - `Catalog` has a new field, `owned_views`; `LinkMeta` has `owner_attr`;
    `ReadScope` has a new variant, `Owner`; `PolicyError` has
    `PermitOnOwnedView` and `HalfOwnedView`; `Authorizer::forbidden` tells
    whether a `forbid` denies a request whatever the permits.
- **Breaking: `Caller` carries its root.** `aprumo_postgres::executor::Caller`
  has a new field, `root`: the root the actor signed in to. Every entry of
  the executor answers 403 (`Denied`) when it is not the root it acts on,
  before reading anything. `aprumo-axum` fills it; a `Caller` built by hand
  (tests) adds `root: <the root>`.
- A path through `children(T)` or `links(L)` reads at most `MAX_READS + 1`
  rows per step (past `MAX_READS`, `TooManyReads`, as before, without
  reading the rest).
- `grants` and `views` are reserved: no type takes those names, and no
  Operation's own path starts with them.
- CI: a `tests-guard` job fails a pull request that removes a test, a
  trybuild case or an authorization/OpenAPI snapshot of `main`, or newly
  ignores a test (a rename is declared in the body).

## 0.1.0

The first public release.

### Ready

- **`aprumo`**: identifiers that carry their root; the per-root Event chain
  over salted commitments, with a signed erasure list and a verifier that
  never reads values; declarations (types, Links, Operations, permission
  groups, roles); authorization in Cedar generated from them (one rule per
  Operation, base forbids, root policies limited to `access`/`cedar_attr`
  and context, "do not escalate"); strict JSON for the wire.
- **`aprumo-macros`**: `define_type!`, `define_link!`, `define_operation!`,
  `define_role!` and `catalog!`, with cross-declaration rules checked at
  compile time and typed handles for `apply`.
- **`aprumo-postgres`**: base schema and migrations, root isolation by
  row-level security, the Event chain in storage, and the executor (one
  transaction per Operation, fixed order, canonical locking, invariants,
  declared effects only). Roles, grants on a subtree, delegation to agents,
  identities and idempotency.
- **`aprumo-axum`**: one `POST /r/{root}/...` per exposed Operation; strict
  EdDSA access tokens mapped to principals by an identity table; required
  `Idempotency-Key`; strict JSON bodies; fixed answers; OpenAPI document.
- **`aprumo-cli`**: the `base` command (`new`, `check`, `explain`), as a
  two-line binary of the app behind a `base` feature.

### Rules worth knowing

- Writing an `access` attribute is structural: it follows "do not
  escalate" (as a `cedar_attr` Link does), no agent writes one, and when a
  root `permit` of a sensitive Operation reads it, it needs a recent
  step-up (401). `base check` warns on the Operations that may write it.
- A `uses` path needs `read` on every Object it goes through (other than
  `self`); refused looks like missing (409).
- An agent uses only its delegated groups, on every action. It never
  writes a structural Link (`grant`, `member_of`, `cedar_attr`) until human
  confirmation exists.
- An identity is linked to someone else only to recover one left with
  none, and without escalating.
- JWKS: no redirects; the only proxy is `HttpSettings::egress_proxy`.
- `Api::report_to` hears why a request was refused; the client gets fixed
  answers only.

### Not yet

Handlers and triggers (and `base fix`), `define_agent!`, read models and
`GET` routes, personal data with per-subject keys (DEK), import of existing
data, integrations, Blobs, definitive deletion.

### Known limits

Root policies are fixed when the root is created. Grants reach a subtree by
`parent` only (not teams through `member_of`). No SCIM provisioning.
Connections to Postgres are plain: put TLS in front of the database outside
a local network. All ceilings are named constants (see the README).
