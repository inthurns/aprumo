//! What the declaration macros accept and refuse at compile time. Each
//! refusal's message is in a `.stderr` snapshot next to its case.

#[test]
fn declarations() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/macros/pass/*.rs");
    // The recipes that compile today run here, in the same trybuild run:
    // two runs at once (nextest runs tests in parallel) share trybuild's
    // project and overwrite each other's binaries.
    cases.pass("tests/macros/recipes/approval_escalation.rs");
    cases.pass("tests/macros/recipes/escalate_sla.rs");
    cases.pass("tests/macros/recipes/notify_mention.rs");
    cases.compile_fail("tests/macros/fail/*.rs");
}

// The recipes of the design (§5 and §14) that concern handlers (plan 0.3,
// RV-14). `approval_escalation`, `escalate_sla` and `notify_mention` run in `declarations`
// (each stays here, ignored, to be run alone); those that need a
// later release are ignored, with the release (run them one at a time).

#[test]
#[ignore = "runs in `declarations` since 0.3 milestone R2 (two trybuild runs at once collide)"]
fn recipe_escalate_sla() {
    trybuild::TestCases::new().pass("tests/macros/recipes/escalate_sla.rs");
}

#[test]
#[ignore = "runs in `declarations` since 0.3 milestone R3 (two trybuild runs at once collide)"]
fn recipe_notify_mention() {
    trybuild::TestCases::new().pass("tests/macros/recipes/notify_mention.rs");
}

#[test]
#[ignore = "needs `call` (0.8)"]
fn recipe_send_sefaz() {
    trybuild::TestCases::new().pass("tests/macros/recipes/send_sefaz.rs");
}

#[test]
#[ignore = "needs `call` (0.8) and numbering (`n.void`): pendência in docs/plan-0.3-reacoes.md, no release plans it yet"]
fn recipe_abandon_invoice() {
    trybuild::TestCases::new().pass("tests/macros/recipes/abandon_invoice.rs");
}
