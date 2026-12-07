use aprumo::{catalog, define_link, define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [edit, open] } }
define_link! { Holder: Account -> Person, ref, requires: edit(from) }
define_operation! { edit on Account, group: accounts }
define_operation! { open on Account, group: accounts }
catalog! {
    types: [Account],
    links: [Holder],
    operations: [account.open],
    roles: [],
}

fn main() {}
