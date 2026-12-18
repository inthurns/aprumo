# aprumo

**A primitives-first framework for business systems, in Rust.**

*Aprumar* (Portuguese): to set something plumb, to keep it straight.
aprumo exists so that business code stays in shape as it grows.

Everything is built from six primitives:

| Primitive | What it is |
|---|---|
| **Object** | Any entity. Knows only itself, its outgoing Links and its parent. |
| **Link** | A relation between two Objects. Every interaction between Objects lives here. |
| **Event** | An immutable record of what happened, chained by hash. |
| **Run** | A unit of work with inputs, outputs and state. |
| **Blob** | Raw content attached to an Object. |
| **Policy** | Authorization rules in [Cedar](https://www.cedarpolicy.com/), deny by default. |

Principles:

- **One way to do each thing.** Drifting from the pattern costs more than following it.
- **Locality.** An action is understandable by opening a single file.
- **Explicit over magic.** No hidden limits, no hidden behavior.
- **Secure by construction.** Tenant isolation, per-operation authorization,
  provenance tracking and data-protection support are part of the base, not add-ons.

## Status

`0.2`: the release that reads. Pin the exact version
(`aprumo = "=0.2.0"`, and the same for every aprumo crate): every `0.x` may
break the API, and the [changelog](https://github.com/inthurns/aprumo/blob/v0.2.0/CHANGELOG.md)
says how to move from 0.1.

### What is ready

- `aprumo::id`: identifiers that always carry their root (tenant), so
  cross-root references fail at construction time.
- `aprumo::event` and `aprumo::commitment`: the per-root Event chain, chained
  by hash over salted commitments, a signed (Ed25519) erasure list and a
  verifier that never reads values.
- `aprumo::catalog` and `aprumo::authz`: what an app declares (types, Links,
  Operations, permission groups, roles) and authorization in
  [Cedar](https://www.cedarpolicy.com/) generated from it: one rule per
  Operation, base forbids that root policies cannot override, root policies
  limited to `access`/`cedar_attr` attributes and context, and a
  "do not escalate" check.
- `aprumo-macros`: `define_type!`, `define_link!`, `define_operation!`
  (typed input, typed handles for `apply`), `define_role!`,
  `define_read_model!` and `catalog!`, with the cross-declaration rules
  checked at compile time.
- `aprumo-postgres`: root isolation by row-level security, the Event chain
  in storage, and the executor. It runs an Operation in one transaction in a
  fixed order: authorize, resolve, lock in canonical order, check, apply,
  invariants, write state and Events. Roles, grants on a subtree,
  delegation to agents, identities and idempotency are part of the base.
- `aprumo-axum`: one `POST /r/{root}/...` per Operation exposed over HTTP. It
  takes strict EdDSA access tokens (`at+jwt`), mapped to principals by an
  identity table, and requires an `Idempotency-Key`. Bodies are strict JSON,
  answers are fixed and never tell what the caller may not know, and it
  builds an OpenAPI document (`openapi::document`) for the app to serve. A
  type that declares `expose: http(read)` is also read one Object at a
  time: `GET /r/{root}/<type>/{id}`, for whoever may `read` it (anything
  else is the same 404), never cached. A read model (`define_read_model!`)
  is served at `GET /r/{root}/views/<name>`, calling it needs its own
  `<name>.view`, in one of three scopes:
  - `scope: read`: a list where each row needs its `read`;
  - `scope: owner(<Link>)`: a list of what is one's own (`<name>.view_own`)
    or, for a manager, a whole root or subtree (`<name>.view`);
  - `scope: aggregate(...)`: counts and sums by declared dimensions, a
    group shown only with at least `k` distinct subjects and none
    dominant, changes counted after a grace period, each query an Event.

  Lists page with an encrypted cursor and no total. In the release,
  answers do not mark values an agent wrote: an app that shows them must
  treat them as untrusted. On `main` (unreleased, plan 0.3), a `GET` and
  each list row carry `provenance` for every attribute not written
  directly by its own author: its origin and how many authors, never who.
- `aprumo-cli`: the `base` command (`new`, `check`, `explain`, `fix`). It
  never connects to a database. On `main`, `base check --trust-lock
  <file>` also holds every `.trust("reason")` of a handler to its line in
  `trust.lock`.

Roles give permission groups in the whole root. A `grant(...)` Link gives
groups only on the subtree of the Object it starts from (by `parent`), to a
Person or a Contact. In an app where each customer only touches what is
theirs, customers get grants, not roles.

### What does not exist yet

- handlers and triggers in a release (they are on `main`, unreleased: plan 0.3);
- `define_agent!`;
- feeds and real time;
- personal data with per-subject keys (DEK) and crypto-shredding of values;
- import of existing data;
- integrations (outbound calls, webhooks);
- Blobs;
- definitive deletion.

### Known limits

- Every ceiling is a named constant: at most 500 writes and 1000 reads per
  Operation, `parent` chains of at most 16 Objects, 24h idempotency window, 90-day
  delegations, 64 KiB request bodies, 24h token lifetime.
- Root policies are fixed when the root is created; there is no way to
  change them yet. They never put the resource `in` an entity (Objects
  have no Cedar parents: a subtree is reached by grants).
- A list examines at most `max_scan` rows a page, and filters apply after
  each row's decision: a page may be short or empty and still have
  `next`. Aggregates have the residues their macro doc lists, and stop at
  `max_rows` (422) and 60 queries a person an hour (429).
- Grants reach the subtree by `parent` only, not teams through `member_of`.
- In the release, a `GET` does not mark values an agent wrote (design
  §4.1): treat what it returns as untrusted wherever it is shown. On
  `main`, it marks them (`provenance`), and a handler cannot act on an
  Object it reached by a Link it was not told to trust (`Tainted`).
- No agent writes a structural Link (`grant`, `member_of`, `cedar_attr`)
  or an `access` attribute: human confirmation of an agent's draft does not
  exist yet.
- No SCIM provisioning: identities are added by Operations.
- Each issuer's JWKS is fetched over HTTPS, never following a redirect (a
  3xx is an error: configure the final URL), and never through a proxy
  from the environment. In production, set `HttpSettings::egress_proxy` to
  the egress proxy with an allowlist (design B5).
- Connections from `aprumo-axum`'s pool to Postgres are plain. Outside a
  local network or socket, put TLS in front of the database, or connect
  through a TLS-terminating proxy.

## Example: a bank

[`examples/bank`](https://github.com/inthurns/aprumo/tree/v0.2.0/examples/bank) is an app that grows with the framework.
Its whole model is one file:

```rust
define_type! { Account {
    attrs: {
        number: Text unique(lookup),
        balance: Money(BRL) init 0,
        frozen: Bool access init false,
    },
    invariants: [balance >= 0],
    actions: { credit: balance += Money+, debit: balance -= Money+ },
    permissions: { read: accounts, reference: payments, create: accounts,
                   credit: payments, debit: payments },
    ops: [open, deposit, freeze, close],
}}

define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder"), requires: [open(from)] }

define_operation! { make on Transfer, group: payments, creates: true,
    callers: [Person, Integration],
    input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
    uses: {
        src: input.src => read + account.debit + link(Debit),
        dst: root.Account[number == input.dst] => reference + account.credit + link(Credit),
    },
    apply: |_transfer, input, src, dst| {
        src.debit(input.amount);
        src.link_debit();
        dst.credit(input.amount);
        dst.link_credit();
    },
}

define_role! { teller: [accounts, payments] }
```

What each Operation may touch is in its `uses`: the executor refuses any
other write. The invariant `balance >= 0` is checked after `apply`, inside
the transaction. Each root narrows authorization with Cedar policies
([`policies.cedar`](https://github.com/inthurns/aprumo/blob/v0.2.0/examples/bank/policies.cedar)):

```cedar
forbid(principal, action == Aprumo::Action::"transfer.approve", resource)
  unless { resource has approvers && principal in resource.approvers };
```

The `base` command is a two-line binary of the app, behind a `base` feature
so that the app itself does not depend on it:

```sh
cargo run -p bank --features base --bin base -- check --src examples/bank/src --policies examples/bank/policies.cedar
cargo run -p bank --features base --bin base -- explain transfer.make
cargo run -p bank --features base --bin base -- new operation account.rename --group accounts --dir examples/bank/src
```

`check` finds what the compiler cannot see (declarations outside the
catalog, shadow Links, root policies that unlock sensitive Operations).
`explain` shows what an Operation locks, needs and writes. `new` writes new
declarations with every limit written.

## Getting started

[`examples/bank/examples/server.rs`](https://github.com/inthurns/aprumo/blob/v0.2.0/examples/bank/examples/server.rs)
is a whole `main`, compiled in CI. In order:

1. **Migrate** as a superuser, once per deploy, with its own connection:
   `aprumo_postgres::migrate(&mut admin)`. The first migration creates the
   roles `aprumo_app` (the app) and `aprumo_shredder` (deletes erased
   values and expired idempotency keys); give them passwords yourself.
   Everything after this step logs in as one of them, never as the
   superuser (not even with `SET ROLE aprumo_app`): the executor refuses
   any other login.
2. **Build the executor** from the app's declarations:
   `Executor::new(app::DECLARATIONS, app::catalog())`.
3. **Create a root** with its policies and first admin, as `aprumo_app`:
   `executor.create_root(&mut client, root, policies, first, "admin-role",
   Identity { iss, sub })`.
4. **Serve**: `HttpConfig::new(HttpSettings { .. })` (issuers with
   `IssuerKeys::Https(jwks_url)`, the egress proxy, and `cursor_key`: 32
   secret bytes, the same in every instance),
   `Api::new(executor, config, Pool::new(app_config))` (with
   `.report_to(..)` for the reasons behind the fixed answers: a refused
   token and why, the executor's error), then
   `axum::serve(listener, router(api, &app::DECLARATIONS))`.
5. **Sweep** expired idempotency keys of each root, as `aprumo_shredder`,
   on a timer: `sweep_idempotency(&mut shredder, root)`.
6. **Run the worker** (unreleased, plan 0.3), one process per partition:
   log in as `aprumo_worker_<n>` (roles of migration 0012; give each a
   password yourself) and run it with the app's own `Executor` (a
   handler's `do` is the app's code) and the TLS connector the worker's
   connection was made with (it cancels a row's statement past
   `ROW_DEADLINE`):

   ```rust
   let cancel = QueryCancel::new(tls.clone()); // NoTls, or your connector
   let settings = WorkerSettings::new(batch, interval, lease, max_attempts, n, cancel)?;
   worker::run(&mut client, &executor, &settings, |r| {
       for (root, code) in &r.failed {
           eprintln!("{root:?}: {code}");
       }
   })
   .await?;
   ```

   The callback gets every round's `Report`, empty rounds included;
   `report.failed` names the roots that failed on their own, with a code
   (a SQLSTATE or the error's name, never a value). `run` returns only
   with the worker's own failure (its login, session, a lost
   connection): restart the process. `worker::partition_of(root)` says which `n` serves a root, and
   `sweep_outbox(&mut shredder, root)` (as `aprumo_shredder`) deletes
   finished rows older than `OUTBOX_RETENTION`.
   [`examples/sales/examples/worker.rs`](examples/sales/examples/worker.rs)
   runs it end to end in CI.

Then read, with a token of someone allowed
([`examples/sales`](https://github.com/inthurns/aprumo/tree/v0.2.0/examples/sales)
has all three):

```sh
# One Object of a type with `expose: http(read)` (anything refused is 404).
curl -H "Authorization: Bearer $TOKEN" https://app/r/$ROOT/order/$ID
# A list: {"rows": [...], "next": <cursor> | null}; follow `next` until null.
curl -H "Authorization: Bearer $TOKEN" "https://app/r/$ROOT/views/my_sales?channel=web"
curl -H "Authorization: Bearer $TOKEN" "https://app/r/$ROOT/views/my_sales?cursor=$NEXT"
# A report: groups per scope, small or dominated groups left out.
curl -H "Authorization: Bearer $TOKEN" "https://app/r/$ROOT/views/sales_report?by=region,created(month)"
```

`Executor::read`, `Executor::list` and `Executor::aggregate` answer the
same without HTTP.

Roles, identities and delegations are given in Rust (`give_role`,
`add_identity`, `delegate`). The `Caller` they take must come from a
verified token, its `step_up_at` from the token's `auth_time` and `acr`.
Setting `step_up_at` by hand skips the step-up: tests only.

## Crates

| Crate | Role |
|---|---|
| `aprumo` | Core types, declarations and errors. No I/O. |
| `aprumo-macros` | `define_type!`, `define_link!`, `define_operation!`, `define_role!`, `define_read_model!`, `catalog!`. |
| `aprumo-postgres` | Schema, base migrations, per-root transactions with row-level security, the executor. |
| `aprumo-axum` | HTTP API generated from the declarations: tokens, Operations, reads, lists, reports, an OpenAPI document. |
| `aprumo-cli` | The `base` command. |

The full design (in Portuguese) is in [`docs/design.md`](https://github.com/inthurns/aprumo/blob/v0.2.0/docs/design.md).
Changes per version are in [`CHANGELOG.md`](https://github.com/inthurns/aprumo/blob/v0.2.0/CHANGELOG.md).

## Releasing

A `v*` tag publishes the five crates through
[`.github/workflows/release.yml`](https://github.com/inthurns/aprumo/blob/v0.2.0/.github/workflows/release.yml), with
crates.io Trusted Publishing (no stored token). After the one-time
bootstrap, nobody publishes by hand.
The workflow relies on this GitHub setup (Settings of the repository):

1. **Tag ruleset** (Rules → Rulesets → New tag ruleset): target `v*`,
   enforcement *Active*, rules *Restrict creations*, *Restrict updates* and
   *Restrict deletions*, bypass list only *Repository admin*. Only an admin
   creates a release tag; nobody moves or deletes one.
2. **Environment `release`** (Environments → New environment):
   *Required reviewers*: the maintainer; *Prevent self-review* off (a single
   maintainer approves their own tag); *Deployment branches and tags*:
   *Selected branches and tags*, with only the tag rule `v*` (no branch).
3. **`main` ruleset** (Rules → Rulesets → New branch ruleset): target the
   default branch, enforcement *Active*, rules *Require a pull request
   before merging* and *Require status checks to pass* (`test`, `cli`,
   `vet`, `deny`). "The tag's commit is on main" means reviewed code only
   if `main` takes nothing else.
4. **Actions** (Settings → Actions → General): *Require actions to be
   pinned to a full-length commit SHA*.
5. **crates.io**: each crate has a Trusted Publisher for this repository,
   workflow `release.yml`, environment `release`, and has "Trusted
   Publishing only" on (done for 0.1.0: "Setup" in
   [`docs/release.md`](https://github.com/inthurns/aprumo/blob/v0.2.0/docs/release.md)).

To release: bump `version` in the workspace `Cargo.toml` (and the internal
dependency versions), add the version to `CHANGELOG.md`, merge to `main`,
then tag that commit `vX.Y.Z` and approve the `release` deployment.
The workflow refuses a tag whose commit is not on `main` or whose version
differs from the crates', and stops before building if the environment,
the tag ruleset or the `main` ruleset above is missing.

## License

MIT. See [LICENSE](https://github.com/inthurns/aprumo/blob/v0.2.0/LICENSE).

## Security

See [SECURITY.md](https://github.com/inthurns/aprumo/blob/v0.2.0/SECURITY.md) to report vulnerabilities.
