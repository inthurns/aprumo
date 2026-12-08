// An Operation that creates cannot be written through another one.
use aprumo::{define_link, define_operation, define_type};

define_type! { Order {
    attrs: { note: Text },
    permissions: { read: sales, create: sales },
    ops: [start],
}}
define_type! { Shop { attrs: { name: Text }, ops: [poke] } }
define_link! { Sells: Shop -> Order, ref }
define_operation! { start on Order, group: sales, creates: true,
    input: { note: Text max 100 },
}
define_operation! { poke on Shop, group: sales,
    uses: { o: self.links(Sells).to => read + order.start },
}

fn main() {}
