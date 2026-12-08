// Some role must hold the `role_admin` group, or nobody manages roles.
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts }
define_role! { teller: [accounts] }
catalog! {
    types: [Account],
    links: [],
    operations: [account.freeze],
    roles: [teller],
    role_admin: staff,
}

fn main() {}
