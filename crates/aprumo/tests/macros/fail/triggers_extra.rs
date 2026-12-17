// `triggers` lists exactly the handlers an Operation wakes: one more is an
// error too (D8).
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    permissions: { read: sales, create: sales },
    ops: [place, flag, mark],
}}

define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    triggers: [flag_new],
    apply: |order, input| order.set_total(input.total),
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    triggers: [flag_new],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { mark on Order, group: review,
    apply: |order, _input| order.set_flagged(false),
}
define_handler! { flag_new, on: Order.created, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag, order.mark],
    roles: [clerk],
    handlers: [flag_new],
    role_admin: staff,
}

fn main() {}
