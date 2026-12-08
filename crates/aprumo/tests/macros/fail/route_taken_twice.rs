// Two Operations cannot share an HTTP route.
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [freeze, lock] } }
define_operation! { freeze on Account, group: accounts }
define_operation! { lock on Account, group: accounts, expose: http(path: "/account/{id}/freeze") }
define_role! { teller: [accounts] }
catalog! {
    types: [Account],
    links: [],
    operations: [account.freeze, account.lock],
    roles: [teller],
    role_admin: accounts,
}

fn main() {}
