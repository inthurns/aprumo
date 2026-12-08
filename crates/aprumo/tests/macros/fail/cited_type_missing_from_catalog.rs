use aprumo::{catalog, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { number: Text unique(lookup) } } }
define_type! { Order { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [view] } }
define_operation! { view on Order, group: g,
    input: { n: Text max 20 },
    uses: { a: root.Account[number == input.n] => read },
}
catalog! {
    types: [Order],
    links: [],
    operations: [order.view],
    roles: [],
    role_admin: g,
}

fn main() {}
