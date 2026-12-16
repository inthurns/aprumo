Lists everything the app declares and generates `pub fn catalog() ->
Catalog` and `pub const DECLARATIONS`.

```rust,ignore
aprumo::catalog! {
    types: [Account, Transfer],
    links: [Debit, Credit, Holder, Approver],
    operations: [account.open, account.deposit, transfer.make],
    roles: [teller, manager],
    read_models: [accounts],     // define_read_model!, optional
    role_admin: staff,
}
```

- Every declaration the app uses is listed; `base check` finds one that is
  not.
- `grants` and `views` are the base's: no type is named after one, and no
  Operation's own path starts with one.
- **`role_admin`** (required): the group whose members give and take roles
  and manage identities; some role must include it, and no grant may give
  it.
- Checked at compile time across declarations: roles and grants name
  existing groups; a Link's `requires` names listed Operations; an
  Operation that gives a grant of a group with a sensitive Operation is
  itself `sensitive: true`; a grant to a Contact covers only Operations
  Contacts may call.

`Executor::new(DECLARATIONS, catalog())` runs them.
