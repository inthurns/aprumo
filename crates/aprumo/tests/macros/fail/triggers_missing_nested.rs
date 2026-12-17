// `triggers` is transitive (design §4): an Operation that writes through
// another wakes the handlers of what that one writes: `order.pay` writes
// `shop.give`, so it generates `Shop.give`.
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Shop { permissions: { read: g, reference: g }, attrs: { note: Text }, ops: [give, tidy] } }
define_type! { Order { permissions: { read: g, reference: g }, attrs: { note: Text }, ops: [pay] } }
define_link! { Sub: Order -> Shop, ref }
define_operation! { give on Shop, group: shop_admin,
    apply: |shop, _input| shop.set_note("given".to_owned()),
}
define_operation! { tidy on Shop, group: shop_admin, callers: [Person, System] }
define_operation! { pay on Order, group: sales,
    uses: { s: self.links(Sub).to => read + shop.give },
    apply: |_order, _input, s| for shop in s.iter() { shop.give(ShopGiveInput {}) },
}
define_handler! { after_give, on: Shop.give, as: causer,
    uses: { s: self => reference },
    do: |_ev, s| op!(shop.tidy, s),
}
define_role! { clerk: [g, shop_admin, sales, staff] }
catalog! {
    types: [Shop, Order],
    links: [Sub],
    operations: [shop.give, shop.tidy, order.pay],
    roles: [clerk],
    handlers: [after_give],
    role_admin: staff,
}

fn main() {}
