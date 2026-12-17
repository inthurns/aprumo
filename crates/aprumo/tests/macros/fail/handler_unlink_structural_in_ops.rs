// Removing a structural Link is structural too: an Operation whose only
// write is `unlink(Seller)` (a `cedar_attr`) is not in a `system` handler's
// `ops` in 0.3 (D7).
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [place, drop_seller],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from), drop_seller(from)] }
define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    uses: { me: actor => reference + link(Seller) },
    triggers: [h],
    apply: |order, input, me| { order.set_total(input.total); me.link_seller(); },
}
define_operation! { drop_seller on Order, group: review, callers: [Person, System],
    input: { who: Id },
    uses: { who: input.who => reference + unlink(Seller) },
    apply: |_order, _input, who| who.unlink_seller(),
}
define_handler! { h, on: Order.created, as: system(owner: clerk, ops: [order.drop_seller]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.drop_seller, o, OrderDropSellerInput { who: o.id() }),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Order],
    links: [Seller],
    operations: [order.place, order.drop_seller],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
