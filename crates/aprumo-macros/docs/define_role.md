Declares a default role: a name and its permission groups. Every new root
gets each role; people get them with `Executor::give_role`.

```rust,ignore
define_role! { teller: [accounts, payments] }
define_role! { manager: [accounts, approving, closing, payments, staff] }
```

A group no Operation or permission is in is a compile error (raised by
[`catalog!`](macro.catalog.html), where roles are listed). The groups of
the base a role may list are `aprumo.inbox_own` (since 0.3): its members
read, mark read and archive their own messages (`deliver`); and
`aprumo.confirmations_own` (since 0.4): its members confirm what their
agents propose (`agents: confirm`). They are the only names with a dot a
role takes.

```rust,ignore
define_role! { member: [commenting, aprumo.inbox_own, aprumo.confirmations_own] }
```
