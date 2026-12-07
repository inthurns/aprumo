//! What the declaration macros accept and refuse at compile time. Each
//! refusal's message is in a `.stderr` snapshot next to its case.

#[test]
fn declarations() {
    let cases = trybuild::TestCases::new();
    cases.pass("tests/macros/pass/*.rs");
    cases.compile_fail("tests/macros/fail/*.rs");
}
