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
