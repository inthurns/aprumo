// A cycle through two handlers: `order.flag` wakes `then_mark`, which
// calls `order.mark`, which wakes `then_flag`, which calls `order.flag`.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    permissions: { read: sales, create: sales },
    ops: [place, flag, mark],
}}

define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    apply: |order, input| order.set_total(input.total),
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    triggers: [then_mark],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { mark on Order, group: review, callers: [Person, System],
    triggers: [then_flag],
    apply: |order, _input| order.set_flagged(false),
}
define_handler! { then_mark, on: order.flag, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.mark, o),
}
define_handler! { then_flag, on: order.mark, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag, order.mark],
    roles: [clerk],
    handlers: [then_mark, then_flag],
    role_admin: staff,
}

fn main() {}
