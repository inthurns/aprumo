use aprumo::{catalog, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [open] } }
define_type! { Ledger { permissions: { read: g, reference: g },  attrs: { note: Text } } }
define_operation! { open on Account, group: accounts }
catalog! {
    types: [Ledger],
    links: [],
    operations: [account.open],
    roles: [],
    role_admin: accounts,
}

fn main() {}
