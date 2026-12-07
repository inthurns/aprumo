// A plain Object writes to another one through a Link it creates, paths of
// 3 steps and lists with `max` are fine, and `reveals` lets an action that
// may violate an invariant run without `read`.
use aprumo::{define_link, define_operation, define_type};

define_type! { Product {
    attrs: { stock: Qty },
    invariants: [stock >= 0],
    actions: { reserve: stock -= Qty+ reveals availability(max: 20), reservation_ttl: 30m },
}}
define_type! { Order { attrs: { note: Text }, ops: [place] } }
define_link! { OrderItem: Order -> Product, ref }
define_type! { Comment { attrs: { body: Text }, parent: Order, ops: [create] } }
define_link! { Mention: Comment -> Person, ref }
define_operation! { place on Order, group: sales,
    uses: { ps: input.items[].product in root.Product max 50 => product.reserve + link(OrderItem) },
    apply: |o, ps| { o.link(OrderItem, ps) },
}
define_operation! { create on Comment, group: commenting,
    uses: { post: input.post => create,
            who: input.mentions[] in root.Person max 20 => reference + link(Mention),
            siblings: parent.children(Comment).links(Mention).to => read },
    apply: |c, post, who| { c.link_all(Mention, who) },
}

fn main() {}
