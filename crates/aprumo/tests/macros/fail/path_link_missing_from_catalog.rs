use aprumo::{catalog, define_link, define_operation, define_type};

define_type! { Order { attrs: { note: Text }, ops: [view] } }
define_type! { Product { attrs: { name: Text } } }
define_link! { OrderItem: Order -> Product, ref }
define_operation! { view on Order, group: g,
    uses: { items: self.links(OrderItem).to => read },
}
catalog! {
    types: [Order, Product],
    links: [],
    operations: [order.view],
    roles: [],
}

fn main() {}
