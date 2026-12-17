// The owner's group comes by a role only: a grant of it on a subtree is
// refused.
use aprumo::{catalog, define_link, define_read_model, define_role, define_type};

define_type! { Store {
    attrs: { name: Text },
}}
define_type! { Order {
    attrs: { note: Text },
    parent: Store,
    permissions: { read: reading },
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_link! { Staffs: Store -> Person, grant(selling), requires: [] }
define_read_model! { mine on Order, scope: owner(Seller), own_group: selling, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }
define_role! { admin: [reading, selling, sales_view, staff] }

catalog! {
    types: [Store, Order],
    links: [Seller, Staffs],
    operations: [],
    roles: [admin],
    read_models: [mine],
    role_admin: staff,
}

fn main() {}
