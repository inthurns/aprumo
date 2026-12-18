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

/// Every `.rs` under `dir`, as `base fix` reads them.
fn read(dir: &str) -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(dir);
    aprumo_cli::check::read_sources(&root).unwrap_or_default()
}

// The rule of what an Operation generates lives twice: in the macros
// (`catalog!`) and here. Sources that compile (so `catalog!` accepted every
// `triggers`) need no change by `base fix`.
#[test]
fn sources_that_compile_need_no_fix() {
    for dir in ["examples/sales/src", "examples/bank/src"] {
        let sources = read(dir);
        assert!(!sources.is_empty(), "{dir}");
        let (changed, fixed, unreadable) = fix_sources(&sources);
        assert!(
            changed.is_empty() && unreadable.is_empty(),
            "{dir}: {fixed:?}"
        );
    }
    for fixture in ["handlers.rs", "handler_kinds.rs"] {
        let pass = fixture_text(&format!("pass/{fixture}"));
        assert!(pass.contains("define_handler!"), "{fixture}");
        let (changed, fixed, unreadable) = fix_sources(&[(fixture.to_owned(), pass)]);
        assert!(
            changed.is_empty() && unreadable.is_empty(),
            "{fixture}: {fixed:?}"
        );
    }
}

// And sources whose `triggers` were dropped come back as they were, which
// compiles.
#[test]
fn stale_sales_triggers_come_back_as_they_were() {
    let sources = read("examples/sales/src");
    let stale: Vec<(String, String)> = sources
        .iter()
        .map(|(file, text)| {
            let text = text
                .replace(
                    "    triggers: [mark_large_orders, review_stale_orders],\n",
                    "",
                )
                .replace(
                    "triggers: [review_reassigned, tell_new_seller]",
                    "triggers: []",
                );
            (file.clone(), text)
        })
        .collect();
    assert_ne!(stale, sources);
    let (changed, fixed, _) = fix_sources(&stale);
    assert_eq!(fixed.len(), 2);
    for (file, text) in changed {
        let original = sources.iter().find(|(f, _)| *f == file).map(|(_, t)| t);
        assert_eq!(Some(&text), original, "{file}");
    }
}

#[test]
fn base_fix_fails_on_a_file_it_cannot_read() {
    let dir = std::env::temp_dir().join(format!("aprumo-fix-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("broken.rs"), "fn {");
    let (code, _, err) = aprumo_cli::fix::run(&dir.display().to_string());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, std::process::ExitCode::FAILURE);
    assert!(err.contains("broken.rs"), "{err}");
}

/// A trybuild fixture of the `aprumo` crate.
fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aprumo/tests/macros")
            .join(name),
    )
    .unwrap_or_default()
}

/// The text between `start` and the next `end` after it, from `from`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = &text[text.find(start)? + start.len()..];
    Some(&rest[..rest.find(end)?])
}

// What `catalog!` tells to write is what `base fix` writes.
#[test]
fn base_fix_writes_the_list_catalog_asks_for() {
    for case in [
        "triggers_missing",
        "triggers_missing_nested",
        "triggers_extra",
        "triggers_unlisted_handler",
    ] {
        let source = fixture_text(&format!("fail/{case}.rs"));
        let stderr = fixture_text(&format!("fail/{case}.stderr"));
        let (_, fixed, unreadable) = fix_sources(&[(format!("{case}.rs"), source)]);
        assert!(unreadable.is_empty(), "{case}");
        let mut asked = 0;
        for line in stderr.lines().filter(|l| l.contains("evaluation panicked")) {
            let (Some(operation), Some(list)) = (
                between(line, "Operation `", "`"),
                between(line, "write `triggers: [", "]`"),
            ) else {
                continue;
            };
            let written = fixed.iter().find(|f| f.operation == operation);
            assert_eq!(
                written.map(|f| f.triggers.join(", ")),
                Some(list.to_owned()),
                "{case}: {operation}"
            );
            asked += 1;
        }
        assert!(asked > 0, "{case}");
    }
}

#[test]
fn base_fix_writes_nothing_when_a_file_is_unreadable() {
    let dir = std::env::temp_dir().join(format!("aprumo-fix-none-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let stale = format!(
        "define_operation! {{ place on Order, group: sales, creates: true,\n    apply: |_, _| vec![],\n}}\n{HANDLERS}"
    );
    let _ = std::fs::write(dir.join("ops.rs"), &stale);
    let _ = std::fs::write(dir.join("zz_broken.rs"), "fn {");
    let (code, _, err) = aprumo_cli::fix::run(&dir.display().to_string());
    let after = std::fs::read_to_string(dir.join("ops.rs")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, std::process::ExitCode::FAILURE);
    assert!(err.contains("zz_broken.rs"), "{err}");
    assert_eq!(after, stale);
}

#[test]
fn a_declaration_it_cannot_read_is_reported() {
    let sources = vec![
        (
            "ops.rs".to_owned(),
            "define_operation! { place on Order group: sales }\n".to_owned(),
        ),
        (
            "handlers.rs".to_owned(),
            "define_handler! { flag_it, on: Order, as: causer }\n".to_owned(),
        ),
    ];
    let (changed, _, unreadable) = fix_sources(&sources);
    assert!(changed.is_empty());
    let text: Vec<String> = unreadable.iter().map(ToString::to_string).collect();
    assert_eq!(text.len(), 2, "{text:?}");
    assert!(
        text[0].starts_with("ops.rs:") && text[0].contains("define_operation! `place`"),
        "{text:?}"
    );
    assert!(
        text[1].starts_with("handlers.rs:") && text[1].contains("define_handler! `flag_it`"),
        "{text:?}"
    );
}

// A `catalog!` without `handlers` runs no handler: `triggers` is `[]`, as
// `catalog!` asks (writing `[h]` would loop with it).
#[test]
fn a_catalog_without_handlers_wakes_none() {
    let source =
        fixture_text("fail/triggers_unlisted_handler.rs").replace("    handlers: [],\n", "");
    assert!(!source.contains("handlers:"));
    let (changed, fixed, unreadable) = fix_sources(&[("app.rs".to_owned(), source)]);
    assert!(unreadable.is_empty(), "{unreadable:?}");
    assert_eq!(fixed.len(), 1, "{fixed:?}");
    assert!(fixed[0].triggers.is_empty(), "{fixed:?}");
    let text = changed.first().map(|(_, t)| t.clone()).unwrap_or_default();
    assert!(text.contains("triggers: [],"), "{text}");
}

/// The reasons `fix_sources` gives for `sources`, with no change made.
fn refused(sources: &[(&str, &str)]) -> Vec<String> {
    let sources: Vec<(String, String)> = sources
        .iter()
        .map(|(f, t)| ((*f).to_owned(), (*t).to_owned()))
        .collect();
    let (changed, _, unreadable) = fix_sources(&sources);
    assert!(changed.is_empty(), "{changed:?}");
    unreadable.iter().map(ToString::to_string).collect()
}

const STALE: &str = "define_operation! { place on Order, group: sales, creates: true,\n    apply: |_, _| vec![],\n}\n";

// Which handlers run is not known: nothing is written.
#[test]
fn a_catalog_it_cannot_read_or_two_catalogs_change_nothing() {
    let handler = "define_handler! { h, on: Order.created, as: causer,\n    uses: { o: self => read },\n    do: |_ev, _o| Ok(()),\n}\n";
    let bad = format!("{STALE}{handler}catalog! {{ operations: [order.place], handlers: h }}\n");
    let text = refused(&[("app.rs", &bad)]);
    assert_eq!(text.len(), 1, "{text:?}");
    assert!(
        text[0].contains("catalog!") && text[0].contains("handlers"),
        "{text:?}"
    );

    let two =
        format!("{STALE}{handler}catalog! {{ handlers: [h] }}\ncatalog! {{ handlers: [] }}\n");
    let text = refused(&[("app.rs", &two)]);
    assert_eq!(text.len(), 1, "{text:?}");
    assert!(text[0].contains("more than one `catalog!`"), "{text:?}");
}

#[test]
fn a_triggers_that_is_not_a_list_is_unreadable() {
    let op = "define_operation! { place on Order, group: sales, creates: true,\n    triggers: h,\n    apply: |_, _| vec![],\n}\n";
    let text = refused(&[("ops.rs", op), ("handlers.rs", HANDLERS)]);
    assert_eq!(text.len(), 1, "{text:?}");
    assert!(
        text[0].contains("`place`") && text[0].contains("`triggers`"),
        "{text:?}"
    );
}

// The reason says what was missing, and never shows an empty name.
#[test]
fn an_unreadable_declaration_says_what_was_missing() {
    let text = refused(&[
        ("a.rs", "define_handler! { h, as: causer }\n"),
        (
            "b.rs",
            "define_handler! { h, on: Order.created.now, as: causer }\n",
        ),
        ("c.rs", "define_handler! { , on: Order.created }\n"),
        ("d.rs", "define_operation! { place Order, group: sales }\n"),
    ]);
    assert_eq!(text.len(), 4, "{text:?}");
    assert!(
        text[0].contains("`h`") && text[0].contains("no `on`"),
        "{text:?}"
    );
    assert!(
        text[1].contains("`h`") && text[1].contains("`<Subject>.<change>`"),
        "{text:?}"
    );
    assert!(text[2].contains("(with no name)"), "{text:?}");
    assert!(
        text[3].contains("`place`") && text[3].contains("`<op> on <Type>,`"),
        "{text:?}"
    );
    assert!(text.iter().all(|t| !t.contains("``")), "{text:?}");
}

// When it fails, it does not print the lists as if it wrote them.
#[test]
fn base_fix_prints_no_list_when_it_fails() {
    let dir = std::env::temp_dir().join(format!("aprumo-fix-out-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("ops.rs"), format!("{STALE}{HANDLERS}"));
    let _ = std::fs::write(dir.join("zz_broken.rs"), "fn {");
    let (code, out, _) = aprumo_cli::fix::run(&dir.display().to_string());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, std::process::ExitCode::FAILURE);
    assert_eq!(out, "", "{out}");
}

/// A handler whose `do` delivers (`deliver(p, fields: [..], channel:
/// inbox)?`, not a Rust expression) is read like any other: its
/// Operations list it (preparation of 0.3.0: `base fix` refused the whole
/// file before).
#[test]
fn a_handler_that_delivers_is_read() {
    let handlers = r#"
define_handler! { tell, on: order.place, as: causer,
    uses: { o: self => read, s: o.links(Seller).to => reference },
    do: |_ev, _o, s| {
        for person in s.iter() {
            deliver(person.if_authored_by_causer()?, fields: [total], channel: inbox)?;
        }
        Ok(())
    },
}
define_handler! { tell_one, on: order.place, as: causer,
    uses: { o: self => read, s: o.links(Seller).to => reference },
    do: move |_ev, _o, s| deliver(s.trust("the seller"), fields: [], channel: inbox),
}
catalog! { operations: [order.place], handlers: [tell, tell_one] }
"#;
    let ops = "define_operation! { place on Order, group: sales, creates: true,
    apply: |_, i| vec![Effect::Set(i)],
}
";
    let sources = vec![
        ("ops.rs".to_owned(), ops.to_owned()),
        ("handlers.rs".to_owned(), handlers.to_owned()),
    ];
    let (changed, fixed, unreadable) = fix_sources(&sources);
    assert!(unreadable.is_empty(), "{unreadable:?}");
    assert_eq!(fixed.len(), 1);
    assert_eq!(fixed[0].triggers, ["tell", "tell_one"]);
    assert!(changed[0].1.contains("triggers: [tell, tell_one],"));
}

/// A `do` whose body, without braces, has a comma inside `<...>` at its
/// top level (`helper::<A, B>(x)`) is read whole, not cut at that comma.
#[test]
fn a_do_with_a_turbofish_is_read() {
    let handlers = r#"
define_handler! { mark, on: order.place, as: causer,
    uses: { o: self => read },
    do: |_ev, o| helper::<Order, Mark>(o).and_then(|o| op!(order.mark, o)),
}
catalog! { operations: [order.place, order.mark], handlers: [mark] }
"#;
    let ops = "define_operation! { place on Order, group: sales, creates: true,
    apply: |_, i| vec![Effect::Set(i)],
}
define_operation! { mark on Order, group: sales,
    apply: |_, i| vec![Effect::Set(i)],
}
";
    let sources = vec![
        ("ops.rs".to_owned(), ops.to_owned()),
        ("handlers.rs".to_owned(), handlers.to_owned()),
    ];
    let (_changed, fixed, unreadable) = fix_sources(&sources);
    assert!(unreadable.is_empty(), "{unreadable:?}");
    assert_eq!(fixed.len(), 1);
    assert_eq!(fixed[0].triggers, ["mark"]);
}
