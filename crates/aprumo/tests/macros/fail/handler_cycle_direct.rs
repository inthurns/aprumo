// A handler that calls an Operation generating the very kind it listens to
// would loop: the catalog refuses the cycle, with its path (RV-22).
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
    triggers: [again],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { mark on Order, group: review,
    triggers: [again],
    apply: |order, _input| order.set_flagged(false),
}
define_handler! { again, on: Order.updated, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag, order.mark],
    roles: [clerk],
    handlers: [again],
    role_admin: staff,
}

fn main() {}
