// A group of views is never `role_admin`: who may give roles would also
// list.
use aprumo::{catalog, define_read_model, define_role, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
}}
define_read_model! { listed on Account, scope: read, order: id_asc, callers: [Person], agents: never, group: staff, fields: [number], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [accounts, staff] }

catalog! {
    types: [Account],
    links: [],
    operations: [],
    roles: [admin],
    read_models: [listed],
    role_admin: staff,
}

fn main() {}
