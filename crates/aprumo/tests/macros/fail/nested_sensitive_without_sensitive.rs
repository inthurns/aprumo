use aprumo::{define_link, define_operation, define_type};

define_type! { Shop { attrs: { note: Text }, ops: [give] } }
define_type! { Order { attrs: { note: Text }, ops: [pay] } }
define_link! { Sub: Order -> Shop, ref }
define_operation! { give on Shop, group: admin, sensitive: true }
define_operation! { pay on Order, group: sales,
    uses: { s: self.links(Sub).to => read + shop.give },
}

fn main() {}
