// A `causer` handler and a `system` one: `on` an Object's Event and on an
// Operation's Event, targets `self` and a structural Link, `guard!` and
// `op!`, and `triggers` listing exactly the handlers each Operation wakes.
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Store {
    attrs: { name: Text },
    permissions: { read: stores, reference: stores, create: stores },
    ops: [open, touch],
}}
define_type! { Order {
    attrs: { total: Int, flagged: Bool init false },
    parent: Store,
    permissions: { read: sales, create: sales },
    ops: [place, flag, recount, note],
}}
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from)] }
define_link! { Desk: Order -> Store, member_of, requires: [] }

define_operation! { open on Store, group: stores, creates: true,
    input: { name: Text max 50 },
}
define_operation! { touch on Store, group: stores,
    apply: |store, _input| store.set_name("touched".to_owned()),
}
define_operation! { note on Order, group: sales,
    input: { by: Id, desks: [Id] max 10 },
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { place on Order, group: sales, creates: true,
    input: { store: Id, total: Int },
    uses: { store: input.store => create, me: actor => reference + link(Seller) },
    triggers: [flag_large],
    apply: |order, input, _store, me| { order.set_total(input.total); me.link_seller(); },
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    triggers: [recount_flagged],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { recount on Order, group: review, callers: [Person, System],
    input: { total: Int },
    apply: |order, input| order.set_total(input.total),
}

// As whoever placed the order, with her authority when it runs.
define_handler! { flag_large, on: Order.created, as: causer,
    uses: { o: self => read, stores: o.links(Desk).to => reference },
    do: |ev, o, stores| {
        guard!(ev.kind.event().is_some_and(|kind| kind.change == "created"))?;
        guard!(o.view().total().is_some_and(|t| t > 1_000))?;
        guard!(!stores.is_empty())?;
        op!(order.flag, o)?;
        // An `Id` comes from `.id()` of a target; a list of them too.
        op!(order.note, o, OrderNoteInput { by: o.id(), desks: stores.iter().map(|s| s.id()).collect::<Vec<_>>() })?;
        // One `op!` per Object of a target that follows a Link.
        for store in stores.iter() {
            op!(store.touch, store)?;
        }
        Ok(())
    },
}

// As the base, with the groups of `auditor`, calling only `order.recount`.
define_handler! { recount_flagged, on: order.flag, as: system(owner: auditor, ops: [order.recount]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.recount, o, OrderRecountInput { total: 0 }),
}

define_role! { clerk: [sales, stores, staff] }
define_role! { auditor: [review] }
catalog! {
    types: [Store, Order],
    links: [Seller, Desk],
    operations: [store.open, store.touch, order.place, order.flag, order.recount, order.note],
    roles: [clerk, auditor],
    handlers: [flag_large, recount_flagged],
    role_admin: staff,
}

fn main() {
    let _ = catalog();
    let _ = DECLARATIONS.handlers;
}
