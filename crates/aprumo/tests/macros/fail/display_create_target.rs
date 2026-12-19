// `agents: confirm` creating under a parent shows the parent by its
// `display` attributes: the parent's type needs one.
use aprumo::{define_operation, define_type};

define_type! { Store {
    attrs: { name: Text },
    permissions: { read: stores, reference: stores },
}}
define_type! { Order {
    attrs: { total: Int },
    parent: Store,
    permissions: { create: sales },
    ops: [place],
}}
define_operation! { place on Order, group: sales, creates: true, agents: confirm,
    input: { store: Id, total: Int },
    uses: { store: input.store => create },
    apply: |order, input, _store| order.set_total(input.total),
}

fn main() {}
