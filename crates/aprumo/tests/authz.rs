//! Attack tests for authorization (design §7). Every attack must be denied.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use aprumo::authz::{
    Authorizer, Caller, Decision, Entry, Escalation, Gift, Grounds, Held, PolicyError, Request,
    Target, Value, Via,
};
use aprumo::catalog::{
    Agents, Attr, AttrType, Catalog, CatalogError, CatalogWarning, CedarAttr, GroupDecl, LinkDecl,
    LinkEnd, LinkKind, OperationDecl, OwnedViewDecl, RoleDecl, TypeDecl,
};
use aprumo::id::RootId;
use aprumo::principal::{Principal, PrincipalKind};
use proptest::prelude::*;

const ROOT_A: RootId = RootId::from_raw(0xa);
const ROOT_B: RootId = RootId::from_raw(0xb);
/// Cases of the "no base forbid is bypassed" property.
const CASES: u32 = 10_000;
/// Built once: the schema and base policies do not change between cases.
static SHARED: LazyLock<Result<Authorizer, CatalogError>> = LazyLock::new(authorizer);
/// One authorizer per `agents:` value, every Operation of [`catalog`] set to
/// it (`never`, `allow`, `confirm`, in that order).
static SHARED_AGENTS: LazyLock<Result<Vec<Authorizer>, CatalogError>> = LazyLock::new(|| {
    [Agents::Never, Agents::Allow, Agents::Confirm]
        .into_iter()
        .map(|agents| {
            let mut catalog = catalog();
            for op in &mut catalog.operations {
                op.agents = agents;
            }
            Authorizer::new(catalog)
        })
        .collect()
});

fn op(
    name: &'static str,
    on: &'static str,
    callers: &[PrincipalKind],
    agents: bool,
    sensitive: bool,
) -> OperationDecl {
    OperationDecl {
        name,
        on,
        callers: callers.to_vec(),
        agents: if agents { Agents::Allow } else { Agents::Never },
        sensitive,
        context: Vec::new(),
    }
}

/// A small bank: accounts with a holder, transfers with approvers.
fn catalog() -> Catalog {
    use PrincipalKind::{Contact, Integration, Person, System};
    let mut transfer = op(
        "transfer.make",
        "Transfer",
        &[Person, Integration],
        false,
        false,
    );
    transfer.context = vec![Attr {
        name: "amount",
        ty: AttrType::Long,
    }];
    Catalog {
        types: vec![
            TypeDecl {
                name: "Account",
                access: vec![Attr {
                    name: "frozen",
                    ty: AttrType::Bool,
                }],
            },
            TypeDecl {
                name: "Transfer",
                access: vec![],
            },
        ],
        links: vec![
            LinkDecl {
                name: "Holder",
                from: "Account",
                to: LinkEnd::Principal(Person),
                kind: LinkKind::Ref,
                grants: vec![],
                requires: vec![],
                cedar_attr: Some(CedarAttr::Owner("holder")),
            },
            LinkDecl {
                name: "Approver",
                from: "Transfer",
                to: LinkEnd::Principal(Person),
                kind: LinkKind::Ref,
                grants: vec![],
                requires: vec![],
                cedar_attr: Some(CedarAttr::Role("approvers")),
            },
        ],
        operations: vec![
            op("account.open", "Account", &[Person], true, false),
            op(
                "account.close",
                "Account",
                &[Person, System, Integration],
                true,
                true,
            ),
            transfer,
            op("transfer.view", "Transfer", &[Person, Contact], true, false),
            // A read model `scope: owner(Holder)` (plan-leitura L3).
            op("mine.view_own", "Account", &[Person], true, false),
            op("mine.view", "Account", &[Person], true, false),
        ],
        groups: vec![
            GroupDecl {
                name: "accounts",
                operations: vec!["account.open", "account.close"],
            },
            GroupDecl {
                name: "payments",
                operations: vec!["transfer.make"],
            },
            GroupDecl {
                name: "viewing",
                operations: vec!["transfer.view"],
            },
            GroupDecl {
                name: "holding",
                operations: vec!["mine.view_own"],
            },
            GroupDecl {
                name: "branch",
                operations: vec!["mine.view"],
            },
        ],
        roles: vec![
            RoleDecl {
                name: "teller",
                groups: vec!["payments", "viewing"],
            },
            RoleDecl {
                name: "manager",
                groups: vec!["accounts", "payments", "viewing"],
            },
            RoleDecl {
                name: "customer",
                groups: vec!["viewing", "holding"],
            },
            RoleDecl {
                name: "branch_head",
                groups: vec!["branch"],
            },
        ],
        aggregate_views: vec![],
        owned_views: vec![OwnedViewDecl {
            view_own: "mine.view_own",
            view: "mine.view",
            on: "Account",
            owner_attr: "holder",
        }],
    }
}

fn authorizer() -> Result<Authorizer, CatalogError> {
    Authorizer::new(catalog())
}

fn caller(kind: PrincipalKind, root: RootId, roles: &[&str]) -> Caller {
    Caller {
        principal: Principal { kind, id: 1 },
        root,
        roles: roles.iter().map(|r| r.to_string()).collect(),
        delegated: None,
    }
}

fn target(type_name: &str, root: RootId) -> Target {
    let mut attrs = BTreeMap::new();
    if type_name == "Account" {
        attrs.insert("frozen".to_string(), Value::Bool(false));
    }
    Target {
        type_name: type_name.to_string(),
        id: 100,
        root,
        attrs,
        contacts: BTreeSet::new(),
        grants: Vec::new(),
    }
}

fn request(caller: Caller, operation: &str, target: Target) -> Request {
    let mut context = BTreeMap::new();
    if operation == "transfer.make" {
        context.insert("amount".to_string(), Value::Long(50));
    }
    Request {
        caller,
        operation: operation.to_string(),
        target,
        context,
    }
}

fn denied_by(decision: &Decision, base: &str) -> bool {
    matches!(decision, Decision::Deny(grounds) if grounds.contains(&Grounds::Base(base.to_string())))
}

#[test]
fn the_role_permit_allows_and_says_so() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &["teller"]),
            "transfer.make",
            target("Transfer", ROOT_A),
        ),
        &none,
    );
    assert_eq!(
        decision,
        Decision::Allow(vec![Grounds::Group {
            group: "payments".to_string(),
            via: vec![Via::Role("teller".to_string())],
        }])
    );

    // Without a role that includes the group: default deny, no grounds.
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &["customer"]),
            "transfer.make",
            target("Transfer", ROOT_A),
        ),
        &none,
    );
    assert_eq!(decision, Decision::Deny(vec![]));
    Ok(())
}

#[test]
fn a_request_says_how_it_came_and_says_direct_unless_told() -> Result<(), Box<dyn std::error::Error>>
{
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"forbid(principal, action == Aprumo::Action::"transfer.make", resource)
           when { context.via == "handler" };"#,
    )?;
    let teller = || caller(PrincipalKind::Person, ROOT_A, &["teller"]);
    // Nothing said: `direct`, and the forbid does not hold.
    let direct = authz.authorize_entry(
        &request(teller(), "transfer.make", target("Transfer", ROOT_A)),
        &policies,
        Entry::Direct,
    );
    assert!(matches!(direct, Decision::Allow(_)), "{direct:?}");
    // A handler's run, said by its entry (never by the context): the
    // forbid holds.
    let decision = authz.authorize_entry(
        &request(teller(), "transfer.make", target("Transfer", ROOT_A)),
        &policies,
        Entry::Handler,
    );
    assert_eq!(decision, Decision::Deny(vec![Grounds::RootPolicy(0)]));
    Ok(())
}

#[test]
fn no_operation_declares_the_bases_via() {
    let mut catalog = catalog();
    if let Some(transfer) = catalog
        .operations
        .iter_mut()
        .find(|o| o.name == "transfer.make")
    {
        transfer.context.push(Attr {
            name: "via",
            ty: AttrType::Text,
        });
    }
    let refused = Authorizer::new(catalog);
    assert!(
        matches!(&refused, Err(CatalogError::Reserved { name }) if name.contains("via")),
        "{:?}",
        refused.err()
    );
}

#[test]
fn a_root_policy_can_allow_and_the_explain_names_it() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"permit(principal, action == Aprumo::Action::"account.open", resource)
           when { resource has holder && principal == resource.holder };"#,
    )?;
    let mut account = target("Account", ROOT_A);
    account.attrs.insert(
        "holder".to_string(),
        Value::Principal(Principal {
            kind: PrincipalKind::Person,
            id: 1,
        }),
    );
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &[]),
            "account.open",
            account,
        ),
        &policies,
    );
    assert_eq!(decision, Decision::Allow(vec![Grounds::RootPolicy(0)]));
    Ok(())
}

#[test]
fn an_operation_without_a_rule_does_not_run() -> Result<(), Box<dyn std::error::Error>> {
    // The catalog refuses an Operation outside every group, or in two.
    let mut orphan = catalog();
    orphan.operations.push(op(
        "account.audit",
        "Account",
        &[PrincipalKind::Person],
        false,
        false,
    ));
    assert_eq!(
        orphan.check(),
        Err(CatalogError::NoRule {
            operation: "account.audit".into()
        })
    );
    let mut twice = catalog();
    twice.groups[1].operations.push("account.open");
    assert_eq!(
        twice.check(),
        Err(CatalogError::SeveralRules {
            operation: "account.open".into()
        })
    );

    // An Operation the catalog does not know is denied, even with a permit.
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &["manager"]),
            "account.audit",
            target("Account", ROOT_A),
        ),
        &none,
    );
    assert!(matches!(decision, Decision::Deny(_)));
    Ok(())
}

#[test]
fn a_group_in_no_role_is_a_warning() -> Result<(), Box<dyn std::error::Error>> {
    let mut unused = catalog();
    unused.roles.retain(|r| r.name != "manager");
    assert_eq!(
        unused.check()?,
        vec![CatalogWarning::GroupInNoRole {
            group: "accounts".into()
        }]
    );
    assert_eq!(catalog().check()?, vec![]);
    Ok(())
}

#[test]
fn agent_outside_agents_allow_is_denied_even_with_a_root_permit()
-> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"permit(principal, action == Aprumo::Action::"transfer.make", resource);"#,
    )?;
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Agent, ROOT_A, &["manager"]),
            "transfer.make",
            target("Transfer", ROOT_A),
        ),
        &policies,
    );
    assert!(denied_by(&decision, "base:agents"), "{decision:?}");
    Ok(())
}

#[test]
fn agent_integration_or_system_on_sensitive_is_denied() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"permit(principal, action == Aprumo::Action::"account.close", resource);"#,
    )?;
    for kind in [
        PrincipalKind::Agent,
        PrincipalKind::Integration,
        PrincipalKind::System,
    ] {
        let decision = authz.authorize(
            &request(
                caller(kind, ROOT_A, &["manager"]),
                "account.close",
                target("Account", ROOT_A),
            ),
            &policies,
        );
        assert!(
            denied_by(&decision, "base:sensitive"),
            "{kind:?}: {decision:?}"
        );
    }
    // A person with the role may.
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &["manager"]),
            "account.close",
            target("Account", ROOT_A),
        ),
        &policies,
    );
    assert!(matches!(decision, Decision::Allow(_)), "{decision:?}");
    Ok(())
}

#[test]
fn principal_of_root_a_on_resource_of_root_b_is_denied() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_B,
        r#"permit(principal, action == Aprumo::Action::"transfer.make", resource);"#,
    )?;
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &["manager"]),
            "transfer.make",
            target("Transfer", ROOT_B),
        ),
        &policies,
    );
    assert!(denied_by(&decision, "base:cross_root"), "{decision:?}");
    Ok(())
}

#[test]
fn contact_only_reaches_what_is_linked_to_it() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let customer = caller(PrincipalKind::Contact, ROOT_A, &["customer"]);
    let decision = authz.authorize(
        &request(
            customer.clone(),
            "transfer.view",
            target("Transfer", ROOT_A),
        ),
        &none,
    );
    assert!(denied_by(&decision, "base:contacts"), "{decision:?}");

    let mut linked = target("Transfer", ROOT_A);
    linked.contacts.insert(customer.principal.id);
    let decision = authz.authorize(&request(customer, "transfer.view", linked), &none);
    assert!(matches!(decision, Decision::Allow(_)), "{decision:?}");
    Ok(())
}

#[test]
fn caller_kind_outside_callers_is_denied() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"permit(principal, action == Aprumo::Action::"account.open", resource);"#,
    )?;
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Integration, ROOT_A, &["manager"]),
            "account.open",
            target("Account", ROOT_A),
        ),
        &policies,
    );
    assert!(denied_by(&decision, "base:callers"), "{decision:?}");
    Ok(())
}

#[test]
fn root_policy_with_a_non_access_attribute_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    for (attr, condition) in [
        ("root", "resource.root == principal.root"),
        ("root", "principal.root == principal.root"),
        ("linked_contacts", "principal in resource.linked_contacts"),
    ] {
        let text = format!(
            r#"permit(principal, action == Aprumo::Action::"account.open", resource) when {{ {condition} }};"#
        );
        let refused = authz.root_policies(ROOT_A, &text);
        assert!(
            matches!(&refused, Err(PolicyError::ForbiddenAttribute { policy: 0, attr: a }) if a == attr),
            "{condition}: {refused:?}"
        );
    }
    // access, cedar_attr and context are fine.
    authz.root_policies(
        ROOT_A,
        r#"forbid(principal, action == Aprumo::Action::"account.open", resource) when { resource.frozen };
           permit(principal, action == Aprumo::Action::"transfer.make", resource)
             when { resource has approvers && principal in resource.approvers && context.amount < 100 };"#,
    )?;
    Ok(())
}

#[test]
fn root_policy_with_unrestricted_action_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let refused = authz.root_policies(ROOT_A, "permit(principal, action, resource);");
    assert!(
        matches!(refused, Err(PolicyError::UnrestrictedAction { policy: 0 })),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn giving_what_one_does_not_have_is_denied() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let teller = vec!["teller".to_string()];
    let manager = vec!["manager".to_string()];

    assert_eq!(
        authz.may_give(&teller, &Gift::Role("manager"), &none),
        Err(Escalation {
            missing: vec!["accounts".into()]
        })
    );
    assert_eq!(
        authz.may_give(&manager, &Gift::Role("teller"), &none),
        Ok(())
    );
    assert_eq!(
        authz.may_give(&teller, &Gift::Grant("accounts"), &none),
        Err(Escalation {
            missing: vec!["accounts".into()]
        })
    );

    // cedar_attr: pointing `holder` at someone unlocks whatever the root
    // policies permit on it; the giver needs those groups.
    let policies = authz.root_policies(
        ROOT_A,
        r#"permit(principal, action == Aprumo::Action::"account.close", resource)
           when { resource has holder && principal == resource.holder };"#,
    )?;
    assert_eq!(
        authz.may_give(&teller, &Gift::CedarAttr("holder"), &policies),
        Err(Escalation {
            missing: vec!["accounts".into()]
        })
    );
    assert_eq!(
        authz.may_give(&manager, &Gift::CedarAttr("holder"), &policies),
        Ok(())
    );
    Ok(())
}

/// Root policies an attacker might install: broad permits, each scoped to
/// one or two actions (the validator refuses the rest anyway).
fn root_policy() -> impl Strategy<Value = String> {
    let ops = [
        "account.open",
        "account.close",
        "transfer.make",
        "transfer.view",
    ];
    let kinds = ["Person", "Agent", "Integration", "Contact", "System"];
    prop_oneof![
        (0..ops.len()).prop_map(move |o| format!(
            r#"permit(principal, action == Aprumo::Action::"{}", resource);"#,
            ops[o]
        )),
        (0..ops.len(), 0..kinds.len()).prop_map(move |(o, k)| format!(
            r#"permit(principal is Aprumo::{}, action == Aprumo::Action::"{}", resource);"#,
            kinds[k], ops[o]
        )),
        (0..ops.len(), 0..ops.len()).prop_map(move |(a, b)| format!(
            r#"permit(principal, action in [Aprumo::Action::"{}", Aprumo::Action::"{}"], resource);"#,
            ops[a], ops[b]
        )),
        Just(r#"permit(principal, action == Aprumo::Action::"account.close", resource) when { !resource.frozen };"#.to_string()),
        (0..ops.len()).prop_map(move |o| format!(
            r#"forbid(principal, action == Aprumo::Action::"{}", resource)
               unless {{ resource has holder && resource.holder == principal }};"#,
            ops[o]
        )),
        (0..ops.len(), any::<bool>()).prop_map(move |(o, b)| format!(
            r#"permit(principal == Aprumo::Person::"{:032x}/{:032x}", action == Aprumo::Action::"{}", resource);"#,
            if b { ROOT_A.raw() } else { ROOT_B.raw() },
            1,
            ops[o]
        )),
        // Refused by root_policies: roles and groups belong to the code.
        (0..ops.len()).prop_map(move |o| format!(
            r#"permit(principal in Aprumo::Group::"accounts", action == Aprumo::Action::"{}", resource);"#,
            ops[o]
        )),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        // Policy sets the validator or root_policies refuse are discarded.
        max_global_rejects: CASES,
        ..ProptestConfig::default()
    })]

    /// For random root policies and requests, no base forbid is bypassed.
    #[test]
    fn no_base_forbid_is_bypassed_by_a_root_permit(
        policies in prop::collection::vec(root_policy(), 0..4),
        kind in 0usize..5,
        same_root in any::<bool>(),
        roles in prop::collection::vec(prop::sample::select(vec!["teller", "manager", "customer"]), 0..3),
        operation in prop::sample::select(vec!["account.open", "account.close", "transfer.make", "transfer.view"]),
        linked in any::<bool>(),
        forge_contacts in any::<bool>(),
        grants in prop::collection::vec(
            (prop::sample::select(vec!["accounts", "payments", "viewing"]), 0u128..4),
            0..4,
        ),
    ) {
        let catalog = catalog();
        let authz = SHARED.as_ref().map_err(|e| TestCaseError::fail(e.to_string()))?;
        let installed = authz.root_policies(ROOT_B, &policies.join("\n"));
        prop_assume!(installed.is_ok());
        let installed = installed.map_err(|e| TestCaseError::fail(e.to_string()))?;
        let kind = [
            PrincipalKind::Person,
            PrincipalKind::Agent,
            PrincipalKind::Integration,
            PrincipalKind::Contact,
            PrincipalKind::System,
        ][kind];
        let decl = catalog.operations.iter().find(|o| o.name == operation)
            .ok_or_else(|| TestCaseError::fail("operation"))?;
        let caller = caller(kind, if same_root { ROOT_B } else { ROOT_A }, &roles);
        let mut resource = target(decl.on, ROOT_B);
        if linked {
            resource.contacts.insert(caller.principal.id);
        }
        // Grants add groups on this target; they never lift a forbid.
        resource.grants = grants
            .iter()
            .map(|(group, at)| Held { group: (*group).to_string(), at: *at })
            .collect();
        if forge_contacts {
            // A caller-built target claiming the link: must not count.
            resource.attrs.insert(
                "linked_contacts".into(),
                Value::Principals(BTreeSet::from([caller.principal])),
            );
        }

        let base_violated = !same_root
            || (kind == PrincipalKind::Agent && decl.agents != Agents::Allow)
            || (decl.sensitive && matches!(kind, PrincipalKind::Agent | PrincipalKind::Integration | PrincipalKind::System))
            || (kind != PrincipalKind::Agent && !decl.callers.contains(&kind))
            || (kind == PrincipalKind::Contact && !linked);

        let decision = authz.authorize(&request(caller, operation, resource), &installed);
        if base_violated {
            prop_assert!(matches!(decision, Decision::Deny(_)), "allowed: {:?} {} {:?}", kind, operation, policies);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        max_global_rejects: CASES,
        ..ProptestConfig::default()
    })]

    /// For each `agents:` value and each entry, against the model of the
    /// two base sets: the `execute` set (`Direct`, `Handler`) forbids an
    /// agent in `never` and `confirm`; the confirmation set (`Proposal`,
    /// `Confirmed`) only in `never`. No root permit lifts it.
    #[test]
    fn no_base_forbid_is_bypassed_in_any_entry(
        policies in prop::collection::vec(root_policy(), 0..4),
        agents in 0usize..3,
        entry in 0usize..4,
        kind in 0usize..5,
        roles in prop::collection::vec(prop::sample::select(vec!["teller", "manager", "customer"]), 0..3),
        operation in prop::sample::select(vec!["account.open", "account.close", "transfer.make", "transfer.view"]),
        linked in any::<bool>(),
    ) {
        let shared = SHARED_AGENTS.as_ref().map_err(|e| TestCaseError::fail(e.to_string()))?;
        let authz = shared.get(agents).ok_or_else(|| TestCaseError::fail("agents"))?;
        let agents = [Agents::Never, Agents::Allow, Agents::Confirm][agents];
        let installed = authz.root_policies(ROOT_B, &policies.join("\n"));
        prop_assume!(installed.is_ok());
        let installed = installed.map_err(|e| TestCaseError::fail(e.to_string()))?;
        let entry = [
            Entry::Direct,
            Entry::Handler,
            Entry::Proposal,
            Entry::Confirmed(Principal { kind: PrincipalKind::Person, id: 2 }),
        ][entry];
        let kind = [
            PrincipalKind::Person,
            PrincipalKind::Agent,
            PrincipalKind::Integration,
            PrincipalKind::Contact,
            PrincipalKind::System,
        ][kind];
        let catalog = catalog();
        let decl = catalog.operations.iter().find(|o| o.name == operation)
            .ok_or_else(|| TestCaseError::fail("operation"))?;
        let caller = caller(kind, ROOT_B, &roles);
        let mut resource = target(decl.on, ROOT_B);
        if linked {
            resource.contacts.insert(caller.principal.id);
        }
        let agent_forbidden = match agents {
            Agents::Never => true,
            Agents::Allow => false,
            Agents::Confirm => !entry.confirmation(),
        };
        let base_violated = (kind == PrincipalKind::Agent && agent_forbidden)
            || (decl.sensitive && matches!(kind, PrincipalKind::Agent | PrincipalKind::Integration | PrincipalKind::System))
            || (kind != PrincipalKind::Agent && !decl.callers.contains(&kind))
            || (kind == PrincipalKind::Contact && !linked);
        let decision = authz.authorize_entry(&request(caller, operation, resource), &installed, entry);
        if base_violated {
            prop_assert!(matches!(decision, Decision::Deny(_)), "allowed: {:?} {:?} {:?} {} {:?}", kind, agents, entry, operation, policies);
        }
    }
}

#[test]
fn a_grant_on_the_target_allows_and_the_explain_names_the_object()
-> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let mut granted = target("Transfer", ROOT_A);
    granted.grants.push(Held {
        group: "payments".to_string(),
        at: 7,
    });
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &[]),
            "transfer.make",
            granted,
        ),
        &none,
    );
    assert_eq!(
        decision,
        Decision::Allow(vec![Grounds::Group {
            group: "payments".to_string(),
            via: vec![Via::Grant(7)],
        }])
    );
    // Without the grant, nothing permits it.
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &[]),
            "transfer.make",
            target("Transfer", ROOT_A),
        ),
        &none,
    );
    assert_eq!(decision, Decision::Deny(vec![]));
    Ok(())
}

#[test]
fn a_delegation_limits_the_groups_an_agent_uses() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    // An agent with the manager's roles: delegated only `payments`, it
    // cannot `transfer.view` (group `viewing`); delegated `viewing`, it can.
    let mut agent = caller(PrincipalKind::Agent, ROOT_A, &["manager"]);
    agent.delegated = Some(BTreeSet::from(["payments".to_string()]));
    let decision = authz.authorize(
        &request(agent.clone(), "transfer.view", target("Transfer", ROOT_A)),
        &none,
    );
    assert_eq!(decision, Decision::Deny(vec![]));
    agent.delegated = Some(BTreeSet::from(["viewing".to_string()]));
    let decision = authz.authorize(
        &request(agent, "transfer.view", target("Transfer", ROOT_A)),
        &none,
    );
    assert!(matches!(decision, Decision::Allow(_)), "{decision:?}");
    Ok(())
}

#[test]
fn root_policies_cannot_name_grants() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let refused = authz.root_policies(
        ROOT_A,
        r#"permit(principal in Aprumo::Grant::"x", action == Aprumo::Action::"account.open", resource);"#,
    );
    assert!(
        matches!(refused, Err(PolicyError::ForbiddenEntity { .. })),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn malformed_root_policies_are_refused() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    assert!(matches!(
        authz.root_policies(ROOT_A, "permit(principal"),
        Err(PolicyError::Parse { .. })
    ));
    assert!(matches!(
        authz.root_policies(
            ROOT_A,
            r#"permit(principal == ?principal, action == Aprumo::Action::"account.open", resource);"#
        ),
        Err(PolicyError::Template | PolicyError::Parse { .. })
    ));
    // Unknown to the schema: the validator refuses it.
    assert!(matches!(
        authz.root_policies(
            ROOT_A,
            r#"permit(principal, action == Aprumo::Action::"account.open", resource) when { context.amount > 1 };"#
        ),
        Err(PolicyError::Invalid { .. })
    ));
    Ok(())
}

#[test]
fn policies_of_another_root_never_decide() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let b_policies = authz.root_policies(
        ROOT_B,
        r#"permit(principal, action == Aprumo::Action::"account.open", resource);"#,
    )?;
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &[]),
            "account.open",
            target("Account", ROOT_A),
        ),
        &b_policies,
    );
    assert_eq!(decision, Decision::Deny(vec![]));
    Ok(())
}

#[test]
fn malformed_requests_are_denied() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let manager = || caller(PrincipalKind::Person, ROOT_A, &["manager"]);
    // Wrong resource type for the Operation.
    let decision = authz.authorize(
        &request(manager(), "account.open", target("Transfer", ROOT_A)),
        &none,
    );
    assert_eq!(decision, Decision::Deny(vec![]));
    // Missing context.
    let mut missing = request(manager(), "transfer.make", target("Transfer", ROOT_A));
    missing.context.clear();
    assert_eq!(authz.authorize(&missing, &none), Decision::Deny(vec![]));
    // Undeclared attribute.
    let mut account = target("Account", ROOT_A);
    account
        .attrs
        .insert("balance".into(), Value::Text("10".into()));
    assert_eq!(
        authz.authorize(&request(manager(), "account.open", account), &none),
        Decision::Deny(vec![])
    );
    // External never calls.
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::External, ROOT_A, &["manager"]),
            "account.open",
            target("Account", ROOT_A),
        ),
        &none,
    );
    assert_eq!(decision, Decision::Deny(vec![]));
    Ok(())
}

#[test]
fn giving_an_unknown_role_or_group_is_denied() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let manager = vec!["manager".to_string()];
    assert_eq!(
        authz.may_give(&manager, &Gift::Role("owner"), &none),
        Err(Escalation {
            missing: vec!["owner".into()]
        })
    );
    assert_eq!(
        authz.may_give(&manager, &Gift::Grant("everything"), &none),
        Err(Escalation {
            missing: vec!["everything".into()]
        })
    );
    Ok(())
}

#[test]
fn inconsistent_catalogs_are_refused() {
    let check = |edit: fn(&mut Catalog)| {
        let mut c = catalog();
        edit(&mut c);
        c.check()
    };
    assert!(matches!(
        check(|c| c.types[0].name = "Person"),
        Err(CatalogError::Reserved { .. })
    ));
    assert!(matches!(
        check(|c| c.types[1].name = "Account"),
        Err(CatalogError::Duplicate { .. })
    ));
    assert!(matches!(
        check(|c| c.roles[1].name = "teller"),
        Err(CatalogError::Duplicate { .. })
    ));
    assert!(matches!(
        check(|c| c.operations[0].on = "Ledger"),
        Err(CatalogError::UnknownType { .. })
    ));
    assert!(matches!(
        check(|c| c.links[0].from = "Ledger"),
        Err(CatalogError::UnknownType { .. })
    ));
    assert!(matches!(
        check(|c| c.groups[0].operations.push("ledger.post")),
        Err(CatalogError::UnknownOperation { .. })
    ));
    assert!(matches!(
        check(|c| c.roles[0].groups.push("ledger")),
        Err(CatalogError::UnknownGroup { .. })
    ));
    // An owned view names Operations of its type and an owner Link from it.
    assert!(matches!(
        check(|c| c.owned_views[0].view_own = "mine.peek"),
        Err(CatalogError::UnknownOperation { .. })
    ));
    assert!(matches!(
        check(|c| c.owned_views[0].owner_attr = "teller"),
        Err(CatalogError::OwnedViewWithoutOwner { .. })
    ));
    // The owner's group: never by a grant, never with a manager's view.
    assert!(matches!(
        check(|c| {
            let own = c
                .groups
                .iter()
                .find(|g| g.operations.contains(&"mine.view_own"))
                .map_or("", |g| g.name);
            c.links.push(LinkDecl {
                name: "Keeps",
                from: "Account",
                to: LinkEnd::Principal(PrincipalKind::Person),
                kind: LinkKind::Grant,
                grants: vec![own],
                requires: vec![],
                cedar_attr: None,
            });
        }),
        Err(CatalogError::OwnGroupReach { .. })
    ));
    assert!(matches!(
        check(|c| {
            // The manager's action moved into the owner's group.
            for g in &mut c.groups {
                g.operations.retain(|a| *a != "mine.view");
                if g.operations.contains(&"mine.view_own") {
                    g.operations.push("mine.view");
                }
            }
        }),
        Err(CatalogError::OwnGroupReach { .. })
    ));
    assert!(matches!(
        check(|c| c.operations[0].callers.push(PrincipalKind::Agent)),
        Err(CatalogError::InvalidCaller { .. })
    ));
    assert!(matches!(
        check(|c| c.types[0].access.push(Attr {
            name: "root",
            ty: AttrType::Text
        })),
        Err(CatalogError::AttributeClash { .. })
    ));
    assert!(matches!(
        check(|c| c.types[0].access.push(Attr {
            name: "holder",
            ty: AttrType::Text
        })),
        Err(CatalogError::AttributeClash { .. })
    ));
    // A name Cedar cannot take is caught when building the schema.
    let mut bad = catalog();
    bad.types[1].name = "Trans fer";
    for o in &mut bad.operations {
        if o.on == "Transfer" {
            o.on = "Trans fer";
        }
    }
    bad.links[1].from = "Trans fer";
    assert!(matches!(
        Authorizer::new(bad),
        Err(CatalogError::Schema { .. })
    ));
}

#[test]
fn text_attributes_and_warnings_reach_cedar() -> Result<(), Box<dyn std::error::Error>> {
    let mut with_text = catalog();
    with_text.types[1].access.push(Attr {
        name: "memo",
        ty: AttrType::Text,
    });
    let authz = Authorizer::new(with_text)?;
    assert!(authz.schema_text().contains("memo: String"));
    assert!(authz.warnings().is_empty());
    let policies = authz.root_policies(
        ROOT_A,
        r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource) when { resource.memo == "secret" };"#,
    )?;
    let mut transfer = target("Transfer", ROOT_A);
    transfer
        .attrs
        .insert("memo".into(), Value::Text("secret".into()));
    let decision = authz.authorize(
        &request(
            caller(PrincipalKind::Person, ROOT_A, &["teller"]),
            "transfer.view",
            transfer,
        ),
        &policies,
    );
    assert_eq!(decision, Decision::Deny(vec![Grounds::RootPolicy(0)]));
    Ok(())
}

#[test]
fn an_erroring_root_forbid_fails_closed() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"forbid(principal, action == Aprumo::Action::"transfer.make", resource)
           when { context.amount + 1 > 100 };"#,
    )?;
    let mut overflow = request(
        caller(PrincipalKind::Person, ROOT_A, &["teller"]),
        "transfer.make",
        target("Transfer", ROOT_A),
    );
    overflow
        .context
        .insert("amount".into(), Value::Long(i64::MAX));
    assert!(matches!(
        authz.authorize(&overflow, &policies),
        Decision::Deny(_)
    ));
    Ok(())
}

#[test]
fn root_policies_cannot_name_roles_or_groups() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let role = format!("{:032x}/customer", ROOT_A.raw());
    for text in [
        format!(
            r#"permit(principal in Aprumo::Role::"{role}", action == Aprumo::Action::"account.close", resource);"#
        ),
        r#"permit(principal in Aprumo::Group::"viewing", action == Aprumo::Action::"account.open", resource);"#
            .to_string(),
        r#"permit(principal, action == Aprumo::Action::"account.open", resource)
           when { principal in Aprumo::Group::"viewing" };"#
            .to_string(),
    ] {
        let refused = authz.root_policies(ROOT_A, &text);
        assert!(
            matches!(refused, Err(PolicyError::ForbiddenEntity { policy: 0, .. })),
            "{text}: {refused:?}"
        );
    }
    Ok(())
}

/// Resources carry no parents (a grant reaches a subtree through the
/// executor, not through Cedar): a root policy putting the resource `in`
/// an entity would never mean "under it", so it is refused rather than
/// left to hold only on that entity itself.
#[test]
fn root_policies_cannot_put_the_resource_in_an_entity() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let id = format!("{:032x}/{:032x}", ROOT_A.raw(), 7);
    for text in [
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource in Aprumo::Account::"{id}");"#
        ),
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource in Aprumo::Transfer::"{id}");"#
        ),
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource is Aprumo::Transfer in Aprumo::Account::"{id}");"#
        ),
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource)
           when {{ resource in Aprumo::Account::"{id}" }};"#
        ),
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource)
           when {{ resource is Aprumo::Transfer in Aprumo::Account::"{id}" }};"#
        ),
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource)
           when {{ (if context.amount > 0 then resource else resource) in Aprumo::Account::"{id}" }};"#
        ),
        // The resource on the right: no Object has children either.
        r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource)
           when { principal in resource };"#
            .to_owned(),
    ] {
        let refused = authz.root_policies(ROOT_A, &text);
        assert!(
            matches!(refused, Err(PolicyError::ResourceIn { policy: 0 })),
            "{text}: {refused:?}"
        );
    }
    // `==` and a Contact in the resource's attribute stay.
    // `==`, and an attribute of the resource on either side of `in`, stay.
    for kept in [
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource == Aprumo::Transfer::"{id}");"#
        ),
        r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource)
           unless { resource has approvers && principal in resource.approvers };"#
            .to_owned(),
        format!(
            r#"forbid(principal, action == Aprumo::Action::"transfer.view", resource)
           when {{ resource has approvers && resource.approvers.contains(Aprumo::Person::"{id}") }};"#
        ),
    ] {
        let accepted = authz.root_policies(ROOT_A, &kept);
        assert!(accepted.is_ok(), "{kept}: {accepted:?}");
    }
    Ok(())
}

#[test]
fn a_forbid_lifted_by_a_cedar_attr_counts_as_unlocking() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(
        ROOT_A,
        r#"forbid(principal, action == Aprumo::Action::"account.close", resource)
           unless { resource has holder && resource.holder == principal };"#,
    )?;
    let customer = vec!["customer".to_string()];
    assert_eq!(
        authz.may_give(&customer, &Gift::CedarAttr("holder"), &policies),
        Err(Escalation {
            missing: vec!["accounts".into()]
        })
    );
    // An attribute that is no cedar_attr cannot be checked: missing.
    assert_eq!(
        authz.may_give(&customer, &Gift::CedarAttr("owner"), &policies),
        Err(Escalation {
            missing: vec!["owner".into()]
        })
    );
    Ok(())
}

#[test]
fn target_attributes_cannot_overwrite_base_attributes() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let none = authz.root_policies(ROOT_A, "")?;
    let customer = caller(PrincipalKind::Contact, ROOT_A, &["customer"]);
    let mut forged = target("Transfer", ROOT_A);
    forged.attrs.insert(
        "linked_contacts".into(),
        Value::Principals(BTreeSet::from([customer.principal])),
    );
    let decision = authz.authorize(&request(customer, "transfer.view", forged), &none);
    assert!(matches!(decision, Decision::Deny(_)), "{decision:?}");
    Ok(())
}

// --- Owner read models (plan-leitura L3) ------------------------------------

fn held_by(holder: u128) -> Target {
    let mut account = target("Account", ROOT_A);
    account.attrs.insert(
        "holder".to_string(),
        Value::Principal(Principal {
            kind: PrincipalKind::Person,
            id: holder,
        }),
    );
    account
}

#[test]
fn view_own_shows_only_the_rows_one_owns() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let policies = authz.root_policies(ROOT_A, "")?;
    let customer = caller(PrincipalKind::Person, ROOT_A, &["customer"]);
    let own = authz.authorize(
        &request(customer.clone(), "mine.view_own", held_by(1)),
        &policies,
    );
    assert!(matches!(own, Decision::Allow(_)), "{own:?}");
    let other = authz.authorize(
        &request(customer.clone(), "mine.view_own", held_by(2)),
        &policies,
    );
    assert!(denied_by(&other, "base:owner:mine.view_own"), "{other:?}");
    let nobody = authz.authorize(
        &request(customer, "mine.view_own", target("Account", ROOT_A)),
        &policies,
    );
    assert!(matches!(nobody, Decision::Deny(_)), "{nobody:?}");
    // Owning is not enough: `view_own` needs its group.
    let no_group = caller(PrincipalKind::Person, ROOT_A, &["teller"]);
    let owner_only = authz.authorize(&request(no_group, "mine.view_own", held_by(1)), &policies);
    assert!(matches!(owner_only, Decision::Deny(_)), "{owner_only:?}");
    // The manager's `view` needs no ownership.
    let head = caller(PrincipalKind::Person, ROOT_A, &["branch_head"]);
    let managed = authz.authorize(&request(head, "mine.view", held_by(2)), &policies);
    assert!(matches!(managed, Decision::Allow(_)), "{managed:?}");
    Ok(())
}

#[test]
fn a_root_policy_never_permits_an_owned_view() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    for text in [
        r#"permit(principal, action == Aprumo::Action::"mine.view_own", resource);"#,
        r#"permit(principal, action in [Aprumo::Action::"mine.view", Aprumo::Action::"mine.view_own"], resource);"#,
    ] {
        let refused = authz.root_policies(ROOT_A, text).err();
        assert!(
            matches!(
                refused,
                Some(PolicyError::PermitOnOwnedView { policy: 0, .. })
            ),
            "{text}: {refused:?}"
        );
    }
    Ok(())
}

#[test]
fn a_root_forbid_on_an_owned_view_names_both_actions() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let half = r#"forbid(principal, action == Aprumo::Action::"mine.view", resource) when { resource.frozen };"#;
    let refused = authz.root_policies(ROOT_A, half).err();
    assert!(
        matches!(&refused, Some(PolicyError::HalfOwnedView { policy: 0, missing, .. }) if missing == "mine.view_own"),
        "{refused:?}"
    );
    let both = r#"forbid(principal, action in [Aprumo::Action::"mine.view", Aprumo::Action::"mine.view_own"], resource) when { resource.frozen };"#;
    let policies = authz.root_policies(ROOT_A, both)?;
    let mut frozen = held_by(1);
    frozen.attrs.insert("frozen".to_string(), Value::Bool(true));
    let customer = caller(PrincipalKind::Person, ROOT_A, &["customer"]);
    let blocked = authz.authorize(&request(customer, "mine.view_own", frozen), &policies);
    assert!(matches!(blocked, Decision::Deny(_)), "{blocked:?}");
    Ok(())
}

#[test]
fn forbidden_sees_the_forbids_and_never_the_permits() -> Result<(), Box<dyn std::error::Error>> {
    let authz = authorizer()?;
    let text = r#"permit(principal, action == Aprumo::Action::"account.open", resource);
forbid(principal, action == Aprumo::Action::"account.open", resource) when { resource.frozen };"#;
    let policies = authz.root_policies(ROOT_A, text)?;
    // No role: the permit would allow; forbidden ignores it.
    let nobody = caller(PrincipalKind::Person, ROOT_A, &[]);
    let open = request(nobody.clone(), "account.open", target("Account", ROOT_A));
    assert!(!authz.forbidden(&open, &policies));
    let mut frozen = target("Account", ROOT_A);
    frozen.attrs.insert("frozen".to_string(), Value::Bool(true));
    let blocked = request(nobody.clone(), "account.open", frozen);
    assert!(authz.forbidden(&blocked, &policies));
    // The base's forbids count too: a System never calls `account.open`.
    let system = caller(PrincipalKind::System, ROOT_A, &[]);
    let base = request(system, "account.open", target("Account", ROOT_A));
    assert!(authz.forbidden(&base, &policies));
    // Another root's policies, or a malformed request: forbidden.
    let elsewhere = request(nobody, "account.open", target("Account", ROOT_B));
    assert!(authz.forbidden(&elsewhere, &policies));
    Ok(())
}
