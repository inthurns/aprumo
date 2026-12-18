// `via` is the base's own context attribute (`direct` or `handler`, plan
// 0.3 RV-26): an Operation that declared one could pass for a handler run
// in a root policy.
use aprumo::{define_operation, define_type};

define_type! { Order {
    attrs: { total: Int },
    permissions: { read: sales, create: sales },
    ops: [mark],
}}

define_operation! { mark on Order, group: sales,
    input: { via: Text max 10 },
    context: { via: Text },
    apply: |order, _input| order.set_total(1),
}

fn main() {}
