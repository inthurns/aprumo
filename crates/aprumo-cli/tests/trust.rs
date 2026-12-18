//! `.trust` and `trust.lock` in `base check` (plan 0.3, D12, RV-32): every
//! `.trust` is listed, and one without its entry, or an entry without its
//! `.trust`, fails the check.

use aprumo::handler::TrustCall;
use aprumo_cli::check::Finding;
use aprumo_cli::trust::{TrustUse, check_lock, from_handlers, trust_uses};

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
            uses[0].call,
            uses[0].argument.as_str()
        ),
        ("vouched", TrustCall::Op(0), "target")
    );
    assert_eq!(uses[0].reason, "a lead reviews every citation");
    assert_eq!(uses[0].line, 8);
    assert_eq!(
        (uses[1].call, uses[1].argument.as_str()),
        (TrustCall::Op(1), "title")
    );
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

#[path = "trust_app/mod.rs"]
mod app;

const APP: &str = include_str!("trust_app/mod.rs");
const APP_FILE: &str = "tests/trust_app/mod.rs";

fn app_uses() -> Vec<TrustUse> {
    let sources = vec![(APP_FILE.to_owned(), APP.to_owned())];
    from_handlers(app::DECLARATIONS.handlers, &trust_uses(&sources))
}

#[test]
fn a_trust_a_macro_writes_is_read_from_the_catalog() -> Result<(), String> {
    let uses = app_uses();
    let names: Vec<&str> = uses.iter().map(|u| u.handler.as_str()).collect();
    assert_eq!(names, ["vouched", "relayed"], "{uses:?}");
    // The one written in the source is shown where it is, and its entry is
    // the one the source gives.
    let sources = vec![(APP_FILE.to_owned(), APP.to_owned())];
    let scanned = trust_uses(&sources);
    assert_eq!(scanned.len(), 1, "{scanned:?}");
    assert_eq!(uses[0].entry(), scanned[0].entry());
    assert_eq!(
        (uses[0].file.as_str(), uses[0].line),
        (APP_FILE, scanned[0].line)
    );
    // Without its entry, the macro's `.trust` fails the check.
    let lock = lock_of(&uses[..1]);
    let findings = check_lock(&uses, Some(&lock));
    let errors = errors(&findings);
    assert_eq!(errors.len(), 1, "{findings:?}");
    let Finding::TrustUnlocked { entry, .. } = errors[0] else {
        return Err(format!("{errors:?}"));
    };
    assert!(entry.starts_with("relayed op0.target #0 "), "{entry}");
    assert!(entry.ends_with(" relayed by a lead"), "{entry}");
    Ok(())
}

#[test]
fn base_check_reads_the_lock_end_to_end() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("aprumo-trust-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("app"))?;
    // The app at its module (`app`), as a crate whose handler `relayed` a
    // macro of another crate writes: the source has no `define_handler!`
    // for it (one inside a `macro_rules!` of the source is refused by the
    // check), the catalog has it and its `.trust`.
    let (before, rest) = APP
        .split_once("// A handler a macro writes")
        .ok_or("fixture: no macro")?;
    let (_, after) = rest
        .split_once("trusting!(relayed);")
        .ok_or("fixture: no macro use")?;
    std::fs::write(src.join("lib.rs"), "mod app;\n")?;
    std::fs::write(src.join("app").join("mod.rs"), format!("{before}{after}"))?;
    let lock = dir.join("trust.lock");
    let check = |with_lock: bool| {
        let mut args: Vec<String> = vec!["check".into(), "--src".into(), src.display().to_string()];
        if with_lock {
            args.push("--trust-lock".into());
            args.push(lock.display().to_string());
        }
        aprumo_cli::run(&args, app::DECLARATIONS, app::catalog())
    };
    let uses = app_uses();
    // Only the source's `.trust` locked: the macro's fails the check.
    std::fs::write(&lock, lock_of(&uses[..1]))?;
    let (code, _, err) = check(true);
    assert_eq!(code, std::process::ExitCode::FAILURE, "{err}");
    assert!(err.contains("relayed op0.target #0"), "{err}");
    // Both locked: ok.
    std::fs::write(&lock, lock_of(&uses))?;
    let (code, out, err) = check(true);
    assert_eq!(code, std::process::ExitCode::SUCCESS, "{err}");
    assert_eq!(out, "base check: ok\n");
    // No lock given, and the app trusts: fails.
    let (code, _, err) = check(false);
    assert_eq!(code, std::process::ExitCode::FAILURE, "{err}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A handler that trusts a recipient of `deliver` (plan 0.3, R3), after
/// an `op!`: the `deliver` has its own place, never an `op!`'s.
const DELIVER_SOURCE: &str = r#"
use aprumo::define_handler;

define_handler! { notify, on: note.mention, as: causer,
    uses: { n: self => read, to: n.links(Mention).to => reference },
    do: |_ev, n, to| {
        op!(note.stamp, n, NoteStampInput {})?;
        for person in to.iter() {
            deliver(person.trust("every mention is reviewed"), fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
"#;

#[test]
fn a_trusted_recipient_of_deliver_needs_its_entry() -> Result<(), String> {
    let uses = trust_uses(&sources(DELIVER_SOURCE));
    assert_eq!(uses.len(), 1, "{uses:?}");
    let found = &uses[0];
    assert_eq!(
        (found.call, found.argument.as_str()),
        (TrustCall::Deliver(0), "to")
    );
    assert_eq!(found.line, 9);
    assert_eq!(found.reason, "every mention is reviewed");
    assert!(
        found.entry().starts_with("notify deliver0.to #0 "),
        "{}",
        found.entry()
    );
    // Not locked: the check fails, and names the line to add.
    let findings = check_lock(&uses, Some("# reviewed\n"));
    let errors = errors(&findings);
    assert_eq!(errors.len(), 1, "{findings:?}");
    let Finding::TrustUnlocked { entry, .. } = errors[0] else {
        return Err(format!("{errors:?}"));
    };
    assert_eq!(entry, &found.entry());
    // An entry for an `op!` at the same index is another place.
    let as_op = found.entry().replace("deliver0.to", "op0.to");
    let findings = check_lock(&uses, Some(&format!("{as_op}\n")));
    assert!(
        crate::errors(&findings)
            .iter()
            .any(|f| matches!(f, Finding::TrustUnlocked { .. })),
        "{findings:?}"
    );
    // Locked: it passes.
    let findings = check_lock(&uses, Some(&lock_of(&uses)));
    assert!(crate::errors(&findings).is_empty(), "{findings:?}");
    Ok(())
}

#[path = "trust_deliver_app/mod.rs"]
mod deliver_app;

const DELIVER_APP: &str = include_str!("trust_deliver_app/mod.rs");
const DELIVER_APP_FILE: &str = "tests/trust_deliver_app/mod.rs";

/// From the catalog (what `base check` reads), a `.trust` on a
/// `deliver`'s recipient is that `deliver`'s, with the entry the source
/// gives.
#[test]
fn the_catalog_tells_a_deliver_from_an_op() -> Result<(), String> {
    let sources = vec![(DELIVER_APP_FILE.to_owned(), DELIVER_APP.to_owned())];
    let scanned = trust_uses(&sources);
    let uses = from_handlers(deliver_app::DECLARATIONS.handlers, &scanned);
    assert_eq!(uses.len(), 1, "{uses:?}");
    assert_eq!(uses[0].call, TrustCall::Deliver(0), "{uses:?}");
    assert!(
        uses[0].entry().starts_with("notify deliver0.to #0 "),
        "{}",
        uses[0].entry()
    );
    assert_eq!(scanned.len(), 1, "{scanned:?}");
    assert_eq!(uses[0].entry(), scanned[0].entry());
    assert_eq!(uses[0].line, scanned[0].line);
    Ok(())
}

/// A path call named `deliver` (`helpers::deliver(...)`) is not a
/// `deliver` for the macro, so not for the lock either: the numbering is
/// the same rule (nothing after `.` or `:`).
const PATH_DELIVER_SOURCE: &str = r#"
use aprumo::define_handler;

define_handler! { notify, on: note.mention, as: causer,
    uses: { n: self => read, to: n.links(Mention).to => reference },
    do: |_ev, _n, to| {
        helpers::deliver(1);
        for person in to.iter() {
            deliver(person.trust("every mention is reviewed"), fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
"#;

#[test]
fn a_path_named_deliver_is_not_counted() {
    let uses = trust_uses(&sources(PATH_DELIVER_SOURCE));
    assert_eq!(uses.len(), 1, "{uses:?}");
    assert!(
        uses[0].entry().starts_with("notify deliver0.to #0 "),
        "{}",
        uses[0].entry()
    );
}
