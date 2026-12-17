//! `base fix`: rewrites `triggers` from the sources alone (RV-34).

use aprumo_cli::fix::{Fixed, fix_sources};

const HANDLERS: &str = r#"
define_handler! { mark_large, on: Order.created, as: causer,
    uses: { o: self => read },
    do: |_ev, o| op!(order.mark, o),
}
define_handler! { audit_place, on: order.place, as: causer,
    uses: { o: self => read },
    do: |_ev, o| op!(order.mark, o),
}
define_handler! { note_shop, on: Shop.give, as: causer,
    uses: { s: self => read },
    do: |_ev, _s| Ok(()),
}
catalog! {
    operations: [order.place, order.pay, order.mark, shop.give],
    handlers: [mark_large, audit_place, note_shop],
}
"#;

fn fix(ops: &str) -> (String, Vec<Fixed>) {
    let sources = vec![
        ("ops.rs".to_owned(), ops.to_owned()),
        ("handlers.rs".to_owned(), HANDLERS.to_owned()),
    ];
    let (changed, fixed, unreadable) = fix_sources(&sources);
    assert!(unreadable.is_empty());
    let text = changed
        .into_iter()
        .find(|(file, _)| file == "ops.rs")
        .map_or_else(|| ops.to_owned(), |(_, text)| text);
    (text, fixed)
}

#[test]
fn a_missing_triggers_is_added_before_apply() {
    let ops = "define_operation! { place on Order, group: sales, creates: true,
    // the order and its lines
    apply: |_, i| vec![Effect::Set(i)],
}
";
    let (text, fixed) = fix(ops);
    assert_eq!(
        text,
        "define_operation! { place on Order, group: sales, creates: true,
    // the order and its lines
    triggers: [mark_large, audit_place],
    apply: |_, i| vec![Effect::Set(i)],
}
"
    );
    assert_eq!(fixed.len(), 1);
    assert_eq!(fixed[0].operation, "order.place");
}

#[test]
fn a_stale_list_is_replaced_and_comments_outside_it_stay() {
    let ops = "define_operation! { place on Order, group: sales, creates: true, // keep
    triggers: [old_one], // keep too
    apply: |_, i| vec![Effect::Set(i)],
}
";
    let (text, _) = fix(ops);
    assert_eq!(
        text,
        "define_operation! { place on Order, group: sales, creates: true, // keep
    triggers: [mark_large, audit_place], // keep too
    apply: |_, i| vec![Effect::Set(i)],
}
"
    );
}

#[test]
fn an_up_to_date_list_is_left_alone_whatever_its_order() {
    let ops = "define_operation! { place on Order, group: sales, creates: true,
    triggers: [audit_place, mark_large],
    apply: |_, i| vec![Effect::Set(i)],
}
";
    let (text, fixed) = fix(ops);
    assert_eq!(text, ops);
    assert!(fixed.is_empty());
}

#[test]
fn an_extra_handler_is_dropped_to_an_empty_list() {
    let ops = "define_operation! { mark on Order, group: sales,
    triggers: [mark_large],
    apply: |_, _| vec![],
}
";
    let (text, _) = fix(ops);
    assert!(text.contains("triggers: [],"), "{text}");
}

#[test]
fn an_operation_written_through_counts() {
    // `order.pay` writes `shop.give`, which generates `Shop.give`.
    let ops = "define_operation! { pay on Order, group: sales,
    uses: { s: input.shop => reference + shop.give },
    input: { shop: Id },
    apply: |_, _| vec![],
}
define_operation! { give on Shop, group: sales, apply: |_, _| vec![] }
";
    let (text, fixed) = fix(ops);
    // `shop.give` run on its own generates `Shop.updated`, not `Shop.give`.
    let names: Vec<&str> = fixed.iter().map(|f| f.operation.as_str()).collect();
    assert_eq!(names, ["order.pay"]);
    assert!(text.contains("triggers: [note_shop],\n    apply"), "{text}");
}

#[test]
fn with_apply_on_a_shared_line_triggers_goes_just_before_it() {
    let ops = "define_operation! { open on Order, creates: true, apply: |_, _| vec![] }\n";
    let (text, _) = fix(ops);
    assert_eq!(
        text,
        "define_operation! { open on Order, creates: true, triggers: [mark_large], apply: |_, _| vec![] }\n"
    );
}

#[test]
fn a_file_that_is_not_rust_is_reported_and_left_alone() {
    let sources = vec![
        ("broken.rs".to_owned(), "fn {".to_owned()),
        ("handlers.rs".to_owned(), HANDLERS.to_owned()),
    ];
    let (changed, _, unreadable) = fix_sources(&sources);
    assert!(changed.is_empty());
    assert_eq!(unreadable.len(), 1);
    assert_eq!(unreadable[0].file, "broken.rs");
}

#[test]
fn without_check_nor_apply_triggers_goes_after_the_header() {
    let ops = "define_operation! { open on Order, creates: true }\n";
    let (text, _) = fix(ops);
    assert_eq!(
        text,
        "define_operation! { open on Order, triggers: [mark_large], creates: true }\n"
    );
}
