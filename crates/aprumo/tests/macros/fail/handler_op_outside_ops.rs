use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    permissions: { read: sales, create: sales },
    ops: [place, flag, purge, reassign],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from), reassign(from)] }
define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    uses: { me: actor => reference + link(Seller) },
    apply: |order, input, me| { order.set_total(input.total); me.link_seller(); },
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { purge on Order, group: review, callers: [Person, System], sensitive: true,
    apply: |order, _input| order.set_flagged(false),
}
define_operation! { reassign on Order, group: review, callers: [Person, System],
    input: { to: Id },
    uses: { to: input.to => reference + link(Seller) },
    apply: |_order, _input, to| to.link_seller(),
}
define_role! { clerk: [sales, review, staff] }

// `ops` is the exact ceiling of a `system` handler: an `op!` outside it does not compile.
define_handler! { h, on: Order.created, as: system(owner: clerk, ops: [order.flag]),
    uses: { o: self => reference },
    do: |_ev, o| { op!(order.flag, o)?; op!(order.purge, o) },
}
catalog! {
    types: [Order],
    links: [Seller],
    operations: [order.place, order.flag, order.purge, order.reassign],
    roles: [clerk],
    handlers: [],
    role_admin: staff,
}

fn main() {}
