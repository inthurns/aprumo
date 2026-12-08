use aprumo::{define_link, define_operation, define_type};

define_type! { Order { attrs: { note: Text }, ops: [pay] } }
define_type! { Product { attrs: { name: Text } } }
define_link! { OrderItem: Order -> Product, ref }
define_operation! { pay on Order, group: g,
    uses: { p: input.p => reference },
    apply: |o, p| { o.r#link(OrderItem, p) },
}

fn main() {}
