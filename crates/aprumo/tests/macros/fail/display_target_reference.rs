// `agents: confirm`: a target shown without `read` needs a `display`
// attribute on its type (plan 0.4, RV-4).
use aprumo::{define_link, define_operation, define_type};

define_type! { Store {
    attrs: { name: Text },
    permissions: { read: stores, reference: stores },
}}
define_type! { Order {
    attrs: { total: Int display },
    permissions: { read: stores, reference: stores },
    ops: [route],
}}
define_link! { Via: Order -> Store, ref }
define_operation! { route on Order, group: stores, agents: confirm,
    input: { store: Id },
    uses: { store: input.store => reference + link(Via) },
    apply: |_order, _input, store| store.link_via(),
}

fn main() {}
