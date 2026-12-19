//! The `base` command on the bank: `explain` (snapshots) and `check`.

use std::path::Path;

use aprumo::authz::Authorizer;
use aprumo::id::RootId;

const POLICIES: &str = include_str!("../policies.cedar");

#[test]
fn every_bank_operation_is_explained() {
    let catalog = bank::catalog();
    let mut all = String::new();
    for run in bank::DECLARATIONS.runnables.iter().flatten() {
        match aprumo_cli::explain::explain(run.meta.name, &bank::DECLARATIONS, &catalog, None) {
            Some(text) => all.push_str(&text),
            None => all.push_str(&format!("missing: {}\n", run.meta.name)),
        }
    }
    insta::assert_snapshot!(all);
}

// Refs: plan 0.4 (C2a2). `agents: allow` that writes `access` through a
// nested Operation compiles and is refused to agents at run time; the
// bank has no such Operation, so `account.freeze` is written by hand
// (no `writes_access` of its own, an `access` write through another).
#[test]
fn explain_says_an_allowed_access_write_through_another_is_refused()
-> Result<(), Box<dyn std::error::Error>> {
    let catalog = bank::catalog();
    let freeze = bank::DECLARATIONS
        .runnables
        .iter()
        .flatten()
        .find(|r| r.meta.name == "account.freeze")
        .ok_or("no account.freeze")?;
    let edited: &'static aprumo::run::Runnable = Box::leak(Box::new(aprumo::run::Runnable {
        meta: aprumo::decl::OperationMeta {
            writes_access: &[],
            agent_structural: Some(aprumo::decl::Structural::Nested("account.lock")),
            ..freeze.meta
        },
        ..**freeze
    }));
    let runnables: Vec<Option<&'static aprumo::run::Runnable>> = bank::DECLARATIONS
        .runnables
        .iter()
        .map(|r| match r {
            Some(run) if run.meta.name == "account.freeze" => Some(edited),
            other => *other,
        })
        .collect();
    let declarations = aprumo::decl::Declarations {
        runnables: Box::leak(runnables.into_boxed_slice()),
        ..bank::DECLARATIONS
    };
    let text = aprumo_cli::explain::explain("account.freeze", &declarations, &catalog, None)
        .ok_or("no account.freeze")?;
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with("agents:"))
        .ok_or("no agents line")?;
    insta::assert_snapshot!(line);
    Ok(())
}

#[test]
fn explain_names_the_root_policies() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = bank::catalog();
    let policies =
        Authorizer::new(catalog.clone())?.root_policies(RootId::from_raw(0), POLICIES)?;
    let text = aprumo_cli::explain::explain(
        "account.open",
        &bank::DECLARATIONS,
        &catalog,
        Some(&policies),
    )
    .ok_or("no account.open")?;
    insta::assert_snapshot!(text);
    Ok(())
}

#[test]
fn explain_shows_who_reads_and_the_get_route() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = bank::catalog();
    let exposed = aprumo_cli::explain::explain("account.read", &bank::DECLARATIONS, &catalog, None)
        .ok_or("no account.read")?;
    assert!(
        exposed.contains("route: GET /r/{root}/account/{id}"),
        "{exposed}"
    );
    let hidden = aprumo_cli::explain::explain("transfer.read", &bank::DECLARATIONS, &catalog, None)
        .ok_or("no transfer.read")?;
    assert!(hidden.contains("route: none"), "{hidden}");
    Ok(())
}

#[test]
fn explain_shows_a_read_model() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = bank::catalog();
    for name in ["accounts", "accounts.view"] {
        let text = aprumo_cli::explain::explain(name, &bank::DECLARATIONS, &catalog, None)
            .ok_or("no read model")?;
        assert!(
            text.contains("route: GET /r/{root}/views/accounts"),
            "{text}"
        );
        assert!(
            text.contains("each row: accounts.view and account.read"),
            "{text}"
        );
        assert!(text.contains("at most 2 rows, 100 examined"), "{text}");
    }
    Ok(())
}

#[test]
fn the_bank_passes_base_check() -> Result<(), Box<dyn std::error::Error>> {
    let sources =
        aprumo_cli::check::read_sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))?;
    let catalog = bank::catalog();
    let policies =
        Authorizer::new(catalog.clone())?.root_policies(RootId::from_raw(0), POLICIES)?;
    let findings =
        aprumo_cli::check::check_sources(&sources, &bank::DECLARATIONS, &catalog, Some(&policies));
    assert!(findings.is_empty(), "{findings:?}");
    Ok(())
}
