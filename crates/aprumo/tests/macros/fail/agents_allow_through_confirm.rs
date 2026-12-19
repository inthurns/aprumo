// `agents: allow` writing through an `agents: confirm` Operation: an agent
// would skip the confirmation the nested one asks (plan 0.4).
use aprumo::{define_link, define_operation, define_type};

define_type! { Order {
    attrs: { total: Int display },
    permissions: { read: sales, reference: sales },
    ops: [close_all, reassign, purge],
}}
define_type! { Desk {
    attrs: { name: Text display },
    ops: [close_all],
}}
define_link! { Holds: Desk -> Order, ref }
define_operation! { reassign on Order, group: sales, agents: confirm,
    apply: |order, _input| order.set_total(0),
}
define_operation! { close_all on Desk, group: sales, agents: allow,
    uses: { orders: self.links(Holds).to => read + order.reassign },
    apply: |_desk, _input, orders| for o in orders.iter() { o.reassign(OrderReassignInput {}); },
}

fn main() {}
