// A group of views holds read models only: an Operation in it would give
// the view to whoever may run the Operation.
use aprumo::{catalog, define_operation, define_read_model, define_role, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
    ops: [touch],
}}
define_operation! { touch on Account, group: listing }
define_read_model! { listed on Account, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [number], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [accounts, listing, staff] }

catalog! {
    types: [Account],
    links: [],
    operations: [account.touch],
    roles: [admin],
    read_models: [listed],
    role_admin: staff,
}

fn main() {}
