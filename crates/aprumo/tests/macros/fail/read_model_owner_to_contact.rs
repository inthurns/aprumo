// The owner of a row a person lists is a Person.
use aprumo::{define_link, define_read_model, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: reading },
}}
define_link! { Buyer: Order -> Contact, ref, cedar_attr: owner("buyer"), requires: [] }

define_read_model! { mine on Order, scope: owner(Buyer), own_group: buying, group: sales_view, order: id_desc, callers: [Person], agents: never, fields: [note], filters: [], max_page: 10, max_scan: 100 }

fn main() {}
