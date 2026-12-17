// Two combos need `differencing: accepted` (the subtraction attack).
use aprumo::{catalog, define_link, define_read_model, define_role, define_type};

define_type! { Store {
    attrs: { name: Text },
}}
define_type! { Order {
    attrs: { region: Text, code: Text unique(lookup), total: Money(BRL), note: Text },
    parent: Store,
    permissions: { read: reading },
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_link! { Helper: Order -> Person, ref, requires: [] }
define_read_model! { report_rm on Order, scope: aggregate(subject: Seller, scope_type: Store, dims: [region, created(month)], combos: [[region], [region, created(month)]], measures: [count], k: 5, dominance: 80, grace: 30d, max_groups: 100, max_rows: 1000), group: report, order: dims, callers: [Person], agents: never }
define_role! { admin: [reading, report, staff] }

catalog! {
    types: [Store, Order],
    links: [Seller, Helper],
    operations: [],
    roles: [admin],
    read_models: [report_rm],
    role_admin: staff,
}

fn main() {}
