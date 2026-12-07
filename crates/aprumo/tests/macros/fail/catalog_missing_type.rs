use aprumo::{catalog, define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [open] } }
define_type! { Ledger { attrs: { note: Text } } }
define_operation! { open on Account, group: accounts }
catalog! {
    types: [Ledger],
    links: [],
    operations: [account.open],
    roles: [],
}

fn main() {}
