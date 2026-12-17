// A `system` handler calls an Operation whose Event wakes an `as: causer`
// handler: that handler's causer would be the base itself, which has no
// authority of its own (plan 0.3, S7). The catalog refuses the link it
// sees; the worker marks such a row `dead` too.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false, seen: Bool init false },
    permissions: { read: sales, create: sales },
    ops: [place, flag, see],
}}

define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    triggers: [flag_new],
    apply: |order, input| order.set_total(input.total),
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    triggers: [see_flagged],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { see on Order, group: sales,
    apply: |order, _input| order.set_seen(true),
}
define_handler! { flag_new, on: Order.created, as: system(owner: auditor, ops: [order.flag]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_handler! { see_flagged, on: order.flag, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| op!(order.see, o),
}
define_role! { clerk: [sales, staff] }
define_role! { auditor: [review] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag, order.see],
    roles: [clerk, auditor],
    handlers: [flag_new, see_flagged],
    role_admin: staff,
}

fn main() {}
