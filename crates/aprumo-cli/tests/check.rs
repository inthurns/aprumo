//! `base check`: a planted example for each finding.

use aprumo::authz::Authorizer;
use aprumo::id::RootId;
use aprumo_cli::check::{Finding, check_sources};

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Note {
        attrs: { body: Text },
        permissions: { read: notes },
        ops: [touch, purge, lonely],
    }}
    define_link! { Holder: Note -> Person, ref, cedar_attr: owner("holder") }
    define_operation! { touch on Note, group: notes }
    define_operation! { purge on Note, group: admin, sensitive: true }
    // Its group is in no role: a catalog warning.
    define_operation! { lonely on Note, group: orphans }
    define_role! { writer: [notes, admin] }

    catalog! {
        types: [Note],
        links: [Holder],
        operations: [note.touch, note.purge, note.lonely],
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
