// A `use` inside the `do` that renames another type to `Order` would make
// `op!(order.purge, ..)` call `Invoice`'s sensitive `purge` while every
// check looked at `Order`'s harmless one: the type `op!` calls must be the
// one the handler declares.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [purge],
}}
define_type! { Invoice {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [issue, purge],
}}
define_operation! { purge on Order, group: sales,
    apply: |order, _input| order.set_total(0),
}
define_operation! { issue on Invoice, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |invoice, input| invoice.set_total(input.total),
}
define_operation! { purge on Invoice, group: sales, sensitive: true,
    apply: |invoice, _input| invoice.set_total(0),
}
define_handler! { h, on: Invoice.created, as: causer,
    uses: { i: self => reference },
    do: |_ev, i| {
        use crate::{Invoice as Order, InvoicePurgeInput as OrderPurgeInput};
        op!(order.purge, i)
    },
}
define_role! { clerk: [sales, staff] }
catalog! {
    types: [Order, Invoice],
    links: [],
    operations: [order.purge, invoice.issue, invoice.purge],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
