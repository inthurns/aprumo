use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [open] } }
define_operation! { open on Account, group: accounts }
define_role! { teller: [accounts, payments] }
catalog! {
    types: [Account],
    links: [],
    operations: [account.open],
    roles: [teller],
    role_admin: accounts,
}

fn main() {}
