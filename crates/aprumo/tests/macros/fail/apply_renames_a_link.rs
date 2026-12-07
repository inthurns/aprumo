use aprumo::{define_link, define_operation, define_type};

define_type! { Order { attrs: { note: Text }, ops: [pay] } }
define_type! { Product { attrs: { name: Text } } }
define_link! { OrderItem: Order -> Product, ref }
define_link! { Secret: Order -> Product, ref }
define_operation! { pay on Order, group: g,
    uses: { p: input.p => reference + link(OrderItem) },
    apply: |o, p| { use crate::Secret as OrderItem; o.link(OrderItem, p) },
}

fn main() {}
