// In `scope: owner` a filter is one of the `fields` (else it tells a hidden value).
use aprumo::{define_link, define_read_model, define_type};

define_type! { Order {
    attrs: { note: Text, margin: Text },
    permissions: { read: reading },
}}
define_type! { Store {
    attrs: { name: Text },
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
define_link! { Helper: Order -> Person, ref, cedar_attr: role("helpers"), requires: [] }
define_link! { Keeper: Store -> Person, ref, cedar_attr: owner("keeper"), requires: [] }

define_read_model! { mine on Order, scope: owner(Seller), own_group: selling, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [margin], max_page: 10, max_scan: 100 }

fn main() {}
