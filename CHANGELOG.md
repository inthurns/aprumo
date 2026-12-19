# Changelog

Every `0.x` may break the API: pin the exact version. This file says what
changed and how to move.

## Unreleased

### Added

- Human confirmation, first part (schema, versions and hashes; the
  executor's `propose`/`confirm` come later in 0.4):
  - `aprumo-postgres` migration 0018: `objects.version` (null at creation
    and for every Object written before 0.4, +1 on each update, set only by
    a trigger; creating or removing a Link of the app counts at its `from`;
    the base's Objects and Links never count) and the tables
    `aprumo.confirmations`, `confirmation_views`, `confirmation_step_ups`
    and `confirmation_counts`, under root isolation, worker partition and
    the new SQLSTATE `AP012` (a confirmation is born pending, what it asks
    never changes, it closes once, only a person confirms and only before
    it expires; the agent, the person or role it is for, and whoever sees
    it are principals of the right kind; only the shredder deletes and only
    past the retention; a count opens only in the current hour, in UTC,
    and only the current hour grows, never down; no `TRUNCATE`). The
    retention bound is one SQL function, `aprumo.confirmation_retained_since()`.
    Its `CHECK` on `objects` is added `NOT VALID` and validated by
    `migrate()` after the migrations commit. The new tables are in
    `BASE_GRANTS`: `begin_root` refuses a login that reaches any grant
    beyond them.
  - `aprumo_postgres::executor::{CONFIRM_TTL, CONFIRMATION_RETENTION,
    CONFIRMATION_SWEEP_BATCH, ConfirmationSweep, sweep_confirmations}`: run
    `sweep_confirmations` as the shredder, per root, as you run
    `sweep_idempotency`; it returns how many confirmations and how many
    count windows it deleted.
  - `aprumo::confirmation`: `ConfirmationId`, `DisplayHash`, the hash
    domains and `decl_hash`, `op_hash`, `display_hash` (SHA-256 over a
    canonical JSON, a subset of RFC 8785: integers up to 2^53 − 1 only),
    `SUSPICIOUS_CHARS` (Unicode `Bidi_Control` and
    `Default_Ignorable_Code_Point`), `is_suspicious`, `suspicious_chars`.
  - `aprumo::wire::encode_input`: the canonical JSON of an input, every
    declared field present (an absent optional one as `null`).

- Human confirmation, second part (macros, catalog and the two base
  policy sets; the executor's `propose`/`confirm` come later in 0.4):
  - `define_operation!` takes `agents: allow | confirm | never` (omitted is
    `never`, as before) and `writes_access: [attr, ...]`; `define_type!`'s
    `display` now has an effect (the confirmation view names a target
    shown without `read` by its `display` attributes).
  - `aprumo::catalog::Agents { Never, Allow, Confirm }`.
  - `aprumo::run::WritesAccess` (the bound of an `access` setter, through
    a trait `define_type!` writes per `access` attribute, whose error names
    the attribute and the type; sealed by convention, the executor refuses
    regardless) and `aprumo::run::AttrMarker` (an attribute's marker type).
  - `aprumo::authz::Entry { Direct, Handler, Proposal, Confirmed(_) }`,
    `Authorizer::authorize_entry`, `forbidden_entry`,
    `forbidden_for_agent_entry`, `forbid_checks_entry`, `base_text_entry`
    and `CONFIRMED_BY`. The base has two policy sets: the `execute` one
    (`Direct`, `Handler`) denies agents in `agents: never` and
    `agents: confirm`; the confirmation one (`Proposal`, `Confirmed`) only
    in `never`. The root's policies are the same in every entry.
  - The base group `aprumo.confirmations_own`, accepted in `define_role!`
    next to `aprumo.inbox_own`.
  - `base explain` prints the `agents:` line (`never`, `allowed`,
    `refused at run time (...)` or `confirm — 202 on the call (...)`).

### Changes

- **Breaking (macros and catalog), with the way through:**

  | What | Way through |
  |---|---|
  | `OperationDecl.agents` is `Agents`, not `bool`; `OperationMeta` gains `agents`, `writes_access`, `unlinks`, `agent_structural`; `AttrMeta` gains `display`; `Link` gains `const TO`, `Type` gains `const PARENT` | read `agents == Agents::Allow`; use the macros |
  | `agents: allow` on an Operation that creates or removes a structural Link (`grant`, `member_of`, `cedar_attr`) does not compile | `agents: confirm` (or `never`) |
  | `agents: allow` writing through an `agents: confirm`/`never` Operation, or `confirm` through `never`, does not compile | make the outer `agents:` match |
  | `agents: confirm` on a `sensitive` Operation, or with `writes_access` (its own or a nested one's), does not compile | `agents: never` |
  | `agents: confirm` with a path from a `personal` input field to `unique` (lookup, setter, creation, `reveals`) does not compile | `agents: never`, or find the target by `Id` |
  | `agents: confirm` showing a target without `read` whose type has no `display` attribute (its `self` and the parent of a `create` included; principals exempt) does not compile | mark `display`, or ask `read` |
  | writing an `access` attribute without `writes_access` does not compile (E0277 on the setter); `creates: true` with an `access` field in the input needs it; an action over an `access` attribute does not compile; at run time an `access` write `writes_access` does not cover is `Denied` for every caller | `writes_access: [attr]` on the Operation |
  | `agents: confirm` needs `aprumo.confirmations_own` in some role, and so does any handler (`system` or `causer`) that delivers and that an agent can set off; a `system` one needs it in its `owner` role | add the group in `define_role!` |
  | the setters and the `self` handle are generic over the Operation (`AccountSet<'a, Op>`, `Settable::Set<'a, Op>`, `AccountFreezeSelf<'a, Op>`) | name `AccountSet<'_, AccountFreeze>` or `AccountFreezeSelf<'_, AccountFreeze>` in hand-written `apply` helpers |
  | `confirmed_by` in an Operation's `context:` (macro and `Catalog::check`) is refused | rename it |
  | `Authorizer::authorize` (and `forbidden`, `forbidden_for_agent`, `forbid_checks`) deny a `Request.context` that carries `via` or `confirmed_by`; the executor no longer inserts `via` | `authorize_entry` with the `Entry` |
  | the Cedar schema of every action has `confirmed_by?: Person`; a confirmed call is `via == "direct"` with `confirmed_by` | nothing in a root policy breaks; require a confirming person with `context has confirmed_by` |
  | a handler's `ops`, or an `op!`, naming an `aprumo.*` Operation (`op!(aprumo.confirmation.confirm, ..)`) is refused with its own message | call only the app's Operations |
  | `aprumo-postgres` worker: a `system` handler's call of an Operation that declares `writes_access` dies `call_structural`, whatever its `structural` says; an undeclared `access` write dies `denied` | keep `access` writes out of `system` handlers (as in 0.3) |
  | `examples/bank`: `open`, `appoint`, `dismiss` are `agents: confirm`, `freeze` declares `writes_access: [frozen]`; `examples/sales`: `place` is `agents: confirm`, `Store.name` is `display` | — |

- `aprumo-postgres`: every `UPDATE` of an Object of the app now also
  writes its `version`, and every Link of the app created, removed or
  moved writes its `from` (one more row update in the same transaction).
  Measured on Postgres 17 (`objects_version_cost`, the perf job): the same
  load on a database migrated with 0018 and on one migrated only up to
  0017, means of 5 000 statements, five runs. An `UPDATE` of an Object of
  the app: −52 to +41 µs (median +12 µs, within the noise of a 200–280 µs
  statement). Creating a Link of the app: +39 to +190 µs (median +79 µs),
  the update of its `from`. Base Objects and Links: within the noise (−62
  to +111 µs).
- `aprumo-axum`: a token whose `act` holds another `act` (a chain of actors,
  RFC 8693) is refused with 401, like any invalid token. Before, the inner
  `act` was ignored and the outer agent acted for `sub`.
- `aprumo-postgres`: in the inbox (`Executor::inbox`, `message`,
  `read_message`, `archive_message`) and in `Executor::renounce_grant`, a
  caller the authorization does not authenticate is now `Unauthenticated`
  (401 over HTTP), as in Operations and reads: an agent with no valid
  delegation (an `act` other than the one registered), an agent with its
  own `sub` and no `act`, an agent for a role it no longer holds, and a
  person with `on_behalf_of`. Before, these answered `Denied` (403) to any
  of them before checking who called. An agent with a valid delegation is
  still refused with `Denied`.

## 0.3.0

Reactions: handlers that run after an Operation (`define_handler!`), with
`after` (a duration or business days of a calendar), schedules (`Tick`),
messages to a person's inbox (`deliver`), and who wrote each value
(provenance, `Tainted`), run by a worker in `aprumo_postgres::worker`.

**No new crate.** The worker is a library module of `aprumo-postgres`
(`aprumo_postgres::worker`), run from a binary of the app: the app's own
`Executor` runs it, because a handler's `do` is the app's code.

### Upgrading from 0.2, in order

1. **Pin `=0.3.0`** in every aprumo crate (`aprumo`, `aprumo-macros`,
   `aprumo-postgres`, `aprumo-axum`, `aprumo-cli`).
2. **Fix the code** (the breaking changes below), then run `base fix`
   (the app's `base` command), or the `base-fix` binary of `aprumo-cli`
   when the app does not compile: it rewrites each `define_operation!`'s
   `triggers` from the sources alone and leaves everything else as it is.
   `triggers` is required and exact once the catalog lists a handler: an
   Operation that wakes a handler and does not list it, or lists one it
   does not wake, is a compile error pointing at the Operation's entry in
   `catalog!`, with the list to write. The compiler may show one such
   error per build: `base fix` writes them all at once.
3. **Run `migrate()` as superuser** (`aprumo_postgres::migrate`), once:
   - **0012**: the outbox (`aprumo.outbox`), the worker's index
     (`aprumo.work_index`), `aprumo.partition_of`, the roles
     `aprumo_worker` and `aprumo_worker_0` to `aprumo_worker_3`, and a
     restrictive partition policy on every root table;
   - **0013** and **0014**: `aprumo.schedules` (one row per root and
     `Tick` handler, with the identity of the schedule that wrote it),
     `work_index.next_tick`, `ticks_since` and `waiting`, `outbox.waits`;
   - **0015**: `objects.attr_meta` and `links.provenance` (nullable
     `jsonb`); their `CHECK`s are added `NOT VALID`, so the migration
     reads no old row;
   - **0016**: messages (`aprumo.Message`, a base Object with the Links
     `aprumo.MessageTo` and `aprumo.MessageAbout`; triggers only, no new
     table, no backfill);
   - **0017**: the partial index `outbox_dead`, the column
     `work_index.busy_until` (with a default, no backfill) and
     `outbox.backfill_requeued`.

   After the migrations commit, `migrate()` builds the inbox's index
   `message_to` `CONCURRENTLY` (a build cut short is dropped and built
   again by the next call) and validates the `CHECK`s of 0015, without
   holding the writes.

   **What the operator sees in `migrate()`:** it records the migrations
   first, in one transaction; then it builds the inbox's index
   `CONCURRENTLY` and validates the `CHECK`s of 0015. Both wait, without a
   limit, for the transactions already open on `aprumo.links` and
   `aprumo.objects` (close the long ones), and hold a snapshot while they
   read. If one fails, the migrations stay applied and
   `Error::IndexNotBuilt { name, source }` or
   `Error::CheckNotValidated { name, source }` says what and why: run
   `migrate()` again. Until then the inbox only reads more slowly.
4. **Give each `aprumo_worker_0` to `aprumo_worker_3` a password** out of
   band, as for `aprumo_app`.
5. **For each root that exists, before starting the worker** (list them
   with `SELECT id FROM aprumo.roots` as superuser, since row-level
   security hides them from `aprumo_app`, or from the app's own registry
   of roots):
   - run `Executor::backfill_provenance(&mut app, root)` (as `aprumo_app`)
     until it returns `done`. Each call is one short transaction of at
     most `BACKFILL_BATCH` (200) Objects and as many Links; it can stop
     and start again anywhere. Until then, a value from before reads as
     `many` authors, and a handler that judges a Link with no provenance
     dies `provenance_unknown` (the backfill puts those rows back by
     itself once the root is filled, see below);
   - then call `Executor::schedule(&mut app, root)` once, **always**,
     whether or not the app has a `Tick` today: it writes the root's row
     of the worker's index, without which the worker never visits the
     root (a root that never woke a handler has none). `create_root`
     does both for every new root.
6. **If any handler delivers** (`deliver(...)` in its `do`), give
   `aprumo.inbox_own` to the roles whose people read their inbox:
   `define_role! { seller: [selling, aprumo.inbox_own] }`. `catalog!`
   refuses a `deliver` when no role has it.
7. **Run the worker**, one process (or task) per partition, each logged
   in as its `aprumo_worker_<n>`, in a Tokio runtime with timers
   (`rt` and `time`):

   ```rust
   // Built ONCE, at process start, and shared with the HTTP server.
   let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
   // The connector the worker's connection was made with (NoTls, or yours).
   let cancel = QueryCancel::new(tls.clone());
   let settings = WorkerSettings::new(batch, interval, lease, max_attempts, n, cancel)?;
   worker::run(&mut client, &executor, &settings, |report| {
       for (root, code) in &report.failed {
           eprintln!("{root:?}: {code}");
       }
   })
   .await?;
   ```

   Build **one** `Executor` at process start (it orders processes as
   writers of `Tick` schedules by its start: a second one built later
   makes the process look newer than it is). The HTTP server writes
   schedules too, through `create_root`. Run `sweep_outbox(&mut shredder,
   root)` as `aprumo_shredder` on a timer, as `sweep_idempotency`.
   `worker::partition_of(root)` says which `n` serves a root.

### What is new

**Handlers.**

- **`define_handler!`**: `on` an Operation's own Event (`<type>.<op>`), an
  Object's (`<Type>.created`, `<Type>.<change>`, `<Type>.updated`), a
  Link's (`<Link>.created`, `<Link>.removed`), or a schedule
  (`Tick("<cron>"[, tz: <calendar>])`); `as: causer` (the authority of
  whoever caused the Event, as a snapshot of their grants) or
  `as: system(owner: <role>, ops: [...])`; `uses` (`self` and Links from
  it, `read`/`reference`); an optional `after`; and a `do` with only
  `guard!(cond)?`, `op!(<type>.<op>, target[, <Type><Op>Input { ... }])`
  and `deliver(...)?`. The first that fails fails the run, even if its
  `Result` is dropped. Targets are `Handle`s branded with their run; an
  `Id` in an input comes only from `.id()` of a clean one. A `system`
  handler's `ops` is exact; none of them is `sensitive`, structural, or
  without `System` among its `callers`, and its `owner` holds the group of
  each.
- **`catalog! { handlers: [...], calendars: [...] }`** checks at compile
  time that each kind is generated by a listed Operation (else it names
  the closest), each `op!` names a listed Operation, a `system` owner is a
  listed role, no handler leads back to an Operation that wakes it (the
  cycle is shown), and no `system` handler calls an Operation that wakes
  a `causer` one.
- **`<Type>.updated` is costly**: every Operation that writes the type
  wakes it, and an `op!` on the same type in that handler is a cycle
  (refused) even behind a `guard!`. Prefer an Operation's own Event.
- **The outbox:** an Operation writes, in its own transaction, one row
  per (Event, handler) it wakes. A root with `MAX_PENDING_PER_ROOT`
  (10 000) rows in its queue refuses the Operation whole:
  `ExecError::TooManyPending`, a fixed 429 `{"error":"too_many_pending"}`.
  A row deeper than `MAX_HANDLER_DEPTH` (8), of a `causer` handler woken
  by the base, or whose snapshot passes `MAX_SNAPSHOT_GRANTS` is born
  `dead`.
- **The worker** (`aprumo_postgres::worker::{run, run_round,
  run_pending, lag, skipped_ticks, sweep_outbox}`) logs in as
  `aprumo_worker_<partition>`, reads `uses` again with the authority of
  now, runs the `do` under `DO_TIME_LIMIT`, checks every call against the
  declaration again and runs them all or none. Delivery is at least once,
  the effect once (each call has the base's own idempotency key).
  Each row ends `done`, `skipped` (Event `aprumo.handler.skipped`) or
  `dead` (Event `aprumo.handler.dead`), with a reason code; the table of
  codes is in the module docs of `aprumo_postgres::worker`, in
  `DeadRow` and in `define_handler!`'s docs. A transient failure
  (`TRANSIENT_SQLSTATES`: `40001`, `40P01`, `57014`, `25P04`, `55P03`)
  gives the row back, with the SQLSTATE saved; past `max_attempts` it
  dies `max_attempts:<SQLSTATE>` (`max_attempts` alone when the last
  failure had no code).
- **Fairness and isolation:** a round serves at most `MAX_ROOTS_PER_ROUND`
  roots, oldest due first, at most `batch` rows each. A root that fails
  on its own is counted in `Report::failed_roots` and named in
  `Report::failed` (root, SQLSTATE or the error's name; never a value),
  and the round goes on. Only the worker's own failures end it: the
  session, the login, a privilege (`42501`) or an authentication (class
  `28`) refused, a calendar's zone, the clock, `TooManyStuck`, a lost
  connection.
- **A row's work has a deadline:** its transaction runs at most
  `ROW_DEADLINE` (3 s, from its start), the Operations its `op!` calls
  included; each lock waits at most `ROW_LOCK_TIMEOUT` (1 s), and the
  worker's short transactions wait at most `WORK_INDEX_LOCK_TIMEOUT`
  (500 ms) for the root's row of the index, all well under the 5 s
  `transaction_timeout` whose end closes the session. Past the deadline
  the worker cancels the running statement (`57014`, transient) through
  `QueryCancel`, again every `ROW_CANCEL_EVERY` (250 ms) until the work
  ends. A cancel still on its way when the row ends is awaited (up to
  `CANCEL_SEND_LIMIT`, 2 s) and absorbed by short statements of no root
  (`CANCEL_SETTLE`, at most `MAX_SETTLES`). This bounds a late cancel, it
  does not rule it out: a signal later than all of that can still cancel
  a statement of the next row, possibly of another root, and that row
  fails transiently and comes back; never a change made by half.
  **At start, `run` checks the cancel works:** it cancels a
  statement of its own (`CANCEL_PROBE`) and refuses to start
  (`WorkerError::CancelNotSent`, `CancelNotTaken`) when the cancel
  cannot be sent or never lands (a pooler in between, a connector that
  does not reach the server).
- **A root whose row is in work comes last:** the lease marks
  `aprumo.work_index.busy_until`, and the end of the row clears it; a
  root whose worker lost its connection (or whose row was given back)
  waits behind the partition's other roots until that lease ends.
- **`Executor::retry_handler`** (`aprumo.handler.retry`): a person of
  `role_admin`, stepped up, puts one `dead` row back to `pending`; a row
  born dead is refused (`Conflict`). **`Executor::dead_handler_rows`**
  and **`dead_handler_rows_after(.., cursor)`** read the `dead` rows by
  page (`MAX_DEAD_ROWS`, 100, newest first), with why each died
  (`DeadRow::reason`) and whether it was born dead (`BORN_DEAD` lists
  those codes); same gate, the membership lock taken shared.
- A handler call's idempotency keys live `OUTBOX_RETENTION` (30 days), as
  long as `sweep_idempotency` keeps them; `sweep_outbox` deletes `done`
  and `skipped` rows older than that.
- **`context.via`** in every Cedar request: `"handler"` when the worker
  runs a handler's Operation, `"direct"` otherwise. A root policy may test
  it (`forbid ... when { context.via == "handler" }`).
- The Event of an Operation a handler runs carries `aprumo.handler` and
  `aprumo.cause` (the `seq` of the Event that woke it).
- **The worker's API:** `WorkerSettings::new(batch, interval, lease,
  max_attempts, partition, cancel)` checks every value against its
  ceiling (`SettingsError`, `#[non_exhaustive]`, names the refused one) and takes a
  `QueryCancel::new(tls)`, built from the TLS connector the worker's
  connection was made with (the cancel opens a connection of its own);
  it is `Clone` and `Debug`. `worker::run(client, executor, settings,
  report)` runs rounds until the worker's own failure (`WorkerError`,
  `#[non_exhaustive]`: `WrongLogin`, `WrongPartition`, `TooManyStuck`,
  `UnknownZone`, `ClockAhead`, `CancelNotSent`, `CancelNotTaken`,
  `Storage`) and hands each round's `Report` (`done`, `skipped`, `dead`,
  `retried`, `lost`, `ticks`, `skipped_ticks`, `failed_roots`, `failed`)
  to the callback. `worker::partition_of(root)` gives a root's partition.
  It needs a Tokio runtime with `rt` and `time`.
- **Handler types** (`aprumo::handler`): `HandlerMeta` (`on: On`, `after`,
  `calls`, `trusts`, `delivers`), `HandlerEvent` (`kind: On`, `at:
  EventAt`), `Handle`, `Tainted`, `TargetTrust`, `Calls`, `HandlerStop`
  (why a `do` stopped), `PersonPrincipal` (the `to` of a Link `-> Person`
  in a handler); in `aprumo_postgres::executor`, `DeadRow`, `DeadCursor`
  and `BORN_DEAD`.
- At `MAX_STUCK_RUNS` stuck `do` runs (per process) the worker stops
  (`TooManyStuck`). A row of a handler this binary does not know goes
  back to wait (during a deploy). At most `MAX_CALLS_PER_RUN` (64) `op!`
  and `deliver` together per run.

**Time: `after`, calendars and `Tick`.**

- **`after:`** a duration (`after: 30m`, 1 s to `MAX_AFTER`, 365 days) or
  `after: N business_days(<calendar>)` (1 to `MAX_BUSINESS_DAYS`, 200).
  A count that ends more than `MAX_AFTER_DAYS` (365) days later is born
  `dead` (`after_too_far`). A row of an `after` not yet due waits outside
  the queue, within `MAX_WAITING_PER_ROOT` (100 000): past it the
  Operation is refused whole (`ExecError::TooManyWaiting`, a fixed 429
  `{"error":"too_many_waiting"}`). Due, it enters the queue when there is
  room.
- **`define_calendar!`** (`weekend`, a `holidays` file, `tz`, all
  required). The holidays file is the whole truth: past its last date
  every weekday is a business day; `base explain <calendar>` shows the
  last one. Time zones come from Postgres: a worker refuses to start
  (`WorkerError::UnknownZone`) when a calendar's zone is unknown there,
  and `Executor::new` refuses (`StartError::Calendar`) a calendar written
  by hand that `define_calendar!` would refuse.
- **`on: Tick("<cron>"[, tz: <calendar>])`**: five fields, checked at
  compile time (no seconds: `MIN_TICK` is one minute; a cron that never
  fires is refused). A `Tick` handler acts as `system`, with no `self`, no
  `uses`, no `after`, and reads no Objects. Missed firings fire once.
- **Deploys that change a `Tick`:** the worker reschedules a new or
  changed `Tick` (cron or zone) from now, the first time a process started
  after the last one that did visits the root. A process started earlier
  neither fires nor rewrites a schedule it reads differently, and says so
  in `Report::skipped_ticks` and in `worker::skipped_ticks` (a read to
  poll, like `lag`). Restart the new processes after the last old one
  exits. A process whose start is more than `MAX_CLOCK_AHEAD` (60 s)
  ahead of the database's clock aligns nothing, and `run` refuses to
  start (`WorkerError::ClockAhead`).

**Provenance and `Tainted`.**

- **Every write records who wrote each value:** per attribute, its
  origin (`direct`, `by_agent`, `system`, `imported`), its authors (up to
  `MAX_AUTHORS`, 16, then `many`) and who wrote it; per new Link, its
  origin and the authors of whoever chose its `to`. Base Objects (roles,
  members) and Links the base writes keep none.
- **Reads show provenance, never who:** a `GET` of an Object and each
  list row gain `"provenance": { "<attr>": { "origin": "...", "authors":
  "<n>" | "many" } }` for each attribute not written only by whoever
  wrote it; the key is absent when there is none. In the OpenAPI
  document.
- **Setters take what the value came from** (`set_x(value: impl
  Given<T>)`, `Given` sealed): `input.x` (an `Input<T>`, the caller's), a value read with
  its authors (`target.view().with_authors().x()`, an `Authored<T>`), or
  any other `T`, which is *derived*: its authors are the caller's with
  those of every attribute the Operation read. A literal is derived too.
  The executor holds each claim to the value it names (the input's field,
  or the attribute as loaded); anything else counts as derived, so app
  code cannot make up a cleaner author. `check` and `apply` are handed
  only what the declaration lets them read, also in an Operation written
  by hand. The types are in `aprumo::provenance`: `Authors`,
  `Provenance`, `Source` (opaque: `Source::derived()` is the only one app
  code builds; `Source::claim()` reads a `Claim`, `#[non_exhaustive]`:
  `Derived`, `Input { field }`, `Read { object, attr }`), `Input`,
  `Authored`, `Given` and `WriteArg` (both sealed: the base implements
  them, for the value types it stores; a delta of an action is an input
  field or derived), `MAX_AUTHORS`, `system_author`.
- **`Tainted` in handlers:** `self` and targets along a structural Link
  are clean; a target along a `ref` Link arrives as `Tainted<...>`:
  readable (`iter()`, `len()`, `view()`), but no `.id()` and never an
  `op!` target or a `deliver` recipient until cleared.
  `x.if_authored_by_causer()?` (`as: causer` only) and `x.if_trusted()?`
  give the clean handle or end the run `skipped` (`untrusted`);
  `x.authored_by_causer()` and `x.trusted()` give an `Option`, so the run
  passes over that Object. `value.trust("reason")` on a whole `op!`
  argument trusts it on purpose. A structural Link written by an agent,
  imported, or by an unknown writer: `skipped` (`untrusted`) before the
  `do`; with no provenance stored yet: `dead` (`provenance_unknown`).
- **Key input fields need a clean value:** an `op!` input field that the
  called Operation finds Objects by takes only an id of a clean handle or
  `value.trust("reason")`. The worker checks it again, one `.trust` per
  call (`call_untrusted`, `trust_undeclared`).
- **`base check --trust-lock <file>`** lists every `.trust` (file, line,
  handler, reason) and fails for one with no entry in the lock, for an
  entry that matches none, and when the sources use `.trust` and no lock
  is given. An entry is `<handler> op<i>.<argument> #<k> <hash> <reason>`
  (or `<handler> deliver<i>.to #<k> <hash> <reason>`; see
  `aprumo_cli::trust`, whose `TrustUse` names each one by its
  `TrustCall`). Keep `trust.lock` under CODEOWNERS and run the check in
  CI.
- **The base writes for each owner as its own author**
  (`aprumo::provenance::system_author(owner)`): what a `system` handler of
  one owner writes is not trusted by a `system` handler of another.
- **`Executor::backfill_provenance`** fills what was written before 0.3.0
  (step 5 above). Each batch that fills anything leaves an Event
  `aprumo.provenance.backfill` with its counts. Once a root is filled, it
  puts the root's `provenance_unknown` rows back to `pending`, up to
  `BACKFILL_BATCH` per call and within `MAX_PENDING_PER_ROOT`, each row
  once only (`Backfill::requeued`). A Link whose Event was erased is
  backfilled `many` with no writer, and is never clean.

**`deliver` and the inbox.**

- **`deliver(person, fields: [..], channel: inbox)?`** in a handler's
  `do`: a message to a person's inbox about `self`. `person` is a clean
  handle of a `Person` (a target along a structural Link, or a `ref` one
  cleared). `fields` are attributes of `self`'s type, at most
  `MAX_DELIVER_FIELDS` (16), and need `self => read`. A `Tick` delivers
  nothing; `channel: email` comes in 0.8.
- **No oracle, per person:** each person must, by their own roles and
  grants now, read every Object the handler read, read `self` (or
  reference it with `fields: []`) and reference every other Object it
  took (a person it took, an `aprumo.Principal` of the base, needs none).
  Who cannot is left out without an Event or a reason. One
  `aprumo.message.delivered` per run that asked for deliveries, whoever
  got a message (fields `handler`, `subject`, `messages`, `to`), so the
  count of Events never tells who could read. The Event lists in `to`
  who got a message: `aprumo_app` reads `aprumo.events`, so **show a
  recipient only their own entry of `to`, and the whole list only to an
  admin** (the missing name of a co-recipient tells who could not read). A run that comes back
  after its messages were written files the new ones under the same
  Event.
- **An agent's run delivers nothing in 0.3:** a run an agent set off,
  down the whole chain of handlers, dies `deliver_by_agent` when its `do`
  asks for a `deliver`. It comes back with the confirmations of 0.4.
- **Nothing is copied:** a message stores the handler, the field names
  and Links to the person and to `self`; each read reads the fields again
  with the reader's authorization now.
- **Routes**, mounted in every app: `GET /r/{root}/views/aprumo.inbox`
  (not archived, newest first, 50 a page, `cursor` only),
  `GET /r/{root}/messages/{id}`, `POST /r/{root}/messages/{id}/read` and
  `POST /r/{root}/messages/{id}/archive` (409 when already so). Without
  `aprumo.inbox_own`: 403 before anything is looked at; another person's
  message, none or a malformed id: the same 404. Only people read their
  own inbox; an agent gets 403. Executor: `Executor::{inbox, message,
  read_message, archive_message}`. Events `aprumo.message.read` and
  `aprumo.message.archive`.
- **Listen to the Operation, not the Link:** a handler on
  `<Link>.created` reaches every Link of that kind on `self`; with N
  mentions it would deliver N² messages. Listen to the Operation's Event
  (`on: comment.post`).

**CLI.**

- `base fix` and the `base-fix` binary (step 2), which also read handlers
  with `deliver`. `base explain` shows the kinds each Operation may
  generate and the handlers it wakes; `base explain <handler>` explains a
  handler (its `after`, the next firing of a `Tick`, each `deliver`);
  `base explain <calendar>` its weekend, zone and last holiday.
  `base check` finds a `define_handler!` or `define_calendar!` outside
  the catalog, and checks `trust.lock`.

**Aggregates.** The grace now also covers editing a summed value,
removing the subject, and changing what a root `forbid` on `<type>.read`
reads (an `access` attribute or a `cedar_attr` Link). A row sealed within
the grace never counts, and its whole scope answers no group until the
grace passes; a removed subject keeps counting until then. New ceiling:
`MAX_AGG_LINK_CHANGES` (5 000) `cedar_attr` Link changes to undo in one
query, past it the fixed 422. No code change.

**Example.** `examples/sales` has handlers of every kind: `as: causer`
with `op!` and `deliver`, `as: system` with `after: 2
business_days(br_business)`, and a weekday `Tick` in São Paulo time.
`examples/sales/examples/worker.rs` runs the worker end to end, in CI.

### Breaking changes (against 0.2.0)

Code that builds the base's structs by hand adds the new fields.

- **`apply` and `check` get `input` as `<Marker>Given`**, whose fields
  are `Input<T>` (`Option<Input<T>>` for optional ones), not the input
  struct. It derefs to `T`, compares with `T` and passes straight to
  setters, actions and named writes, so most code compiles as it is;
  where a plain `T` is needed, dereference (`*input.amount + fee`).
- **Setters take `impl Given<T>`**: a `Text` setter takes a `String`, a
  `&str`, an `Input<String>` or an `Authored<String>`, no longer any
  `impl Into<String>`.
- **`Loaded`** gains `provenance` (build it with `Loaded::new`);
  `Effect::Action` and `Effect::Set` gain `source`;
  `decl::Write::effect` takes a `Source`; `wire::encode_object` takes the
  `&Loaded` (was its id and attributes); `run::set`, which generated
  code calls, takes a `Source`; `ApplyContext` hands `apply`
  only what the declaration lets it read (`self` with no attributes
  without a `self => read` target; a target without `read` with only the
  attribute a `reveals` answers from).
- **`OperationMeta`** gains `event`, `kinds`, `structural`, `system` and
  `triggers`; **`LinkMeta`** gains `structural`; **`Declarations`** gains
  `handlers` and `calendars`.
- **Errors:** `ExecError` gains `TooManyPending`, `TooManyWaiting`,
  `StoredProvenance` and `StoredOrigin`; `StartError` gains `Calendar`;
  `Error` gains `UnknownZone`, `LocalTime`, `IndexNotBuilt` and
  `CheckNotValidated`. **`Error` and `StartError` are
  `#[non_exhaustive]`**: a `match` on them needs a `_` arm. `ExecError`
  stays exhaustive (each variant has its own HTTP answer).
- **Reserved names:** no declared name may start with `aprumo`; no
  Operation may take a name of the base (`role.give`, ...); `messages`
  and `handlers` join `RESERVED_PREFIXES` (a type `Messages`/`Handlers`
  or a route starting with one); an Operation's `context` cannot have
  `via` (`CatalogError::Reserved` for a hand-built catalog); `apply` and
  `check` refuse names starting with `__aprumo`; a view cannot have an
  attribute named `id` or `with_authors`. Rename any that does.
- **Cedar:** every action's `context` has a required `via: String` in the
  generated schema (existing policies keep working).
- **HTTP:** an `Idempotency-Key` starting with `aprumo/` is the base's
  own: 400 (`BadIdempotencyKey`). Two new fixed 429s,
  `{"error":"too_many_pending"}` and `{"error":"too_many_waiting"}`. A
  `GET` and each list row carry a `provenance` key when an attribute
  needs it (clients ignore keys they do not know).
- **`create_root` signs as the root's own `System` principal** (the one
  `system` handlers act as), not `System` id 0: the root's first Events
  name another actor.
- **`aprumo-cli` as a library:** `check::Finding` gains `TrustListed`,
  `TrustUnlocked`, `TrustStale` and `TrustLockMissing`, so a `match` on
  it adds arms.

### Known limits of 0.3

- `call` (outbound) and `deliver` by e-mail come in 0.8.
- The inbox is for people only: agents get 403, and a run an agent set
  off delivers nothing (`deliver_by_agent`) until 0.4.
- A handler on `<Link>.created` gives N² messages for N Links: listen to
  the Operation.
- `dead` rows have no HTTP route (read them with `dead_handler_rows`, as
  `role_admin`): the feed comes in 0.7.
- A `Tick` reads no Objects.
- The Event chain still lists the actor alone as each field's author
  (format v1); per-attribute authors live in `attr_meta`.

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
