use aprumo::{define_link, define_operation, define_type};

define_type! { Order { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [pay] } }
define_type! { Product { permissions: { read: g, reference: g },  attrs: { name: Text } } }
define_link! { OrderItem: Order -> Product, ref }
define_link! { Secret: Order -> Product, ref }
define_operation! { pay on Order, group: g,
    input: { p: Id },
    uses: { p: input.p => reference + link(OrderItem) },
    apply: |o, _input, p| { use crate::Secret as OrderItem; o.link(OrderItem, p) },
}

fn main() {}
