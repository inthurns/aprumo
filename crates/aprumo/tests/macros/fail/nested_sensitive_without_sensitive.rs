use aprumo::{define_link, define_operation, define_type};

define_type! { Shop { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [give] } }
define_type! { Order { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [pay] } }
define_link! { Sub: Order -> Shop, ref }
define_operation! { give on Shop, group: admin, sensitive: true }
define_operation! { pay on Order, group: sales,
    uses: { s: self.links(Sub).to => read + shop.give },
}

fn main() {}
