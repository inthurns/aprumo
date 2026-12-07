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
    let authz = Authorizer::new(bank::catalog())?;
    insta::assert_snapshot!(authz.base_text());
    Ok(())
}
