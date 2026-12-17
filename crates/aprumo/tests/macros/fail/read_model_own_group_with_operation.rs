// The owner's group is a group of views: an Operation in it would give the
// owner's rows to whoever may run the Operation.
use aprumo::{catalog, define_link, define_operation, define_read_model, define_role, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: reading },
    ops: [touch],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_operation! { touch on Order, group: selling }
define_read_model! { mine on Order, scope: owner(Seller), own_group: selling, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [reading, selling, sales_view, staff] }

catalog! {
    types: [Order],
    links: [Seller],
    operations: [order.touch],
    roles: [admin],
    read_models: [mine],
    role_admin: staff,
}

fn main() {}
