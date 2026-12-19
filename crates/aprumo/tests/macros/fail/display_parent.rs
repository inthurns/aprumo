// `agents: confirm` showing `parent` without `read`: the parent's type
// (the type's `parent`) needs a `display` attribute.
use aprumo::{define_operation, define_type};

define_type! { Store {
    attrs: { name: Text },
    permissions: { read: stores, reference: stores },
}}
define_type! { Order {
    attrs: { total: Int display },
    parent: Store,
    permissions: { create: sales },
    ops: [bump],
}}
define_operation! { bump on Order, group: sales, agents: confirm,
    uses: { p: parent => reference },
    apply: |order, _input, _p| order.set_total(1),
}

fn main() {}
