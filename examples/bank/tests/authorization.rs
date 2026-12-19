//! The bank's generated authorization schema and base policies, in snapshots.

use aprumo::authz::Authorizer;

#[test]
fn catalog_has_no_warnings() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(bank::catalog().check()?, vec![]);
    Ok(())
}

#[test]
fn generated_schema() -> Result<(), Box<dyn std::error::Error>> {
    let authz = Authorizer::new(bank::catalog())?;
    insta::assert_snapshot!(authz.schema_text());
    Ok(())
}

#[test]
fn generated_base_policies() -> Result<(), Box<dyn std::error::Error>> {
    // The two base sets (plan 0.4): `execute` and handler runs, and a
    // confirmation's entries (`base:agents` forbids only `agents: never`).
    let authz = Authorizer::new(bank::catalog())?;
    let both = format!(
        "// execute (Entry::Direct, Entry::Handler)\n{}\n// confirmation (Entry::Proposal, Entry::Confirmed)\n{}",
        authz.base_text_entry(aprumo::authz::Entry::Direct),
        authz.base_text_entry(aprumo::authz::Entry::Proposal),
    );
    insta::assert_snapshot!(both);
    Ok(())
}
