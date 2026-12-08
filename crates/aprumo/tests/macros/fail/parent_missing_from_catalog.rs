use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Bank { permissions: { read: g, reference: g },  attrs: { name: Text } } }
define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, parent: Bank, ops: [open] } }
define_operation! { open on Account, group: accounts }
define_role! { admin: [accounts] }
catalog! {
    types: [Account],
    links: [],
    operations: [account.open],
    roles: [admin],
    role_admin: accounts,
}

fn main() {}
