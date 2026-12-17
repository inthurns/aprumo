// Aggregates on one type count by one subject: two owner Links would let one show what the other hides.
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
define_link! { Approver: Order -> Person, ref, cedar_attr: owner("approver"), requires: [] }
define_read_model! { by_region on Order, scope: aggregate(subject: Seller, scope_type: Store, dims: [region], combos: [[region]], measures: [count], k: 5, dominance: 80, grace: 30d, differencing: accepted, max_groups: 100, max_rows: 1000), group: report, order: dims, callers: [Person], agents: never }
define_read_model! { by_region_k6 on Order, scope: aggregate(subject: Approver, scope_type: Store, dims: [region], combos: [[region]], measures: [count], k: 5, dominance: 80, grace: 30d, differencing: accepted, max_groups: 100, max_rows: 1000), group: report, order: dims, callers: [Person], agents: never }
define_role! { admin: [reading, report, staff] }

catalog! {
    types: [Store, Order],
    links: [Seller, Approver],
    operations: [],
    roles: [admin],
    read_models: [by_region, by_region_k6],
    role_admin: staff,
}

fn main() {}
