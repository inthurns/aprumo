// An Operation that writes, through a named write on another target, a
// type with an `access` attribute is structural (that write may change
// it): not in a `system` handler's `ops` in 0.3 (D7).
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Shop {
    attrs: { closed: Bool access init false },
    permissions: { read: sales, reference: sales, create: sales },
    ops: [close],
}}
define_type! { Order {
    attrs: { total: Int },
    parent: Shop,
    permissions: { read: sales, create: sales },
    ops: [place, settle],
}}
define_link! { Desk: Order -> Shop, member_of, requires: [] }
define_operation! { close on Shop, group: review, callers: [Person, System], writes_access: [closed],
    apply: |shop, _input| shop.set_closed(true),
}
define_operation! { place on Order, group: sales, creates: true,
    input: { shop: Id, total: Int },
    uses: { shop: input.shop => create },
    triggers: [h],
    apply: |order, input, _shop| order.set_total(input.total),
}
define_operation! { settle on Order, group: review, callers: [Person, System],
    uses: { shops: self.links(Desk).to => read + shop.close },
    apply: |_order, _input, shops| for shop in shops.iter() { shop.close(ShopCloseInput {}); },
}
define_handler! { h, on: Order.created, as: system(owner: clerk, ops: [order.settle]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.settle, o),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Shop, Order],
    links: [Desk],
    operations: [shop.close, order.place, order.settle],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
