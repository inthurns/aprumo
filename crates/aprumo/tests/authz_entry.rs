//! Attack tests for the door a request came through (`authz::Entry`, plan
//! 0.4, C2a2; D-0195, D-0196, D-0210): the base set each entry picks, the
//! `context.via` and `context.confirmed_by` it writes, and the requests it
//! refuses as malformed.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::authz::{
    Authorizer, CONFIRMED_BY, Caller, Decision, Entry, Grounds, Request, Target, VIA, Value,
};
use aprumo::catalog::{
    Agents, Attr, AttrType, Catalog, CatalogError, GroupDecl, OperationDecl, RoleDecl, TypeDecl,
};
use aprumo::id::RootId;
use aprumo::principal::{Principal, PrincipalKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const ROOT: RootId = RootId::from_raw(0xa);
const SHARE: &str = "doc.share";
const PURGE: &str = "doc.purge";
const EDIT: &str = "doc.edit";

fn op(name: &'static str, agents: Agents) -> OperationDecl {
    OperationDecl {
        name,
        on: "Doc",
        callers: vec![PrincipalKind::Person],
        agents,
        sensitive: false,
        context: Vec::new(),
    }
}

/// Three Operations of one group, one per `agents:`.
fn catalog() -> Catalog {
    Catalog {
        types: vec![TypeDecl {
            name: "Doc",
            access: vec![],
        }],
        links: vec![],
        operations: vec![
            op(SHARE, Agents::Confirm),
            op(PURGE, Agents::Never),
            op(EDIT, Agents::Allow),
        ],
        groups: vec![GroupDecl {
            name: "docs",
            operations: vec![SHARE, PURGE, EDIT],
        }],
        roles: vec![RoleDecl {
            name: "editor",
            groups: vec!["docs"],
        }],
        owned_views: vec![],
        aggregate_views: vec![],
    }
}

fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

fn caller(kind: PrincipalKind) -> Caller {
    Caller {
        principal: Principal { kind, id: 1 },
        root: ROOT,
        roles: vec!["editor".to_owned()],
        delegated: None,
    }
}

fn request(kind: PrincipalKind, operation: &str) -> Request {
    Request {
        caller: caller(kind),
        operation: operation.to_owned(),
        target: Target {
            type_name: "Doc".to_owned(),
            id: 100,
            root: ROOT,
            attrs: BTreeMap::new(),
            contacts: BTreeSet::new(),
            grants: Vec::new(),
        },
        context: BTreeMap::new(),
    }
}

/// Every entry, the person confirming being `person(2)`.
fn entries() -> [Entry; 4] {
    [
        Entry::Direct,
        Entry::Handler,
        Entry::Proposal,
        Entry::Confirmed(person(2)),
    ]
}

fn by_agents(decision: &Decision) -> bool {
    matches!(decision, Decision::Deny(grounds) if grounds.contains(&Grounds::Base("base:agents".to_owned())))
}

/// U-I6: an agent on `agents: confirm` is denied by `base:agents` in
/// `Direct` and `Handler` and allowed in `Proposal` and `Confirmed`; on
/// `agents: never`, denied in all four; a person, the same in all four.
#[test]
fn each_entry_picks_its_base_set() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let none = authz.root_policies(ROOT, "")?;
    for entry in entries() {
        let agent = authz.authorize_entry(&request(PrincipalKind::Agent, SHARE), &none, entry);
        let opened = matches!(entry, Entry::Proposal | Entry::Confirmed(_));
        match opened {
            true => assert!(matches!(agent, Decision::Allow(_)), "{entry:?}: {agent:?}"),
            false => assert!(by_agents(&agent), "{entry:?}: {agent:?}"),
        }
        let never = authz.authorize_entry(&request(PrincipalKind::Agent, PURGE), &none, entry);
        assert!(by_agents(&never), "{entry:?}: {never:?}");
        let allow = authz.authorize_entry(&request(PrincipalKind::Agent, EDIT), &none, entry);
        assert!(matches!(allow, Decision::Allow(_)), "{entry:?}: {allow:?}");
        for operation in [SHARE, PURGE, EDIT] {
            let decision =
                authz.authorize_entry(&request(PrincipalKind::Person, operation), &none, entry);
            assert!(
                matches!(decision, Decision::Allow(_)),
                "{entry:?} {operation}: {decision:?}"
            );
        }
    }
    // `authorize` is `Direct`.
    let plain = authz.authorize(&request(PrincipalKind::Agent, SHARE), &none);
    assert!(by_agents(&plain), "{plain:?}");
    Ok(())
}

/// The two base texts: `base:agents` of `execute` lists `never` and
/// `confirm`, that of the confirmation only `never`.
#[test]
fn the_base_has_two_texts() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let agents_line = |text: &str| {
        text.split("\n\n")
            .find(|p| p.contains("@id(\"base:agents\")"))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    let execute = agents_line(authz.base_text_entry(Entry::Direct));
    let confirmation = agents_line(authz.base_text_entry(Entry::Proposal));
    assert!(execute.contains(SHARE) && execute.contains(PURGE) && !execute.contains(EDIT));
    assert!(
        !confirmation.contains(SHARE)
            && confirmation.contains(PURGE)
            && !confirmation.contains(EDIT)
    );
    assert_eq!(authz.base_text(), authz.base_text_entry(Entry::Direct));
    assert_eq!(
        authz.base_text_entry(Entry::Handler),
        authz.base_text_entry(Entry::Direct)
    );
    assert_eq!(
        authz.base_text_entry(Entry::Confirmed(person(2))),
        authz.base_text_entry(Entry::Proposal)
    );
    Ok(())
}

/// S-B1: a root `forbid` on `context.via == "direct"` holds for the
/// proposal and for the confirmed call (both are `direct`), by the same
/// root policy.
#[test]
fn a_root_forbid_on_direct_holds_for_a_confirmed_call() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let policies = authz.root_policies(
        ROOT,
        r#"forbid (principal, action == Aprumo::Action::"doc.share", resource) when { context.via == "direct" };"#,
    )?;
    for entry in [Entry::Proposal, Entry::Confirmed(person(2))] {
        for kind in [PrincipalKind::Agent, PrincipalKind::Person] {
            let decision = authz.authorize_entry(&request(kind, SHARE), &policies, entry);
            assert_eq!(
                decision,
                Decision::Deny(vec![Grounds::RootPolicy(0)]),
                "{entry:?} {kind:?}"
            );
        }
    }
    // Control: a handler run is not `direct`.
    let handler = authz.authorize_entry(
        &request(PrincipalKind::Person, SHARE),
        &policies,
        Entry::Handler,
    );
    assert!(matches!(handler, Decision::Allow(_)), "{handler:?}");
    Ok(())
}

/// Only `context has confirmed_by` tells a confirmed call, and it names the
/// person confirming.
#[test]
fn only_a_confirmed_call_has_confirmed_by() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let policies = authz.root_policies(
        ROOT,
        r#"forbid (principal, action == Aprumo::Action::"doc.share", resource) when { context has confirmed_by && context.confirmed_by == Aprumo::Person::"0000000000000000000000000000000a/00000000000000000000000000000002" };"#,
    )?;
    let confirmed = authz.authorize_entry(
        &request(PrincipalKind::Agent, SHARE),
        &policies,
        Entry::Confirmed(person(2)),
    );
    assert_eq!(confirmed, Decision::Deny(vec![Grounds::RootPolicy(0)]));
    let other = authz.authorize_entry(
        &request(PrincipalKind::Agent, SHARE),
        &policies,
        Entry::Confirmed(person(3)),
    );
    assert!(matches!(other, Decision::Allow(_)), "{other:?}");
    for entry in [Entry::Direct, Entry::Handler, Entry::Proposal] {
        let decision =
            authz.authorize_entry(&request(PrincipalKind::Person, SHARE), &policies, entry);
        assert!(
            matches!(decision, Decision::Allow(_)),
            "{entry:?}: {decision:?}"
        );
    }
    Ok(())
}

/// `Confirmed` by anyone but a person is a malformed request.
#[test]
fn only_a_person_confirms() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let none = authz.root_policies(ROOT, "")?;
    for kind in [
        PrincipalKind::Agent,
        PrincipalKind::Integration,
        PrincipalKind::Contact,
        PrincipalKind::System,
        PrincipalKind::External,
    ] {
        let entry = Entry::Confirmed(Principal { kind, id: 2 });
        let request = request(PrincipalKind::Person, EDIT);
        assert_eq!(
            authz.authorize_entry(&request, &none, entry),
            Decision::Deny(vec![]),
            "{kind:?}"
        );
        assert!(authz.forbidden_entry(&request, &none, entry), "{kind:?}");
        let agent = self::request(PrincipalKind::Agent, EDIT);
        assert!(
            authz.forbidden_for_agent_entry(&agent, &none, entry),
            "{kind:?}"
        );
        assert!(
            authz
                .forbid_checks_entry(&caller(PrincipalKind::Person), EDIT, &none, entry)
                .is_none(),
            "{kind:?}"
        );
    }
    Ok(())
}

/// U-N1: a request's own context never says how it came: with `via` or
/// `confirmed_by` it is malformed, in every entry and in every check.
#[test]
fn a_context_with_via_or_confirmed_by_is_malformed() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let none = authz.root_policies(ROOT, "")?;
    let forged = [
        (VIA, Value::Text("direct".to_owned())),
        (VIA, Value::Text("handler".to_owned())),
        (CONFIRMED_BY, Value::Principal(person(2))),
    ];
    for (name, value) in forged {
        let mut person_request = request(PrincipalKind::Person, EDIT);
        person_request
            .context
            .insert(name.to_owned(), value.clone());
        let mut agent_request = request(PrincipalKind::Agent, EDIT);
        agent_request.context.insert(name.to_owned(), value.clone());
        assert_eq!(
            authz.authorize(&person_request, &none),
            Decision::Deny(vec![]),
            "{name}"
        );
        assert!(authz.forbidden(&person_request, &none), "{name}");
        assert!(authz.forbidden_for_agent(&agent_request, &none), "{name}");
        for entry in entries() {
            assert_eq!(
                authz.authorize_entry(&person_request, &none, entry),
                Decision::Deny(vec![]),
                "{name} {entry:?}"
            );
            assert!(
                authz.forbidden_entry(&person_request, &none, entry),
                "{name} {entry:?}"
            );
            assert!(
                authz.forbidden_for_agent_entry(&agent_request, &none, entry),
                "{name} {entry:?}"
            );
        }
    }
    // Control: the same requests without it.
    let clean = request(PrincipalKind::Person, EDIT);
    assert!(matches!(authz.authorize(&clean, &none), Decision::Allow(_)));
    assert!(!authz.forbidden(&clean, &none));
    Ok(())
}

/// The forbids alone follow the entry too: an agent on `agents: confirm`
/// is forbidden in `Direct` and `Handler`, not in `Proposal` and
/// `Confirmed`.
#[test]
fn the_forbids_alone_follow_the_entry() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    let none = authz.root_policies(ROOT, "")?;
    let agent = request(PrincipalKind::Agent, SHARE);
    for entry in entries() {
        let opened = matches!(entry, Entry::Proposal | Entry::Confirmed(_));
        assert_eq!(
            authz.forbidden_entry(&agent, &none, entry),
            !opened,
            "{entry:?}"
        );
        assert_eq!(
            authz.forbidden_for_agent_entry(&agent, &none, entry),
            !opened,
            "{entry:?}"
        );
        let mut checks = authz
            .forbid_checks_entry(&caller(PrincipalKind::Agent), SHARE, &none, entry)
            .ok_or("forbid checks")?;
        assert_eq!(checks.forbidden(&agent.target), !opened, "{entry:?}");
    }
    assert!(authz.forbidden(&agent, &none));
    assert!(authz.forbidden_for_agent(&agent, &none));
    Ok(())
}

/// A hand-written declaration cannot take `confirmed_by` either.
#[test]
fn no_operation_declares_the_bases_confirmed_by() {
    let mut catalog = catalog();
    if let Some(share) = catalog.operations.iter_mut().find(|o| o.name == SHARE) {
        share.context.push(Attr {
            name: CONFIRMED_BY,
            ty: AttrType::Text,
        });
    }
    let refused = Authorizer::new(catalog);
    assert!(
        matches!(&refused, Err(CatalogError::Reserved { name }) if name.contains(CONFIRMED_BY)),
        "{:?}",
        refused.err()
    );
}

/// The schema of every action has `confirmed_by?`, and says what it means.
#[test]
fn the_schema_has_confirmed_by() -> TestResult {
    let authz = Authorizer::new(catalog())?;
    assert!(
        authz
            .schema_text()
            .contains("context: { via: String, confirmed_by?: Person }"),
        "{}",
        authz.schema_text()
    );
    assert!(
        authz
            .schema_text()
            .contains("only `context has confirmed_by` says a person confirmed it")
    );
    Ok(())
}
