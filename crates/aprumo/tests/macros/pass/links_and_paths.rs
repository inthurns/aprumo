// A plain Object writes to another one through a Link it creates, paths of
// 3 steps and lists with `max` are fine, and `reveals` lets an action that
// may violate an invariant run without `read` (asking only `available`).
use aprumo::{define_link, define_operation, define_type};

define_type! { Product {
    attrs: { stock: Qty },
    invariants: [stock >= 0],
    actions: { reserve: stock -= Qty+ reveals availability(max: 20), reservation_ttl: 30m },
    permissions: { reference: sales, reserve: sales },
}}
define_type! { Order { attrs: { note: Text }, permissions: { reference: commenting }, ops: [place] } }
define_link! { OrderItem: Order -> Product, ref }
define_type! {
    Comment { attrs: { body: Text }, parent: Order, permissions: { read: commenting, create: commenting }, ops: [post] }
}
define_link! { Mention: Comment -> Person, ref }
define_operation! { place on Order, group: sales,
    input: { products: [Id] max 50, qty: Qty+ },
    uses: { ps: input.products[] in root.Product max 50 => reference + product.reserve + link(OrderItem) },
    apply: |_order, input, ps| {
        for p in ps.iter() {
            if p.available_reserve(&input.qty) {
                p.reserve(input.qty);
            }
            p.link_order_item();
        }
    },
}
define_operation! { post on Comment, group: commenting, creates: true,
    input: { body: Text max 2000, mentions: [Id] max 20, post: Id },
    uses: { post: input.post => create,
            who: input.mentions[] in root.Person max 20 => reference + link(Mention),
            siblings: parent.children(Comment).links(Mention).to => read },
    apply: |_comment, _input, _post, who, _siblings| {
        for person in who.iter() {
            person.link_mention();
        }
    },
}

fn main() {}
