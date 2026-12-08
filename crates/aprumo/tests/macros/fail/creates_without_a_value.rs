// Creating an Account leaves `balance` without a value: the error names it.
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { number: Text, balance: Money(BRL) },
    permissions: { read: accounts, reference: accounts, create: accounts },
    ops: [open],
}}

define_operation! { open on Account, group: accounts, creates: true,
    input: { number: Text max 20 },
}

define_role! { admin: [accounts, staff] }

catalog! {
    types: [Account],
    links: [],
    operations: [account.open],
    roles: [admin],
    role_admin: staff,
}

fn main() {}
