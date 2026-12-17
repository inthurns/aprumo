// The owner's group is never a permission's group: holding the permission
// would also show the owner's rows.
use aprumo::{catalog, define_link, define_read_model, define_role, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: selling },
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_read_model! { mine on Order, scope: owner(Seller), own_group: selling, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [selling, sales_view, staff] }

catalog! {
    types: [Order],
    links: [Seller],
    operations: [],
    roles: [admin],
    read_models: [mine],
    role_admin: staff,
}

fn main() {}
