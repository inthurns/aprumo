// `let _ = { op!(..) };` would swallow the `Result` as well: a block that
// is a value (after `=`) may not end with an `op!` without `?`.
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
        let _ = { op!(order.flag, o) };
        Ok(())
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
