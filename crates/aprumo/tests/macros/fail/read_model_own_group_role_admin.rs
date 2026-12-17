// The owner's group is never `role_admin`: who gives roles would see the
// owners' rows.
use aprumo::{catalog, define_link, define_operation, define_read_model, define_role, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: reading },
    ops: [touch],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_operation! { touch on Order, group: other }
define_read_model! { mine on Order, scope: owner(Seller), own_group: staff, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [reading, other, sales_view, staff] }

catalog! {
    types: [Order],
    links: [Seller],
    operations: [order.touch],
    roles: [admin],
    read_models: [mine],
    role_admin: staff,
}

fn main() {}
