//! `.trust` and `trust.lock` in `base check` (plan 0.3, D12, RV-32): every
//! `.trust` is listed, and one without its entry, or an entry without its
//! `.trust`, fails the check.

use aprumo_cli::check::Finding;
use aprumo_cli::trust::{TrustUse, check_lock, trust_uses};

/// A handler with two `.trust`: on an `op!` target and on a field.
const SOURCE: &str = r#"
use aprumo::define_handler;

define_handler! { vouched, on: ticket.cite, as: system(owner: lead, ops: [ticket.mark, ticket.point]),
    uses: { t: self => read, cited: t.links(Cites).to => reference },
    do: |_ev, t, cited| {
        for other in cited.iter() {
            op!(ticket.mark, other.trust("a lead reviews every citation"), TicketMarkInput { note: "seen".to_owned() })?;
        }
        op!(ticket.point, t, TicketPointInput {
            title: t.view().title().unwrap_or_default().to_owned().trust("titles are set by leads"),
        })
    },
}
"#;

fn sources(text: &str) -> Vec<(String, String)> {
    vec![("src/handlers.rs".to_owned(), text.to_owned())]
}

fn uses() -> Vec<TrustUse> {
    trust_uses(&sources(SOURCE))
}

fn lock_of(uses: &[TrustUse]) -> String {
    let mut lock = String::from("# reviewed\n\n");
    for u in uses {
        lock.push_str(&u.entry());
        lock.push('\n');
    }
    lock
}

fn errors(findings: &[Finding]) -> Vec<&Finding> {
    findings.iter().filter(|f| f.is_error()).collect()
}

#[test]
fn every_trust_is_found_with_where_and_why() {
    let uses = uses();
    assert_eq!(uses.len(), 2, "{uses:?}");
    assert_eq!(
        (
            uses[0].handler.as_str(),
            uses[0].op,
            uses[0].argument.as_str()
        ),
        ("vouched", 0, "target")
    );
    assert_eq!(uses[0].reason, "a lead reviews every citation");
    assert_eq!(uses[0].line, 8);
    assert_eq!((uses[1].op, uses[1].argument.as_str()), (1, "title"));
    assert_eq!(uses[1].occurrence, 1);
    assert_eq!(uses[0].hash.len(), aprumo_cli::trust::HASH_DIGITS);
}

#[test]
fn a_trust_without_its_entry_fails_the_check() -> Result<(), String> {
    let uses = uses();
    // Only the first is locked.
    let lock = lock_of(&uses[..1]);
    let findings = check_lock(&uses, Some(&lock));
    let errors = errors(&findings);
    assert_eq!(errors.len(), 1, "{findings:?}");
    let Finding::TrustUnlocked { line, entry, .. } = errors[0] else {
        return Err(format!("{errors:?}"));
    };
    assert_eq!(*line, 11);
    // The message gives the line to add.
    assert!(errors[0].to_string().contains(entry.as_str()));
    // Every `.trust` is listed, locked or not, with file, line and reason.
    let listed = findings
        .iter()
        .filter(|f| matches!(f, Finding::TrustListed { .. }))
        .count();
    assert_eq!(listed, 2);
    assert!(findings[0].to_string().contains("src/handlers.rs:8"));
    Ok(())
}

#[test]
fn with_every_entry_the_check_passes() {
    let uses = uses();
    let findings = check_lock(&uses, Some(&lock_of(&uses)));
    assert!(errors(&findings).is_empty(), "{findings:?}");
}

#[test]
fn no_lock_given_fails_when_the_source_trusts() {
    let findings = check_lock(&uses(), None);
    assert!(
        errors(&findings)
            .iter()
            .any(|f| matches!(f, Finding::TrustLockMissing { count: 2, .. })),
        "{findings:?}"
    );
    // And passes when nothing is trusted.
    assert!(check_lock(&[], None).is_empty());
}

#[test]
fn an_entry_whose_trust_is_gone_fails_the_check() {
    let uses = uses();
    let lock = format!(
        "{}vouched op7.target #9 0000000000000000 left over\n",
        lock_of(&uses)
    );
    let findings = check_lock(&uses, Some(&lock));
    let errors = errors(&findings);
    assert_eq!(errors.len(), 1, "{findings:?}");
    assert!(matches!(errors[0], Finding::TrustStale { .. }));
}

#[test]
fn moving_or_changing_a_trust_needs_a_new_entry() {
    let uses = uses();
    let lock = lock_of(&uses);
    // Another expression trusted at the same place.
    let changed = SOURCE.replace("other.trust(", "cited_again(other).trust(");
    let findings = check_lock(&trust_uses(&sources(&changed)), Some(&lock));
    assert!(
        errors(&findings)
            .iter()
            .any(|f| matches!(f, Finding::TrustUnlocked { .. })),
        "{findings:?}"
    );
    // Another reason.
    let reworded = SOURCE.replace("titles are set by leads", "titles are fine");
    let findings = check_lock(&trust_uses(&sources(&reworded)), Some(&lock));
    assert!(!errors(&findings).is_empty(), "{findings:?}");
    // The same `.trust` after an `op!` added before it: another `op!` index.
    let moved = SOURCE.replace(
        "        for other in cited.iter() {",
        "        op!(ticket.mark, t, TicketMarkInput { note: \"first\".to_owned() })?;\n        for other in cited.iter() {",
    );
    let findings = check_lock(&trust_uses(&sources(&moved)), Some(&lock));
    assert!(!errors(&findings).is_empty(), "{findings:?}");
    // Moved down the file, nothing else changed: the same entries.
    let shifted = format!("\n\n\n{SOURCE}");
    let findings = check_lock(&trust_uses(&sources(&shifted)), Some(&lock));
    assert!(errors(&findings).is_empty(), "{findings:?}");
}
