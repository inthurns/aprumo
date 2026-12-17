# Changelog

Every `0.x` may break the API: pin the exact version. This file says what
changed and how to move.

## Unreleased

### Changed
- **Aggregates (`scope: aggregate`):** the grace now also covers editing a
  summed value, removing the subject, and changing what a root `forbid` on
  `<type>.read` reads (an `access` attribute or a `cedar_attr` Link). A
  row sealed within the grace never counts, and its whole scope answers
  no group (every combo) until the grace passes. Before: these took effect
  at once. Nothing to change in code: a report may come back empty for
  `grace` after a sealing, and a removed subject keeps counting until
  `grace` passes. A new ceiling, `MAX_AGG_LINK_CHANGES` (5 000): past that
  many `cedar_attr` Link changes within the grace to undo in one query,
  the fixed 422.
  `aprumo.dimension_changes` now also records these changes (no migration:
  same table).

## 0.2.0 — 2026-12-17

Reading: one Object (`GET`), lists (`scope: read` and `scope: owner`) and
aggregate reports (`scope: aggregate`), plus a harder session check.

### Moving from 0.1, in order

1. **Before upgrading**, find root policies 0.2 refuses (`resource in`, and
   the resource on the right of `in`): see the `resource in` entry below.
   The check is a small program of its own, built against 0.2.0 and run
   before the deploy.
   Rewrite them first, or those roots answer 500 (`StoredPolicies`).
2. **Run migrations 9 to 11** with the migration login
   (`aprumo_postgres::migrate`). Migration 9 fills an `ltree` path on every
   Object in one transaction: on a large database, plan a window.
3. **Clean duplicate owner Links**, if any (migration 10 entry below): until
   then nothing on those Objects is allowed.
4. **Log in as `aprumo_app`** (or a member of it that reaches nothing
   above), never a superuser with `SET ROLE` (first entry below).
5. **Give `HttpSettings` a `cursor_key`**: 32 random bytes from the secret
   store, the same in every instance (a cursor made by one is read by
   another), even with no read model:

   ```rust
   use aprumo_axum::cursor::CursorKey;

   HttpSettings {
       // ..
       cursor_key: CursorKey::new(key_bytes),
       previous_cursor_key: None,
   }
   ```

   To rotate, in three deploys (so no instance meets a cursor it cannot
   open): (1) the new key as `previous_cursor_key`, the old one still in
   `cursor_key`; (2) swap them; (3) after `CURSOR_TTL` (15 minutes),
   remove the old one.
6. **Code**: a `Caller` built by hand adds `root`; matches on `ExecError`,
   `PolicyError`, `CatalogError`, `ReadScope` and `ListOrder` add the new
   variants; `Failure` and `UnsafeReason` take a `_` arm; a `TypeMeta` or
   `Catalog` built by hand adds `read_route`, `owned_views` and
   `aggregate_views`; a `LinkMeta` adds `owner_attr`.
7. **Who writes owner Links, and aggregates' groups**: an app that let
   people point an owner Link at themselves, or created rows in someone
   else's name, gives them the manager group (entries below): declaring an
   owner list or an aggregate can make existing Operations answer 403.
8. **Agents**: a root `forbid` now holds for a person's agent too (next
   entry). A `forbid` that compares `principal` with a person, as
   `unless { principal in resource.approvers }`, also denies that person's
   agent, and no root policy can tell an agent's person in 0.2 (in Cedar
   the agent has no tie to the person): such an Operation is for people.
   The agent, as itself, holds no group either (no role, no grant).

### Changes

- **Breaking:** a person's agent is weighed as itself against every root
  `forbid`, not only the base ones, on every path: Operations, `GET`, both
  kinds of lists and aggregates (design §12.1, v23). Before, a root
  `forbid(principal is Aprumo::Agent, ...)` held on owner lists and
  aggregates for `<type>.read`, but not on Operations, `GET`, `read` lists
  or the `view`/`view_own` actions. A forbid that fails to evaluate for
  the agent counts as forbidden (before, as "none fired"). The base owner
  forbid is still checked as the person (the agent owns nothing).
- `base explain` says the agent is weighed against every forbid.
- Internal aprumo crates depend on each other with `^0.2.0`, except
  `aprumo` on `aprumo-macros` (`=0.2.0`): pin every aprumo crate you use
  with `=`, as the README says.
- **Breaking:** `begin_root` (and `begin_root_read_only`) refuse a session
  whose login (the authenticated user, whatever role or session user it
  switched to) can get around row-level security:
  - it reaches, directly or through another role, a superuser, a
    `BYPASSRLS` or `REPLICATION` role, or one of `ESCAPING_ROLES`
    (`aprumo_owner` and the server file and program roles);
  - it can use a grant on the `aprumo` schema, its tables, sequences or
    columns that is not one of the migrations' own (`BASE_GRANTS`): its
    own, a role's it can become even without inheriting, `PUBLIC`'s, or one
    added to its base role later (a `GRANT ALL ... TO aprumo_app` is
    refused);
  - it belongs to both, or neither, of `aprumo_app` and `aprumo_shredder`.

  How to move: log in as `aprumo_app` (or `aprumo_shredder`), or as a role
  that is a member of it and reaches nothing above, and migrate with a separate
  login (step 1 of "Getting started" in the README). A single superuser URL
  with `SET ROLE aprumo_app` is now refused.
- **Breaking:** `Error::UnsafeSession` carries `reason: UnsafeReason`
  (`#[non_exhaustive]`: `BypassesRls`, `PrivilegedLogin { login, via }`
  naming each culprit (up to `MAX_REPORTED_CULPRITS`, then `and N more`), `UnknownLogin`, `TriggersOff`,
  `NoTimeLimits { limit_ms }`), and its message says it. Match it as
  `Error::UnsafeSession { .. }`.
- **Breaking:** root policies that put the resource `in` an entity (in the
  scope, `is ... in`, or a condition) are refused with
  `PolicyError::ResourceIn`: resources carry no parents in Cedar, so such a
  policy held only on that entity, never under it. Use `==`, or an
  `access` attribute. A subtree is reached by grants; a root policy cannot
  say "under X". The resource on the right (`principal in resource`) is
  refused too: Objects have no children either.

  How to move: before upgrading, find the roots it affects. With the
  migration login, read `id, policies` from `aprumo.roots` and pass each
  text to `aprumo::authz::Authorizer::new(catalog())?.root_policies(root,
  &policies)`: the ones that fail are the ones to rewrite. `create_root`
  refuses such a policy. A root created before
  with one refuses every request with `ExecError::StoredPolicies { root,
  error }` (a 500 the app reports, naming the root and the policy) until
  its stored policies are rewritten; there is no Operation for that yet, so
  rewrite `aprumo.roots.policies` with the migration login.
- **Breaking:** `ExecError` has `StoredPolicies`; stored policies that no
  longer pass used to be a silent 403.
- **Breaking:** `aprumo_axum::routes::Failure` is `#[non_exhaustive]` and
  has `Cursor` and `Grouped` (500s that reported nothing before). Match it
  with a `_` arm.
- Lists apply their filters after the row-by-row decision, never in the
  SQL: what a page examines does not depend on them, so a filter matching
  only hidden rows answers like one matching nothing, page after page. A
  selective filter on a large list may give short or empty pages with
  `next`: follow it.
- `Executor::list` answers only the read model's `fields` (`scope: owner`
  rows show without `read`).
- In `scope: owner`, every filter is one of the `fields` (compile error).
- An aggregate's filter value is at most `MAX_FILTER_VALUE_BYTES`, and its
  Event's `filters` field is a JSON object.
- The aggregate and list queries name the root besides row-level
  security.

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
    whatever is asked.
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
  - Old data with two owner Links of one type on one Object does not break
    the migration, but **nothing on that Object is allowed** (no read, no
    Operation, no row in a list) until it is cleaned: a `forbid` that reads
    the owner must not stop firing. Clean by hand, as `aprumo_owner`, per
    owner Link type (here `Seller`), keeping the oldest Link, then fill the
    slot of the ones kept:

    ```sql
    DELETE FROM aprumo.links l USING aprumo.links k
     WHERE l.type = 'Seller' AND k.type = 'Seller'
       AND l.root = k.root AND l.from_id = k.from_id AND l.id > k.id;
    UPDATE aprumo.links SET owner_slot = true
     WHERE type = 'Seller' AND NOT owner_slot;
    ```

    Links written before the migration keep `owner_slot = false` until that
    `UPDATE`; the executor counts them anyway before writing a new one. The
    `DELETE` writes no Event: the root's chain still shows the removed Link
    as created; note the cleanup outside it.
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
  - `own_group` comes by a role only (no `grant` Link gives it) and is
    never the `group` of a read model: `catalog!` refuses both.
  - With no owner read model over an owner Link and no root policy that
    unlocks a group through its attribute, writing that Link needs only its
    `requires` and the Operation's group (nothing else is at stake).
  - `Authorizer::forbidden` tells whether a `forbid` denies a request
    whatever the permits; `authz::BASE_OWNER_PREFIX` is the id prefix of
    the base owner forbid.
  - **Breaking** (code that builds these by hand or matches them
    exhaustively adds the new parts):
    - `Catalog` has a new field, `owned_views` (`catalog::OwnedViewDecl`);
      `LinkMeta` has `owner_attr` (`None` but for `cedar_attr: owner`).
    - `ReadScope` has a new variant, `Owner`.
    - `PolicyError` has `PermitOnOwnedView` and `HalfOwnedView`;
      `CatalogError` has `OwnedViewWithoutOwner` and `OwnGroupReach` (the
      checks of `catalog!` repeated for a catalog built by hand).
- **Breaking: `Caller` carries its root.** `aprumo_postgres::executor::Caller`
  has a new field, `root`: the root the actor signed in to. Every entry of
  the executor (`execute_call` included) answers 403 (`Denied`) when it is
  not the root it acts on, before reading or locking anything (`read`
  too: nothing about the Object is known yet). `aprumo-axum` fills it; a `Caller` built by hand
  (tests) adds `root: <the root>`.
- **Aggregates** (plan-leitura L4): `scope: aggregate(...)` counts and
  sums by declared combinations of dimensions at
  `GET /r/{root}/views/<name>?by=<combo>&<dim>=<value>`. A group with
  fewer than `k` (at least 5) distinct subjects besides whoever asks, or
  with one subject past `dominance`% (whoever asks left out too), is
  hidden. A change of a dimension or of the subject counts after `grace`;
  so does a row created in someone else's name. Sums are exact (128 bits). By a role, one block (the root);
  otherwise a block per grant on the `scope_type`, never their union. Each
  accepted query writes an Event `aprumo.aggregate.queried`. Past
  `max_rows` (or a shown sum past 128 bits, or past
  `MAX_AGG_FORBID_EVALUATIONS` rows a root `forbid` on `<type>.read` must
  weigh apart, or those ceilings summed across the query's scopes): 422
  `aggregate_too_large`; past 60
  queries a person an hour: 429 `rate_limited`. The macro's doc lists the
  residues it accepts. `base explain <name>` shows scopes, suppression,
  ceilings and residues. `examples/sales` has the report "sales by region
  and month".
  - **Migration 11**: `aprumo.dimension_changes` (the record of changes
    the grace reads; the app only inserts, dated by the database) and
    `aprumo.aggregate_queries` (the hourly counter), both per root with RLS.
  - Every write records, in its transaction, a change of an aggregate's
    dimension or subject on an Object that already existed.
  - `RootPolicies::forbid_names(action)` tells whether a root `forbid`
    names an action.
  - `Authorizer::forbid_checks` gives a `ForbidChecks`: one caller's forbid
    checks of one Operation over many targets, built once (rows Cedar sees
    alike share one evaluation). `Authorizer::forbidden` no longer rebuilds
    the forbids on each call.
  - Creating or removing an owner Link for someone else also needs the
    `group` of every aggregate whose `subject` it is ("do not escalate").
  - `catalog!`'s aggregate checks name the culprit (the Link, the other
    aggregate, the dimension); `decl::aggregate_scope_broken`,
    `aggregate_grant_outside`, `aggregate_differencing_missing` and
    `aggregate_limits_differ` say what they found;
    `MAX_AGG_SCOPES_PER_QUERY` caps the scopes of one query.
  - **Breaking** (code that builds these by hand or matches them
    exhaustively adds the new parts):
    - `ReadScope` has a new variant, `Aggregate` (`decl::AggregateMeta`,
      `AggDim`, `Granularity`, `AggMeasure`, `Dominance`); `ListOrder` has
      `Dims`; `Catalog` has a new field, `aggregate_views`.
    - `PolicyError` has `PermitOnAggregate` and `ResourceForbidOnAggregate`.
    - Declaring an aggregate can make existing Operations answer 403:
      creating a row in someone else's name, or moving its subject, needs
      the aggregate's `group` (move the role to it, or give the group).
    - Aggregates on one type share `subject`, `k`, `grace` and `dominance`
      (a compile error otherwise).
    - `ExecError` has `AggregateTooLarge` (422), `RateLimited` (429) and
      `StoredValue` (a summed value that does not read: 500, never a zero).
- A path through `children(T)` or `links(L)` reads at most `MAX_READS + 1`
  rows per step (past `MAX_READS`, `TooManyReads`, as before, without
  reading the rest).
- `grants` and `views` are reserved: no type takes those names, and no
  Operation's own path starts with them.
- Packaging: each crate ships its `LICENSE` and leaves out `tests/` and
  `testdata/` (a test TLS key among them). `aprumo` depends on exactly
  `aprumo-macros = "=0.2.0"`: the macros emit paths into it.
- `examples/sales` has a snapshot of its whole OpenAPI document (a `GET`,
  both kinds of lists, the report).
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
