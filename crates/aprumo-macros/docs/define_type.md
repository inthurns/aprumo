Declares an Object type.

```rust,ignore
define_type! { Account {
    attrs: {
        agency: Text,
        number: Text unique(lookup),      // looked up by `root.Account[number == ...]`
        balance: Money(BRL) init 0,       // `init`: its value when created
        frozen: Bool access init false,   // `access`: root policies may read it
        label: Text display init "",      // `display`: what a confirmation shows
    },
    parent: Branch,                       // optional: the parent's type (fixed for life)
    invariants: [balance >= 0],           // checked after every write, in the transaction
    constraints: [unique(agency, number)],// unique together, within the root
    actions: { credit: balance += Money+, debit: balance -= Money+ },
    permissions: { read: accounts, reference: payments, create: accounts,
                   credit: payments, debit: payments },
    ops: [open, deposit, close],          // every Operation on this type
    interaction: { src: Debit -> Account },// an interaction type writes only these ends
    expose: http(read),                   // opt-in: GET /r/{root}/account/{id}
}}
```

- **Attribute types:** `Text`, `Bool`, `Int`, `Money(<currency>)`, `Qty`.
  A `Text` input elsewhere needs a `max`; nothing is implicit.
- **`permissions`** name the permission group of each permission
  (`read`, `reference`, `create` and each action); an Operation that uses a
  target with a mode needs the target type to declare that permission.
- **`access`** attributes are the only ones root policies may read
  (with `cedar_attr`s); writing one follows "do not escalate". Only an
  Operation that lists one in `writes_access` sets it; an action never
  does.
- **`display`** attributes (since 0.4) are what a confirmation shows of an
  Object an `agents: confirm` Operation uses without `read`: such a type
  needs at least one.
- Every attribute of a type created by an Operation comes from the input or
  an `init`.
- An action that may break an invariant needs `read` on its target (or
  `reveals availability(max: N)` with a `reservation_ttl`).
- **`expose: http(read)`** (opt-in; the default is no `GET`) serves one
  Object at `GET /r/{root}/<type>/{id}` to whoever may `read` it, with every
  attribute. It needs a declared `read` permission. The answer carries
  `provenance` (design §4): an attribute whose last write was not `direct`
  (an agent's, a copy, a value derived from what others wrote, one from
  before 0.3.0) is marked with its origin; whoever shows a marked value
  must treat it as untrusted.

Listed in [`catalog!`](macro.catalog.html) under `types`.
