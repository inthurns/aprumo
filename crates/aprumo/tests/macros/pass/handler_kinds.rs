// Handlers on each kind an Operation generates besides its own Event: a
// Link created and removed, `<Type>.updated`, and a named write through a
// Link. `catalog!` accepts these `triggers`, and `base fix` (which works
// them out from the sources alone) leaves them as they are.
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Shop {
    attrs: { given: Int },
    permissions: { read: sales, reference: sales, create: sales },
    ops: [give],
}}
define_type! { Order {
    attrs: { total: Int, closed: Bool init false },
    parent: Shop,
    permissions: { read: sales, create: sales },
    ops: [place, drop_seller, close, pay],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from), drop_seller(from)] }
define_link! { Desk: Order -> Shop, member_of, requires: [] }

define_operation! { give on Shop, group: sales,
    apply: |shop, _input| shop.set_given(1),
}
define_operation! { place on Order, group: sales, creates: true,
    input: { shop: Id, total: Int },
    uses: { shop: input.shop => create, me: actor => reference + link(Seller) },
    triggers: [on_seller_added],
    apply: |order, input, _shop, me| { order.set_total(input.total); me.link_seller(); },
}
define_operation! { drop_seller on Order, group: sales,
    input: { who: Id },
    uses: { who: input.who => reference + unlink(Seller) },
    triggers: [on_seller_removed, on_order_updated],
    apply: |_order, _input, who| who.unlink_seller(),
}
define_operation! { close on Order, group: sales,
    triggers: [on_order_updated],
    apply: |order, _input| order.set_closed(true),
}
define_operation! { pay on Order, group: sales,
    uses: { shops: self.links(Desk).to => read + shop.give },
    triggers: [on_order_updated, on_shop_give],
    apply: |_order, _input, shops| for shop in shops.iter() { shop.give(ShopGiveInput {}); },
}

define_handler! { on_seller_added, on: Seller.created, as: causer,
    uses: { o: self => reference },
    do: |_ev, _o| Ok(()),
}
define_handler! { on_seller_removed, on: Seller.removed, as: causer,
    uses: { o: self => reference },
    do: |_ev, _o| Ok(()),
}
define_handler! { on_order_updated, on: Order.updated, as: causer,
    uses: { o: self => read },
    do: |_ev, o| { guard!(o.view().closed() == Some(true))?; Ok(()) },
}
define_handler! { on_shop_give, on: Shop.give, as: causer,
    uses: { s: self => reference },
    do: |_ev, _s| Ok(()),
}

define_role! { clerk: [sales, staff] }
catalog! {
    types: [Shop, Order],
    links: [Seller, Desk],
    operations: [shop.give, order.place, order.drop_seller, order.close, order.pay],
    roles: [clerk],
    handlers: [on_seller_added, on_seller_removed, on_order_updated, on_shop_give],
    role_admin: staff,
}

fn main() {}
