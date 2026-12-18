//! A handler's generated `do`, run over made-up Objects: what it records in
//! `Calls`, and why it stops (plan 0.3, R1a). The worker that loads the
//! Objects and runs the calls is R1b.

use aprumo::decl::EventKind;
use aprumo::handler::{Calls, EventAt, Handler, HandlerContext, HandlerEvent, HandlerStop};
use aprumo::id::RootId;
use aprumo::principal::{Principal, PrincipalKind};
use aprumo::run::{Id, InputValue, Loaded, Value};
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
    ops: [place, flag, recount, note, mark, poke, annotate],
}}
define_link! { Desk: Order -> Store, member_of, requires: [] }

define_operation! { open on Store, group: stores, creates: true,
    input: { name: Text max 50 },
}
define_operation! { mark on Order, group: sales,
    apply: |order, _input| order.set_total(1),
}
define_operation! { note on Order, group: sales,
    input: { by: Id, desks: [Id] max 10 },
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { place on Order, group: sales, creates: true,
    input: { store: Id, total: Int },
    uses: { store: input.store => create },
    triggers: [flag_large],
    apply: |order, input, _store| order.set_total(input.total),
}
define_operation! { flag on Order, group: review, callers: [Person, System],
    triggers: [recount_flagged],
    apply: |order, _input| order.set_flagged(true),
}
define_operation! { recount on Order, group: review, callers: [Person, System],
    input: { total: Int },
    apply: |order, input| order.set_total(input.total),
}

define_handler! { flag_large, on: Order.created, as: causer,
    uses: { o: self => read, stores: o.links(Desk).to => reference },
    do: |_ev, o, stores| {
        guard!(o.view().total().is_some_and(|t| t > 1_000))?;
        guard!(!stores.is_empty())?;
        op!(order.flag, o)?;
        op!(order.note, o, OrderNoteInput { by: o.id(), desks: stores.iter().map(|s| s.id()).collect::<Vec<_>>() })
    },
}
define_handler! { recount_flagged, on: order.flag, as: system(owner: auditor, ops: [order.recount]),
    uses: { o: self => reference },
    do: |_ev, o| {
        op!(order.recount, o, OrderRecountInput { total: 0 })?;
        op!(order.recount, o, OrderRecountInput { total: 1 })
    },
}

define_operation! { touch on Store, group: stores,
    apply: |store, _input| store.set_name("touched".to_owned()),
}
// Wakes the handlers below; none of them is woken through a `system`
// handler (a `causer` whose causer is `System` is a pendência of R1b).
define_operation! { poke on Order, group: sales,
    triggers: [flag_then_stop, touch_stores, swallow_in_labeled_block, swallow_in_closure, swallow_in_if],
    apply: |order, _input| order.set_total(2),
}
define_operation! { annotate on Order, group: sales,
    input: { note: Text max 3 },
    apply: |order, _input| order.set_total(3),
}

/// A note longer than `annotate` takes: its `op!` fails.
const TOO_LONG: &str = "far too long";

// One `op!` per Object of a target that follows a Link.
define_handler! { touch_stores, on: order.poke, as: causer,
    uses: { o: self => reference, stores: o.links(Desk).to => reference },
    do: |_ev, _o, stores| {
        for store in stores.iter() {
            op!(store.touch, store)?;
        }
        Ok(())
    },
}

// Each of these drops the `Result` of a failing `guard!` or `op!`, then
// asks for more: the run fails all the same, with no call.
define_handler! { swallow_in_labeled_block, on: order.poke, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| {
        let _ = 'dropped: {
            if TOO_LONG.is_empty() {
                break 'dropped Ok(());
            }
            op!(order.annotate, o, OrderAnnotateInput { note: TOO_LONG.to_owned() })
        };
        op!(order.mark, o)
    },
}
define_handler! { swallow_in_closure, on: order.poke, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| {
        let check = || -> Result<(), aprumo::handler::HandlerStop> { guard!(false)?; Ok(()) };
        let _ = check();
        op!(order.mark, o)
    },
}
define_handler! { swallow_in_if, on: order.poke, as: causer,
    uses: { o: self => reference },
    do: |_ev, o| {
        let _ = if TOO_LONG.is_empty() {
            Ok(())
        } else {
            op!(order.annotate, o, OrderAnnotateInput { note: TOO_LONG.to_owned() })
        };
        op!(order.mark, o)
    },
}

define_handler! { flag_then_stop, on: order.poke, as: causer,
    uses: { o: self => read },
    do: |_ev, o| {
        op!(order.mark, o)?;
        guard!(o.view().total().is_some_and(|t| t > 1_000))?;
        Ok(())
    },
}

define_role! { clerk: [sales, stores, staff] }
define_role! { auditor: [review] }
catalog! {
    types: [Store, Order],
    links: [Desk],
    operations: [store.open, store.touch, order.place, order.flag, order.recount, order.note, order.mark, order.poke, order.annotate],
    roles: [clerk, auditor],
    handlers: [flag_large, recount_flagged, flag_then_stop, touch_stores, swallow_in_labeled_block, swallow_in_closure, swallow_in_if],
    role_admin: staff,
}

fn event(subject: &'static str, change: &'static str) -> HandlerEvent {
    HandlerEvent {
        root: RootId::from_raw(1),
        at: EventAt::Seq(9),
        kind: aprumo::handler::On::Event(EventKind { subject, change }),
        causer: Principal {
            kind: PrincipalKind::Person,
            id: 3,
        },
    }
}

fn order(id: u128, total: i64) -> Loaded {
    Loaded {
        id,
        attrs: [("total".to_owned(), Value::Int(total))]
            .into_iter()
            .collect(),
    }
}

fn store(id: u128) -> Loaded {
    Loaded {
        id,
        attrs: Default::default(),
    }
}

/// Runs handler `H` over `targets`: how it ended, and what it asked for.
fn run<H: Handler>(
    ev: HandlerEvent,
    targets: &[Vec<Loaded>],
) -> (Result<(), HandlerStop>, Vec<aprumo::handler::Call>) {
    let calls = Calls::new();
    let cx = HandlerContext::new(ev, targets);
    let result = (H::RUN.run)(&cx, &calls);
    (result, calls.finish())
}

#[test]
fn a_guard_that_holds_lets_the_op_through() {
    let targets = [vec![order(7, 5_000)], vec![store(2)]];
    let (result, calls) = run::<flag_large>(event("Order", "created"), &targets);
    assert_eq!(result, Ok(()));
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].index, 0);
    assert_eq!(calls[0].object, Id(7));
    assert_eq!(calls[0].run.meta.name, "order.flag");
    // The ids in the input are the targets' own.
    assert_eq!(calls[1].index, 1);
    assert_eq!(calls[1].run.meta.name, "order.note");
    assert_eq!(calls[1].input.get("by"), Some(&InputValue::Id(7)));
    let desks = [vec![order(7, 5_000)], vec![store(2), store(5)]];
    let (_, calls) = run::<flag_large>(event("Order", "created"), &desks);
    assert_eq!(
        calls[1].input.get("desks"),
        Some(&InputValue::Ids(vec![2, 5]))
    );
}

#[test]
fn a_run_that_stops_records_no_call_even_after_an_op() {
    // `op!` first, then a guard that does not hold: nothing is asked for.
    let targets = [vec![order(7, 10)]];
    let (result, calls) = run::<flag_then_stop>(event("order", "poke"), &targets);
    assert_eq!(result, Err(HandlerStop::Guard));
    assert!(calls.is_empty());
}

#[test]
fn a_scope_hands_out_a_target_only_as_its_declared_type() {
    let targets = [vec![order(7, 5_000)], vec![store(2)]];
    let calls = Calls::new();
    let cx = HandlerContext::new(event("Order", "created"), &targets);
    let specs = <flag_large as Handler>::RUN.targets;
    let wrong = cx.enter(&calls, specs, |scope| {
        scope
            .one::<Store, aprumo::handler::Read>(0, "o")
            .map(|_| ())
    });
    assert!(
        matches!(
            &wrong,
            Err(HandlerStop::WrongTarget {
                target: "o",
                declared: "Order",
                ..
            })
        ),
        "{wrong:?}"
    );
    let text = wrong.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(text.contains("Store") && text.contains("Order"), "{text}");
    let right = cx.enter(&calls, specs, |scope| {
        scope
            .one::<Order, aprumo::handler::Read>(0, "o")
            .map(|_| ())
    });
    assert_eq!(right, Ok(()));
    let wrong = cx.enter(&calls, specs, |scope| {
        scope
            .all::<Order, aprumo::handler::Reference>(1, "stores")
            .map(|_| ())
    });
    assert!(
        matches!(
            &wrong,
            Err(HandlerStop::WrongTarget {
                target: "stores",
                ..
            })
        ),
        "{wrong:?}"
    );
    // The right type, but `read` where `uses` says `reference`.
    let wrong = cx.enter(&calls, specs, |scope| {
        scope
            .all::<Store, aprumo::handler::Read>(1, "stores")
            .map(|_| ())
    });
    let text = wrong.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        text.contains("read") && text.contains("reference"),
        "{text}"
    );
}

#[test]
fn a_guard_that_does_not_hold_skips_with_no_call() {
    let targets = [vec![order(7, 10)], vec![store(2)]];
    let (result, calls) = run::<flag_large>(event("Order", "created"), &targets);
    assert_eq!(result, Err(HandlerStop::Guard));
    assert!(calls.is_empty());
    // The second guard: no store.
    let targets = [vec![order(7, 5_000)], vec![]];
    let (result, calls) = run::<flag_large>(event("Order", "created"), &targets);
    assert_eq!(result, Err(HandlerStop::Guard));
    assert!(calls.is_empty());
}

#[test]
fn a_missing_target_stops_before_the_do() {
    let (result, calls) = run::<flag_large>(event("Order", "created"), &[]);
    assert_eq!(result, Err(HandlerStop::MissingTarget { target: "o" }));
    assert!(calls.is_empty());
    let targets = [vec![order(7, 5_000)]];
    let (result, _) = run::<flag_large>(event("Order", "created"), &targets);
    assert_eq!(result, Err(HandlerStop::MissingTarget { target: "stores" }));
}

#[test]
fn each_op_records_its_own_index_and_input() {
    let targets = [vec![order(7, 0)]];
    let (result, calls) = run::<recount_flagged>(event("order", "flag"), &targets);
    assert_eq!(result, Ok(()));
    let indexes: Vec<usize> = calls.iter().map(|c| c.index).collect();
    assert_eq!(indexes, [0, 1]);
    assert!(calls.iter().all(|c| c.run.meta.name == "order.recount"));
    let totals: Vec<Option<&InputValue>> = calls.iter().map(|c| c.input.get("total")).collect();
    assert_eq!(
        totals,
        [
            Some(&InputValue::Value(Value::Int(0))),
            Some(&InputValue::Value(Value::Int(1)))
        ]
    );
}

#[test]
fn an_op_in_a_for_records_one_call_per_object() {
    let targets = [vec![order(7, 0)], vec![store(2), store(5)]];
    let (result, calls) = run::<touch_stores>(event("order", "poke"), &targets);
    assert_eq!(result, Ok(()));
    let objects: Vec<Id> = calls.iter().map(|c| c.object).collect();
    assert_eq!(objects, [Id(2), Id(5)]);
    // The same `op!`: the same static index (the key per iteration is
    // R1b's).
    let indexes: Vec<usize> = calls.iter().map(|c| c.index).collect();
    assert_eq!(indexes, [0, 0]);
    assert!(calls.iter().all(|c| c.run.meta.name == "store.touch"));
}

#[test]
fn a_dropped_failure_still_fails_the_run_with_no_call() {
    let targets = [vec![order(7, 0)]];
    for (name, (result, calls)) in [
        (
            "labeled block",
            run::<swallow_in_labeled_block>(event("order", "poke"), &targets),
        ),
        (
            "if as a value",
            run::<swallow_in_if>(event("order", "poke"), &targets),
        ),
    ] {
        assert!(
            matches!(result, Err(HandlerStop::Input { index: 0, .. })),
            "{name}: {result:?}"
        );
        assert!(calls.is_empty(), "{name}");
    }
    let (result, calls) = run::<swallow_in_closure>(event("order", "poke"), &targets);
    assert_eq!(result, Err(HandlerStop::Guard), "closure");
    assert!(calls.is_empty(), "closure");
}
