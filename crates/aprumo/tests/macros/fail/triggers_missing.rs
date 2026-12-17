// An Operation that generates a kind a handler listens to lists the handler
// in `triggers` (D8); the message gives the list to paste.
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
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { mark on Order, group: review,
    apply: |order, _input| order.set_flagged(false),
}
define_handler! { flag_new, on: Order.created, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_handler! { note_place, on: order.place, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag, order.mark],
    roles: [clerk],
    handlers: [flag_new, note_place],
    role_admin: staff,
}

fn main() {}
