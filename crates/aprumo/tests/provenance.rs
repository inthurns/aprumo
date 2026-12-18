//! Authors of a value (plan 0.3, D11, RV-6, RV-30): the union never
//! forgets anyone, past `MAX_AUTHORS` it is `"many"` for good, the stored
//! form reads back, and what a read shows is a count, never who.

use std::collections::BTreeSet;

use aprumo::event::Origin;
use aprumo::principal::{Principal, PrincipalKind};
use aprumo::provenance::{Authors, Given, Input, MAX_AUTHORS, Provenance, Source};
use proptest::prelude::*;

fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

fn authors() -> impl Strategy<Value = Authors> {
    prop_oneof![
        proptest::collection::btree_set(0u128..40, 0..=MAX_AUTHORS)
            .prop_map(|ids| Authors::Listed(ids.into_iter().map(person).collect())),
        Just(Authors::Many),
    ]
}

proptest! {
    /// The union holds every author of both sides, or is `Many` exactly
    /// when there are more than `MAX_AUTHORS` of them or either side was.
    #[test]
    fn the_union_never_drops_an_author(a in authors(), b in authors()) {
        let mut union = a.clone();
        union.extend(&b);
        match (&a, &b) {
            (Authors::Listed(x), Authors::Listed(y)) => {
                let all: BTreeSet<Principal> = x.union(y).copied().collect();
                if all.len() > MAX_AUTHORS {
                    prop_assert_eq!(union, Authors::Many);
                } else {
                    prop_assert_eq!(union, Authors::Listed(all));
                }
            }
            _ => prop_assert_eq!(union, Authors::Many),
        }
    }

    /// The stored form reads back as it was; the shown form has a count.
    #[test]
    fn the_stored_form_reads_back(a in authors(), by in 0u128..40) {
        let entry = Provenance { origin: Origin::System, authors: a.clone(), by: Some(person(by)) };
        prop_assert_eq!(Provenance::from_json(&entry.to_json()), Some(entry.clone()));
        let shown = entry.public_json().to_string();
        prop_assert!(!shown.contains(&aprumo::wire::uuid_text(by)));
        prop_assert_eq!(&entry.public_json()["authors"], &serde_json::json!(a.count_text()));
    }
}

#[test]
fn many_stays_many() {
    let mut many = Authors::Many;
    many.insert(person(1));
    assert_eq!(many, Authors::Many);
    assert_eq!(many.count_text(), "many");
}

#[test]
fn a_stored_entry_that_does_not_read_is_refused() {
    for bad in [
        serde_json::json!({ "origin": "direct" }),
        serde_json::json!({ "origin": "elsewhere", "authors": "many" }),
        serde_json::json!({ "origin": "direct", "authors": ["person:not-a-uuid"] }),
        serde_json::json!({ "origin": "direct", "authors": "some" }),
    ] {
        assert_eq!(Provenance::from_json(&bad), None, "{bad}");
    }
}

#[test]
fn a_plain_value_is_derived() {
    assert_eq!(Given::<String>::given("literal").1, Source::derived());
    assert_eq!(Given::<bool>::given(true).1, Source::derived());
    assert_eq!(
        Given::<String>::given(format!("{}", 1)).1,
        Source::derived()
    );
}

#[test]
fn the_base_writes_as_a_different_author_for_each_owner() {
    use aprumo::provenance::system_author;
    let lead = system_author("lead");
    let clerk = system_author("clerk");
    assert_eq!(lead.kind, PrincipalKind::System);
    assert_ne!(lead, clerk);
    assert_eq!(lead, system_author("lead"));
    // Never the base's own principal (id 0), which no handler writes as.
    assert_ne!(lead.id, 0);
}

#[test]
fn input_shows_and_compares_as_its_value() {
    let given = Input::__aprumo_given("greeting", String::from("hi"));
    assert_eq!(format!("{given}"), "hi");
    assert_eq!(given, String::from("hi"));
}
