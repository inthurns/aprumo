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
  reads open.
- **Lists** (plan-leitura L2): `define_read_model! { name on Type, group,
  fields, filters, max_page, max_scan }`, listed in `catalog!`
  (`read_models: [...]`), served at `GET /r/{root}/views/<name>`.
  - Calling a list needs `<name>.view` (its own group): with no chance of
    it anywhere, 403 before any Object, whatever is asked.
  - Each row also needs `<type>.read` (Cedar, row by row); a `view` from a
    grant lists that subtree only.
  - Pages go in id order, at most `max_page` rows and `max_scan` examined,
    with no total. The cursor is encrypted (XChaCha20-Poly1305), bound to
    the root, the caller, the read model and the filters, and expires after
    15 minutes.
  - `Executor::list` is the same rules without HTTP.
- **Breaking:** `HttpSettings` needs `cursor_key` (32 bytes, a secret) and
  takes `previous_cursor_key` for a rotation. `executor::ListFrom`.
- **Migration 9** adds an `ltree` path to every Object (the extension in
  schema `aprumo`), filled in place for existing rows in one transaction:
  a large database needs a maintenance window.
- `grants` and `views` are reserved: no type takes those names, and no
  Operation's own path starts with them.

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
