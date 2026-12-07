use aprumo::{catalog, define_operation, define_type};

define_type! { Bank { attrs: { name: Text } } }
define_type! { Account { attrs: { frozen: Bool }, parent: Bank, ops: [open] } }
define_operation! { open on Account, group: accounts }
catalog! {
    types: [Account],
    links: [],
    operations: [account.open],
    roles: [],
}

fn main() {}
