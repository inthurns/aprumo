Declares a default role: a name and its permission groups. Every new root
gets each role; people get them with `Executor::give_role`.

```rust,ignore
define_role! { teller: [accounts, payments] }
define_role! { manager: [accounts, approving, closing, payments, staff] }
```

A group no Operation or permission is in is a compile error (raised by
[`catalog!`](macro.catalog.html), where roles are listed).
