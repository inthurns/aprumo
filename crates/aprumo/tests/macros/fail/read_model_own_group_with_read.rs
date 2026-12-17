// `own_group` belongs to `scope: owner(<Link>)` only.
use aprumo::{define_read_model, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: reading },
}}

define_read_model! { listed on Order, scope: read, own_group: selling, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }

fn main() {}
