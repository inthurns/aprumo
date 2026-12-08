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

Early development (`0.0.x`). This release ships the first building blocks:

- `aprumo::id`: identifiers that always carry their tenant, so cross-tenant
  references fail at construction time.
- `aprumo::commitment`: salted commitments for the event chain, so personal
  data can be erased without breaking audit integrity.
- `aprumo::event`: the per-root Event chain over those commitments, a signed
  (Ed25519) erasure list and a verifier that never reads values.
- `aprumo-postgres`: root isolation enforced by Postgres row-level security,
  and storage of the Event chain.
- `aprumo::catalog` and `aprumo::authz`: what an app declares (types,
  Operations, permission groups, roles) and authorization in
  [Cedar](https://www.cedarpolicy.com/) generated from it: one rule per
  Operation, base forbids that root policies cannot override, root policies
  limited to `access`/`cedar_attr` attributes and context, and a
  "do not escalate" check.
- `aprumo-macros`: `define_type!`, `define_link!`, `define_operation!`
  (typed input, typed handles for `apply`), `define_role!` and `catalog!`,
  with the cross-declaration rules checked at compile time.
- `aprumo-postgres::executor`: runs an Operation in one transaction, in a
  fixed order (authorize, resolve, lock in canonical order, check, apply,
  invariants, write state and Events).

- `aprumo-axum`: one `POST /r/{root}/...` per Operation exposed over HTTP,
  with strict EdDSA access tokens (`at+jwt`) mapped to principals by an
  identity table, a required `Idempotency-Key`, strict JSON bodies, fixed
  answers that never tell what the caller may not know, and an OpenAPI
  document.

Roles give permission groups in the whole root; a `grant(...)` Link gives
groups only on the subtree of the Object it starts from (by `parent`), to a
Person or a Contact. An app where each customer only touches what is theirs
gives customers grants, not roles.

- `aprumo-cli`: the `base` command, as a two-line binary of the app
  (`aprumo_cli::main(DECLARATIONS, catalog())`) behind a `base` feature, run
  with `cargo run --features base --bin base -- check`: `base new` writes new
  declarations with every limit written, `base check` finds what the
  compiler cannot see, `base explain` shows what an Operation locks, needs
  and writes. It never connects to a database.

Connections to Postgres from `aprumo-axum`'s pool are plain: outside a
local network or socket, put TLS in front of the database (or connect
through a TLS-terminating proxy).

The workspace is split into crates with one role each:

| Crate | Role |
|---|---|
| `aprumo` | Core types, declarations and errors. No I/O. |
| `aprumo-macros` | `define_type!`, `define_link!`, `define_operation!`, `define_role!`, `catalog!`. |
| `aprumo-postgres` | Schema, base migrations, per-root transactions with row-level security, the executor. |
| `aprumo-axum` | HTTP API generated from Operations: tokens, routes, OpenAPI. |
| `aprumo-cli` | The `base` command. |

`examples/bank` is an example app that grows with the framework.

The full design (in Portuguese) is in [`docs/design.md`](docs/design.md).
APIs will change until `0.1`.

## License

MIT. See [LICENSE](LICENSE).

## Security

See [SECURITY.md](SECURITY.md) to report vulnerabilities.
