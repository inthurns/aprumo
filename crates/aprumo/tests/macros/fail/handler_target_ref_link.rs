// A `ref` Link is written by whoever calls the Operation: its target is not
// clean (RV-29): its Objects arrive `Tainted`, never an `op!` target until
// cleared (0.3 R4).
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    permissions: { read: sales, reference: sales, create: sales },
    ops: [place, flag],
}}
define_link! { Related: Order -> Order, ref }
define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |order, input| order.set_total(input.total),
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    apply: |order, _input| order.set_flagged(true),
}
define_handler! { h, on: Order.created, as: causer,
    uses: { others: self.links(Related).to => reference },
    do: |_ev, others| {
        for other in others.iter() {
            op!(order.flag, other)?;
        }
        Ok(())
    },
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Order],
    links: [Related],
    operations: [order.place, order.flag],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
