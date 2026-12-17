// A `system` handler's `owner` is a listed role: it answers for the handler
// with its groups (RV-25).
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
define_operation! { flag on Order, group: review, callers: [Person, System],
    apply: |order, _input| order.set_flagged(true),
}
define_handler! { h, on: Order.created, as: system(owner: auditor, ops: [order.flag]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag, o),
}
define_role! { clerk: [sales, review, staff] }
define_role! { auditor: [review] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place, order.flag],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
