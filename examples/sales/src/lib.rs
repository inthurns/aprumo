//! Example aprumo app: stores and their orders, and who sees each sale.
//!
//! - a seller sells (an order is hers from the start) and lists her own
//!   sales, and opens their detail through a root policy;
//! - a regional manager is given stores (`assign_manager`): she lists their
//!   orders, opens them and moves an order to another seller there;
//! - a director lists every order;
//! - the report "sales by region and month" (`sales_report`): counts and
//!   sums of groups of at least five sellers, for a director over the root
//!   and for a regional manager store by store;
//! - reactions (handlers): a large order is marked as such, as the seller
//!   who placed it; a reassigned order goes back to review, as the base
//!   with the director's groups.

use aprumo::{
    catalog, define_handler, define_link, define_operation, define_read_model, define_role,
    define_type,
};

define_type! { Store {
    attrs: { name: Text },
    permissions: { read: store_view, reference: store_view, create: stores },
    ops: [open, assign_manager],
}}

define_type! { Order {
    attrs: {
        total: Money(BRL),
        region: Text,
        channel: Text,
        large: Bool init false,
        needs_review: Bool init false,
    },
    parent: Store,
    permissions: { read: sales_admin, create: sales },
    ops: [place, reassign, relocate, mark_large, flag_review],
    expose: http(read),
}}

// The seller of an order: one per order. Writing it needs `order.place`
// on the order, and the owner rule (plan-leitura L3): oneself only on an
// order being placed; anyone else needs the manager groups on that order.
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from)] }

// A regional manager of a store: lists its orders, opens and moves them.
define_link! { Manages: Store -> Person, grant(sales_view, sales_admin, sales_report),
requires: [assign_manager(from)] }

define_operation! { open on Store, group: stores, creates: true,
    input: { name: Text max 50 },
    apply: |store, input| store.set_name(input.name.clone()),
}

define_operation! { assign_manager on Store, group: stores,
    input: { who: Id },
    uses: { who: input.who => reference + link(Manages) },
    apply: |_store, _input, who| who.link_manages(),
}

define_operation! { place on Order, group: sales, creates: true,
    input: { store: Id, total: Money(BRL), region: Text max 20, channel: Text max 20 },
    uses: { store: input.store => create, me: actor => reference + link(Seller) },
    triggers: [mark_large_orders],
    apply: |order, input, _store, me| {
        order.set_total(input.total);
        order.set_region(input.region.clone());
        order.set_channel(input.channel.clone());
        me.link_seller();
    },
}

define_operation! { reassign on Order, group: sales_admin,
    input: { from: Id, to: Id },
    uses: {
        from: input.from => reference + unlink(Seller),
        to: input.to => reference + link(Seller),
    },
    triggers: [review_reassigned],
    apply: |_order, _input, from, to| {
        from.unlink_seller();
        to.link_seller();
    },
}

define_operation! { relocate on Order, group: sales_admin,
    input: { region: Text max 20 },
    apply: |order, input| order.set_region(input.region.clone()),
}

// Called by the handlers below only (no route).
define_operation! { mark_large on Order, group: sales, expose: none,
    apply: |order, _input| order.set_large(true),
}
define_operation! { flag_review on Order, group: sales_admin, callers: [Person, System], expose: none,
    apply: |order, _input| order.set_needs_review(true),
}

/// An order at or above this total (in centavos) is large.
pub const LARGE_ORDER_MINOR: i128 = 1_000_000;

// As the seller who placed it, with her authority when it runs (plan 0.3,
// D7): `order.mark_large` is in `sales`, which she holds.
define_handler! { mark_large_orders, on: Order.created, as: causer,
    uses: { o: self => read },
    do: |_ev, o| {
        guard!(o.view().total().is_some_and(|t| t.minor >= LARGE_ORDER_MINOR))?;
        op!(order.mark_large, o)
    },
}

// As the base, with the groups of `director`, calling only `order.flag_review`.
define_handler! { review_reassigned, on: order.reassign,
    as: system(owner: director, ops: [order.flag_review]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag_review, o),
}

// The sales a caller may see (`GET /r/{root}/views/my_sales`): her own (by
// `selling`), or every one where she holds `sales_view` (a director by her
// role, a regional manager in the stores she manages). Never by
// `order.read`'s permits; its forbids still hide a row.
define_read_model! { my_sales on Order,
    scope: owner(Seller),
    own_group: selling,
    group: sales_view,
    order: id_desc,
    callers: [Person],
    agents: allow,
    fields: [total, region, channel],
    filters: [channel],
    max_page: 50,
    max_scan: 500,
}

// The report (plan-leitura L4): by region, by region and month, by channel
// and month. A group shows only with five sellers or more besides whoever
// asks, none of them past 80% of the count or of the total; a change of
// region or of seller counts after 30 days. A director sees the root; a
// regional manager, a block per store she manages.
define_read_model! { sales_report on Order,
    scope: aggregate(
        subject: Seller,
        scope_type: Store,
        dims: [region, channel, created(month)],
        combos: [[region], [region, created(month)], [channel, created(month)]],
        measures: [count, sum(total)],
        k: 5,
        dominance: 80,
        grace: 30d,
        differencing: accepted,
        max_groups: 500,
        max_rows: 50_000,
    ),
    group: sales_report,
    order: dims,
    callers: [Person],
    agents: allow,
}

define_role! { seller: [sales, selling, store_view] }
// No group of views: what a regional manager sees and moves comes from
// `Manages`.
define_role! { regional_manager: [sales, store_view] }
// A director who also sells sees every order (by `sales_view`).
define_role! { director: [sales, selling, sales_view, sales_admin, sales_report, stores, store_view, staff] }

catalog! {
    types: [Store, Order],
    links: [Seller, Manages],
    operations: [
        store.open,
        store.assign_manager,
        order.place,
        order.reassign,
        order.relocate,
        order.mark_large,
        order.flag_review,
    ],
    roles: [seller, regional_manager, director],
    read_models: [my_sales, sales_report],
    handlers: [mark_large_orders, review_reassigned],
    role_admin: staff,
}
