// `triggers` names only handlers the catalog lists: one left out never
// runs, so no Operation wakes it.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [place],
}}
define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |order, input| order.set_total(input.total),
}
define_handler! { h, on: Order.created, as: causer,
    uses: { o: self => read },
    do: |_ev, o| { guard!(o.view().total().is_some())?; Ok(()) },
}
define_role! { clerk: [sales, staff] }
catalog! {
    types: [Order],
    links: [],
    operations: [order.place],
    roles: [clerk],
    handlers: [],
    role_admin: staff,
}

fn main() {}
