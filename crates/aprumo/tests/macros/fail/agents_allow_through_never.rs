// `agents: allow` writing through an `agents: never` Operation (here by
// omission): an agent would run what is closed to agents.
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
define_operation! { purge on Order, group: sales,
    apply: |order, _input| order.set_total(0),
}
define_operation! { close_all on Desk, group: sales, agents: allow,
    uses: { orders: self.links(Holds).to => read + order.purge },
    apply: |_desk, _input, orders| for o in orders.iter() { o.purge(OrderPurgeInput {}); },
}

fn main() {}
