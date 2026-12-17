//! `base check`: a planted example for each finding.

use aprumo::authz::Authorizer;
use aprumo::id::RootId;
use aprumo_cli::check::{Finding, check_sources};

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Note {
        attrs: { body: Text, locked: Bool access init false },
        permissions: { read: notes },
        ops: [touch, purge, lonely, sweep],
    }}
    define_link! { Holder: Note -> Person, ref, cedar_attr: owner("holder") }
    define_operation! { touch on Note, group: notes }
    define_operation! { purge on Note, group: admin, sensitive: true }
    // Sensitive, and reads a Note: a policy on `note.read` reaches it.
    define_operation! { sweep on Note, group: admin, sensitive: true,
        uses: { me: self => read },
    }
    // Its group is in no role: a catalog warning.
    define_operation! { lonely on Note, group: orphans }
    define_role! { writer: [notes, admin] }

    catalog! {
        types: [Note],
        links: [Holder],
        operations: [note.touch, note.purge, note.lonely, note.sweep],
        roles: [writer],
        role_admin: admin,
    }
}

/// An app with a shadow Link (see the bank's shadow test).
mod shadowed {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Account {
        attrs: { balance: Money(BRL) },
        invariants: [balance >= 0],
        actions: { debit: balance -= Money+ },
        permissions: { read: notes, debit: notes },
    }}
    define_type! { Note { attrs: { body: Text }, ops: [poke] } }
    define_link! { Holder: Account -> Person, ref }
    const _: () = {
        define_link! { Holder: Note -> Account, ref }
        define_operation! { poke on Note, group: notes,
            uses: { a: self.links(Holder).to => read + account.debit },
        }
    };
    define_role! { writer: [notes] }
    catalog! {
        types: [Account, Note],
        links: [Holder],
        operations: [note.poke],
        roles: [writer],
        role_admin: notes,
    }
}

fn source(file: &str, text: &str) -> (String, String) {
    (file.to_owned(), text.to_owned())
}

#[test]
fn a_declaration_outside_the_catalog_is_found() {
    let sources = [source(
        "src/ghost.rs",
        "aprumo::define_type! { Ghost { attrs: { x: Text } } }",
    )];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    assert!(findings.contains(&Finding::NotListed {
        file: "src/ghost.rs".into(),
        macro_name: "define_type".into(),
        name: "Ghost".into(),
    }));
    let operation = [source(
        "src/op.rs",
        "define_operation! { erase on Note, group: notes }",
    )];
    let findings = check_sources(&operation, &app::DECLARATIONS, &app::catalog(), None);
    assert!(findings.contains(&Finding::NotListed {
        file: "src/op.rs".into(),
        macro_name: "define_operation".into(),
        name: "note.erase".into(),
    }));
}

#[test]
fn a_read_model_outside_the_catalog_is_found() {
    let sources = [source(
        "src/lists.rs",
        "aprumo::define_read_model! { notes on Note, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [body], filters: [], max_page: 10, max_scan: 100 }",
    )];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    assert!(
        findings.contains(&Finding::NotListed {
            file: "src/lists.rs".into(),
            macro_name: "define_read_model".into(),
            name: "notes".into(),
        }),
        "{findings:?}"
    );
}

#[test]
fn a_handler_outside_the_catalog_is_found() {
    let sources = [source(
        "src/reactions.rs",
        "aprumo::define_handler! { tidy, on: Note.updated, as: causer, uses: { n: self => reference }, do: |_ev, n| op!(note.touch, n) }",
    )];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    assert!(
        findings.contains(&Finding::NotListed {
            file: "src/reactions.rs".into(),
            macro_name: "define_handler".into(),
            name: "tidy".into(),
        }),
        "{findings:?}"
    );
}

#[test]
fn a_declaration_below_module_level_is_found() {
    let sources = [
        source("src/a.rs", "fn f() { define_link! { L: A -> B, ref } }"),
        source(
            "src/b.rs",
            "const _: () = { define_operation! { x on Note, group: notes } };",
        ),
        source(
            "src/c.rs",
            "impl X { fn g() { let _ = 1; define_role!{ r: [notes] }; } }",
        ),
    ];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    let nested = findings
        .iter()
        .filter(|f| matches!(f, Finding::NotAtModuleLevel { .. }))
        .count();
    assert_eq!(nested, 3, "{findings:?}");
}

#[test]
fn a_shadow_link_is_found() {
    let findings = check_sources(&[], &shadowed::DECLARATIONS, &shadowed::catalog(), None);
    assert!(findings.contains(&Finding::Shadowed {
        operation: "note.poke".into(),
        link: "Holder".into(),
    }));
}

#[test]
fn a_group_in_no_role_is_found() {
    let findings = check_sources(&[], &app::DECLARATIONS, &app::catalog(), None);
    assert!(
        findings
            .iter()
            .any(|f| matches!(f, Finding::Catalog(text) if text.contains("orphans"))),
        "{findings:?}"
    );
}

#[test]
fn a_policy_letting_an_attribute_unlock_a_sensitive_operation_is_found()
-> Result<(), Box<dyn std::error::Error>> {
    let catalog = app::catalog();
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"forbid(principal, action == Aprumo::Action::"note.purge", resource)
             unless { resource has holder && resource.holder == principal };"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    assert!(findings.contains(&Finding::SensitiveUnlock {
        policy: 0,
        operation: "note.purge".into(),
        attrs: vec!["holder".into()],
    }));
    Ok(())
}

#[test]
fn a_file_that_is_not_rust_is_found() {
    let findings = check_sources(
        &[source("src/bad.rs", "fn (")],
        &app::DECLARATIONS,
        &app::catalog(),
        None,
    );
    assert!(findings.contains(&Finding::Unreadable {
        file: "src/bad.rs".into()
    }));
}

#[test]
fn a_renamed_or_wrapped_declaration_is_found() {
    let sources = [
        source(
            "src/a.rs",
            "use aprumo::define_type as dt;\ndt! { Alias1 { attrs: { x: Text } } }",
        ),
        source(
            "src/b.rs",
            "macro_rules! hide { () => { aprumo::define_type! { Hidden { attrs: { x: Text } } } }; }\nhide!();",
        ),
        source(
            "src/c.rs",
            "cfg_if::cfg_if! { if #[cfg(x)] { define_link! { L: A -> B, ref } } }",
        ),
    ];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    let hidden: Vec<&Finding> = findings
        .iter()
        .filter(|f| matches!(f, Finding::Hidden { .. }))
        .collect();
    assert_eq!(hidden.len(), 3, "{findings:?}");
}

#[test]
fn a_same_name_declaration_elsewhere_is_not_the_listed_one() {
    // The listed `Note` is `app::Note`: the same name in another module is
    // not it.
    let here = [source(
        "src/app.rs",
        "define_type! { Note { attrs: { body: Text } } }",
    )];
    assert!(
        check_sources(&here, &app::DECLARATIONS, &app::catalog(), None)
            .iter()
            .all(|f| !matches!(f, Finding::NotListed { .. }))
    );
    let elsewhere = [source(
        "src/other.rs",
        "define_type! { Note { attrs: { y: Int } } }",
    )];
    let findings = check_sources(&elsewhere, &app::DECLARATIONS, &app::catalog(), None);
    assert!(findings.contains(&Finding::NotListed {
        file: "src/other.rs".into(),
        macro_name: "define_type".into(),
        name: "Note".into(),
    }));
}

#[test]
fn test_modules_are_not_the_app() {
    let sources = [source(
        "src/app.rs",
        "#[cfg(test)]\nmod tests { aprumo::define_type! { Scratch { attrs: { x: Text } } } }",
    )];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    assert!(
        findings
            .iter()
            .all(|f| !matches!(f, Finding::NotListed { .. })),
        "{findings:?}"
    );
}

#[test]
fn bad_command_lines_are_usage_errors() {
    let run = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        let (code, _, _) = aprumo_cli::run(&args, app::DECLARATIONS, app::catalog());
        code
    };
    let usage = std::process::ExitCode::from(2);
    for args in [
        &["check", "--polcies", "x"][..],
        &["check", "--policies"][..],
        &["check", "extra"][..],
        &["check", "--src", "a", "--src", "b"][..],
        &["explain"][..],
        &["new", "type", "--group", "g"][..],
        &["new", "type", "Type", "--group", "g"][..],
        &["new", "operation", "note.type", "--group", "g"][..],
        &["frobnicate"][..],
    ] {
        assert_eq!(run(args), usage, "{args:?}");
    }
}

/// An app with an Operation written through another (for `explain`).
mod nested {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Order { attrs: { open: Bool }, permissions: { read: sales }, ops: [close, peek] } }
    define_type! { Shop { attrs: { name: Text }, ops: [wrap] } }
    define_link! { Sells: Shop -> Order, ref }
    define_operation! { close on Order, group: sales,
        apply: |order, _input| order.set_open(false),
    }
    define_operation! { wrap on Shop, group: sales,
        uses: { orders: self.links(Sells).to => read + order.close },
        apply: |_shop, _input, orders| {
            for order in orders.iter() {
                order.close(OrderCloseInput {});
            }
        },
    }
    // Goes through another Shop (its Sells Links).
    define_operation! { peek on Order, group: sales,
        input: { shop: Id },
        uses: { sold: input.shop.links(Sells).to => read },
    }
    define_role! { seller: [sales] }
    catalog! {
        types: [Order, Shop],
        links: [Sells],
        operations: [order.close, order.peek, shop.wrap],
        roles: [seller],
        role_admin: sales,
    }
}

#[test]
fn explain_shows_what_runs_through_another_operation() {
    let text =
        aprumo_cli::explain::explain("shop.wrap", &nested::DECLARATIONS, &nested::catalog(), None)
            .unwrap_or_default();
    assert!(
        text.contains("Order orders: close (runs its check and apply there)"),
        "{text}"
    );
    assert!(
        text.contains("Objects orders's path goes through: FOR SHARE"),
        "{text}"
    );
    assert!(text.contains("refused before any Object (403)"), "{text}");
}

#[test]
fn an_unconditional_permit_on_a_sensitive_operation_fails() -> Result<(), Box<dyn std::error::Error>>
{
    let catalog = app::catalog();
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"permit(principal, action == Aprumo::Action::"note.purge", resource);"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    let finding = Finding::UnconditionalPermit {
        policy: 0,
        operation: "note.purge".into(),
    };
    assert!(findings.contains(&finding), "{findings:?}");
    assert!(finding.is_error());
    // A condition that reads nothing is no condition.
    for empty in [
        r#"permit(principal, action == Aprumo::Action::"note.purge", resource) when { true };"#,
        r#"permit(principal, action == Aprumo::Action::"note.purge", resource) unless { false };"#,
    ] {
        let policies =
            Authorizer::new(catalog.clone())?.root_policies(RootId::from_raw(0), empty)?;
        let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
        assert!(findings.contains(&finding), "{empty}: {findings:?}");
    }
    // One that reads an attribute is a condition.
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"permit(principal, action == Aprumo::Action::"note.purge", resource)
             when { resource has holder && resource.holder == principal };"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    assert!(!findings.contains(&finding), "{findings:?}");
    Ok(())
}

#[test]
fn an_unconditional_permit_on_a_target_permission_of_a_sensitive_operation_fails()
-> Result<(), Box<dyn std::error::Error>> {
    let catalog = app::catalog();
    let finding = Finding::UnconditionalTargetPermit {
        policy: 0,
        permission: "note.read".into(),
        operation: "note.sweep".into(),
    };
    assert!(finding.is_error());
    for text in [
        r#"permit(principal, action == Aprumo::Action::"note.read", resource);"#,
        r#"permit(principal, action == Aprumo::Action::"note.read", resource) when { true };"#,
        r#"permit(principal, action == Aprumo::Action::"note.read", resource) unless { false };"#,
    ] {
        let policies =
            Authorizer::new(catalog.clone())?.root_policies(RootId::from_raw(0), text)?;
        let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
        assert!(findings.contains(&finding), "{text}: {findings:?}");
    }
    // Reading an attribute makes it a warning (indirect unlock), not this.
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"permit(principal, action == Aprumo::Action::"note.read", resource)
             when { resource has holder && resource.holder == principal };"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    assert!(!findings.contains(&finding), "{findings:?}");
    Ok(())
}

#[test]
fn an_indirect_unlock_and_an_empty_requires_are_warnings() -> Result<(), Box<dyn std::error::Error>>
{
    let catalog = app::catalog();
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"permit(principal, action == Aprumo::Action::"note.read", resource)
             when { resource has holder && resource.holder == principal };"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    let indirect = Finding::IndirectUnlock {
        policy: 0,
        permission: "note.read".into(),
        operation: "note.sweep".into(),
        attrs: vec!["holder".into()],
    };
    let empty = Finding::EmptyRequires {
        link: "Holder".into(),
    };
    assert!(findings.contains(&indirect), "{findings:?}");
    assert!(findings.contains(&empty), "{findings:?}");
    assert!(!indirect.is_error() && !empty.is_error());
    Ok(())
}

#[test]
fn explain_shows_what_a_path_goes_through() {
    let text = aprumo_cli::explain::explain(
        "order.peek",
        &nested::DECLARATIONS,
        &nested::catalog(),
        None,
    )
    .unwrap_or_default();
    assert!(
        text.contains(
            "goes through input.shop: needs <its type>.read there (refused looks like missing: 409)"
        ),
        "{text}"
    );
    // `self` is authorized by the Operation itself: no line for it.
    let wrap =
        aprumo_cli::explain::explain("shop.wrap", &nested::DECLARATIONS, &nested::catalog(), None)
            .unwrap_or_default();
    assert!(!wrap.contains("goes through self"), "{wrap}");
}

#[test]
fn writing_an_access_attribute_that_frees_a_sensitive_operation_is_a_warning()
-> Result<(), Box<dyn std::error::Error>> {
    let catalog = app::catalog();
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"permit(principal, action == Aprumo::Action::"note.purge", resource) when { resource.locked };"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    let touch = Finding::SensitiveAccessWrite {
        policy: 0,
        operation: "note.touch".into(),
        attr: "locked".into(),
        unlocks: "note.purge".into(),
    };
    assert!(findings.contains(&touch), "{findings:?}");
    assert!(!touch.is_error());
    // A permit of a non-sensitive Operation reading it: nothing.
    let policies = Authorizer::new(catalog.clone())?.root_policies(
        RootId::from_raw(0),
        r#"permit(principal, action == Aprumo::Action::"note.touch", resource) when { resource.locked };"#,
    )?;
    let findings = check_sources(&[], &app::DECLARATIONS, &catalog, Some(&policies));
    assert!(
        !findings
            .iter()
            .any(|f| matches!(f, Finding::SensitiveAccessWrite { .. })),
        "{findings:?}"
    );
    Ok(())
}
