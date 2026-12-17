// An attribute in the `do` could run an attribute macro, which might emit
// code `define_handler!` never sees: refused.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    permissions: { read: sales, create: sales },
    ops: [place, flag],
}}
define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |order, input| order.set_total(input.total),
}
define_operation! { flag on Order, group: sales,
    apply: |order, _input| order.set_flagged(true),
}
define_role! { clerk: [sales, staff] }

define_handler! { h, on: Order.created, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| {
        #[allow(unused_variables)]
        let unused = 1;
        op!(order.flag, o)
    },
}
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
