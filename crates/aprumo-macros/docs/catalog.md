Lists everything the app declares and generates `pub fn catalog() ->
Catalog` and `pub const DECLARATIONS`.

```rust,ignore
aprumo::catalog! {
    types: [Account, Transfer],
    links: [Debit, Credit, Holder, Approver],
    operations: [account.open, account.deposit, transfer.make],
    roles: [teller, manager],
    read_models: [accounts],     // define_read_model!, optional
    handlers: [notify_large],    // define_handler!, optional (since 0.3)
    calendars: [br],             // define_calendar!, optional (since 0.3)
    role_admin: staff,
}
```

- Every declaration the app uses is listed; `base check` finds one that is
  not.
- `grants`, `views`, `messages` and `handlers` are the base's: no type is
  named after one, and no Operation's own path starts with one.
- No name starts with `aprumo` (in any case), and no Operation takes a
  name of the base's (`role.give`, `role.take`, `grant.renounce`,
  `identity.add`, `identity.remove`, `delegation.give`,
  `delegation.take`).
- **`role_admin`** (required): the group whose members give and take roles
  and manage identities; some role must include it, and no grant may give
  it.
- Checked at compile time across declarations: roles and grants name
  existing groups; a Link's `requires` names listed Operations; an
  Operation that gives a grant of a group with a sensitive Operation is
  itself `sensitive: true`; a grant to a Contact covers only Operations
  Contacts may call.
- An `agents: confirm` Operation needs some role with
  `aprumo.confirmations_own` (since 0.4): else nobody could confirm.
- Handlers, also at compile time: each listens to a kind some listed
  Operation generates (else the closest is named); each `op!` names a
  listed Operation; a `system` owner is a listed role; a calendar a
  handler uses (`after: N business_days(<cal>)`, `Tick(.., tz: <cal>)`) is
  listed under `calendars`; when a handler has a `deliver`, some role
  includes `aprumo.inbox_own` (else nobody could read the messages: the
  error names the handler); when a `system` handler with a `deliver` can
  be set off by an Operation agents may call, its owner role includes
  `aprumo.confirmations_own` (since 0.4); each Operation's
  `triggers` is exact; and no handler leads back to an Operation that
  wakes it (the cycle is shown).
- Read models, also at compile time:
  - a read model's `group` (and an `own_group`) is a group of views: no
    Operation, type permission or `role_admin` is in it;
  - an `own_group` comes by a role only (no grant gives it) and is the
    `group` of no read model;
  - an aggregate's `scope_type` appears once on the chain of its type, and
    no grant of its group starts outside it; when the aggregates of a
    type answer more than one combo in all, each says
    `differencing: accepted`;
  - aggregates of one type share one subject, `k`, `grace` and dominance.

`Executor::new(DECLARATIONS, catalog())` runs them.
