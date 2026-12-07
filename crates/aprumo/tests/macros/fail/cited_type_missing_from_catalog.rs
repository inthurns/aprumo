use aprumo::{catalog, define_operation, define_type};

define_type! { Account { attrs: { number: Text unique(lookup) } } }
define_type! { Order { attrs: { note: Text }, ops: [view] } }
define_operation! { view on Order, group: g,
    uses: { a: root.Account[number == input.n] => read },
}
catalog! {
    types: [Order],
    links: [],
    operations: [order.view],
    roles: [],
}

fn main() {}
