// `Account` lists `close` in `ops`, but `catalog!` does not: the error names it.
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
    ops: [touch, close],
}}

define_operation! { touch on Account, group: accounts }
define_operation! { close on Account, group: accounts }

define_role! { admin: [accounts, staff] }

catalog! {
    types: [Account],
    links: [],
    operations: [account.touch],
    roles: [admin],
    role_admin: staff,
}

fn main() {}
