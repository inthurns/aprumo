// A target an `op!` takes is a handle of this run: a type of the app cannot
// pass for one (the trait is sealed), so no made-up id reaches a call.
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    permissions: { read: sales, create: sales },
    ops: [place, flag, purge, reassign],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from), reassign(from)] }
define_operation! { place on Order, group: sales, creates: true,
    input: { total: Int },
    uses: { me: actor => reference + link(Seller) },
    triggers: [h],
    apply: |order, input, me| { order.set_total(input.total); me.link_seller(); },
}
define_operation! { flag on Order, group: sales, callers: [Person, System],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { purge on Order, group: sales, callers: [Person, System], sensitive: true,
    apply: |order, _input| order.set_flagged(false),
}
define_operation! { reassign on Order, group: sales, callers: [Person, System],
    input: { to: Id },
    uses: { to: input.to => reference + link(Seller) },
    apply: |_order, _input, to| to.link_seller(),
}
define_role! { clerk: [sales, staff] }

struct Fake;
impl<'b> aprumo::handler::AsHandle<'b> for Fake {
    type Object = Order;
    type Mode = aprumo::handler::Reference;
    fn as_handle(&self) -> &aprumo::handler::Handle<'b, Order, aprumo::handler::Reference> {
        loop {}
    }
}
define_handler! { h, on: Order.created, as: causer,
    uses: { o: self => reference },
    do: |_ev, _o| op!(order.flag, Fake),
}
catalog! {
    types: [Order],
    links: [Seller],
    operations: [order.place, order.flag, order.purge, order.reassign],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
