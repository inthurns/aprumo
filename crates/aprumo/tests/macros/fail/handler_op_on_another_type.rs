// `op!` runs an Operation on a target of its type: a `Shop` is not an
// `Order`.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Shop { permissions: { read: g, create: g }, attrs: { note: Text }, ops: [open] } }
define_type! { Order { permissions: { read: g, reference: g }, attrs: { note: Text }, ops: [pay] } }
define_operation! { open on Shop, group: g, creates: true, input: { note: Text max 10 }, triggers: [h] }
define_operation! { pay on Order, group: sales }
define_handler! { h, on: Shop.created, as: causer,
    uses: { s: self => reference },
    do: |_ev, s| op!(order.pay, s),
}
define_role! { clerk: [g, sales, staff] }
catalog! {
    types: [Shop, Order],
    links: [],
    operations: [shop.open, order.pay],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
