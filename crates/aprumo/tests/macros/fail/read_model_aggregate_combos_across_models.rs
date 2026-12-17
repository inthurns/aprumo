// Two aggregates on one type with different combos also need `differencing: accepted`.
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
define_read_model! { by_region on Order, scope: aggregate(subject: Seller, scope_type: Store, dims: [region], combos: [[region]], measures: [count], k: 5, dominance: 80, grace: 30d, max_groups: 100, max_rows: 1000), group: report, order: dims, callers: [Person], agents: never }
define_read_model! { by_month on Order, scope: aggregate(subject: Seller, scope_type: Store, dims: [created(month)], combos: [[created(month)]], measures: [count], k: 5, dominance: 80, grace: 30d, max_groups: 100, max_rows: 1000), group: report, order: dims, callers: [Person], agents: never }
define_role! { admin: [reading, report, staff] }

catalog! {
    types: [Store, Order],
    links: [Seller, Helper],
    operations: [],
    roles: [admin],
    read_models: [by_region, by_month],
    role_admin: staff,
}

fn main() {}
