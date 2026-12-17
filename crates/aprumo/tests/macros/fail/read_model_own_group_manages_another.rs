// The owner's group of one read model is never the manager's group of
// another: who sees its own rows would see every row there.
use aprumo::{catalog, define_link, define_read_model, define_role, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: reading },
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_read_model! { mine on Order, scope: owner(Seller), own_group: selling, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }
define_read_model! { all_sales on Order, scope: read, group: selling, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [reading, selling, sales_view, staff] }

catalog! {
    types: [Order],
    links: [Seller],
    operations: [],
    roles: [admin],
    read_models: [mine, all_sales],
    role_admin: staff,
}

fn main() {}
