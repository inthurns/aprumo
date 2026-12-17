// Every `op!` names an Operation the catalog lists.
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
define_handler! { h, on: Order.created, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_role! { clerk: [sales, staff] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
