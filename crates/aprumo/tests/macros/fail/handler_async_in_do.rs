// An `async` block in the `do` would hold calls that never run, and its
// result could be dropped: no `async` in a handler.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [purge, recount],
}}
define_type! { Invoice {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [issue, purge, touch],
}}
define_operation! { purge on Order, group: sales,
    input: { total: Int },
    apply: |order, input| order.set_total(input.total),
}
define_operation! { recount on Order, group: sales,
    input: { total: Int },
    apply: |order, input| order.set_total(input.total),
}
define_operation! { issue on Invoice, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |invoice, input| invoice.set_total(input.total),
}
define_operation! { purge on Invoice, group: sales, sensitive: true,
    input: { total: Int },
    apply: |invoice, input| invoice.set_total(input.total),
}
define_operation! { touch on Invoice, group: sales,
    apply: |invoice, _input| invoice.set_total(1),
}

define_handler! { h, on: Invoice.created, as: causer,
    uses: { i: self => reference },
    do: |_ev, i| {
        let _ = async { op!(invoice.touch, i) };
        Ok(())
    },
}
define_role! { clerk: [sales, staff] }
catalog! {
    types: [Order, Invoice],
    links: [],
    operations: [order.purge, order.recount, invoice.issue, invoice.purge, invoice.touch],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
