//! Authorization (design §7): one place, Cedar, deny by default.
//!
//! From a [`Catalog`] the base generates, in order:
//!
//! 1. The Cedar schema: principals, resources with their `access` and
//!    `cedar_attr` attributes, one action per Operation.
//! 2. One `permit` per Operation: its permission group (the only rule).
//! 3. The base `forbid`s, which no root policy can override: across roots,
//!    Contacts outside what is linked to them, callers outside `callers`,
//!    agents outside `agents: allow` (a confirmation opens `agents: confirm`
//!    too, see [`Entry`]), and agents, integrations and the system
//!    on `sensitive` Operations.
//!
//! Each root adds its own policies, checked by [`Authorizer::root_policies`]:
//! every policy names its actions, and conditions read only `access` and
//! `cedar_attr` attributes of the resource and the `context`.
//!
//! [`Authorizer::authorize`] answers a request and explains it: which group
//! permit (and whether the caller holds the group by a role or by a grant on
//! which Object), root policy or base forbid decided.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use cedar_policy::{
    ActionConstraint, Context, Entities, EntityId, EntityTypeName, EntityUid, PolicyId, PolicySet,
    ResourceConstraint, Schema, ValidationMode, Validator,
};
use serde_json::{Value as Json, json};

use crate::catalog::{Agents, AttrType, Catalog, CatalogError, CatalogWarning, CedarAttr, LinkEnd};
use crate::id::RootId;
use crate::principal::{Principal, PrincipalKind};

/// Cedar namespace of everything the base generates.
const NAMESPACE: &str = "Aprumo";

/// Principal kinds that exist in Cedar. `External` only authors content; it
/// never calls an Operation, so requests from it are denied.
const CALLER_KINDS: [PrincipalKind; 5] = [
    PrincipalKind::Person,
    PrincipalKind::Agent,
    PrincipalKind::Integration,
    PrincipalKind::Contact,
    PrincipalKind::System,
];

/// Kinds forbidden on `sensitive` Operations (design §4: agents,
/// integrations and `system` handlers).
const NEVER_SENSITIVE: [PrincipalKind; 3] = [
    PrincipalKind::Agent,
    PrincipalKind::Integration,
    PrincipalKind::System,
];

/// The context attribute every request has: how it came, [`VIA_DIRECT`]
/// or `"handler"` (a handler run). An Operation cannot
/// declare a context attribute so named.
// Refs: plan 0.3 RV-26.
pub const VIA: &str = "via";
/// `context.via` of a request that is not a handler run.
pub const VIA_DIRECT: &str = "direct";
/// `context.via` of a handler run.
const VIA_HANDLER: &str = "handler";

/// The context attribute of a confirmed call: the person who confirmed it.
/// `context.via` is `"direct"` for a confirmed call too; only `context has
/// confirmed_by` says a person confirmed it. Only [`Entry::Confirmed`]
/// writes it, and an Operation cannot declare a context attribute so
/// named.
// Refs: plan 0.4, D-0195, D-0211.
pub const CONFIRMED_BY: &str = "confirmed_by";

/// The door a request came through. It picks the base policy set and
/// writes `context.via` and `context.confirmed_by`; a request's own
/// `context` never carries them. Root policies see only those two values:
/// a confirmed call is `via == "direct"`, and only `context has
/// confirmed_by` tells a person confirmed it.
///
/// `Proposal` and `Confirmed` belong to the executor: only its `propose`
/// and `confirm` choose them, after their own checks. An app that passes
/// them to [`Authorizer::authorize_entry`] gets a decision and nothing
/// else: no confirmation, no step-up check, no record.
// Refs: plan 0.4, D-0195, D-0196, D-0210.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// `execute` and every call that is neither a handler run nor a
    /// confirmation: `via = "direct"`; base set of `execute`.
    Direct,
    /// A handler run: `via = "handler"`; base set of `execute`.
    Handler,
    /// The agent's run that `propose` undoes: `via = "direct"`; the
    /// confirmation base set (`base:agents` forbids only `agents: never`).
    Proposal,
    /// The run of `confirm`, for both sides (the agent and the person
    /// confirming): `via = "direct"`, `confirmed_by` = the person; the
    /// confirmation base set. The principal must be a `Person`; any other
    /// kind is a malformed request (denied).
    Confirmed(Principal),
}

impl Entry {
    /// Whether this entry uses the confirmation base set. Exhaustive: a new
    /// entry does not compile until it is decided.
    pub const fn confirmation(self) -> bool {
        match self {
            Entry::Direct | Entry::Handler => false,
            Entry::Proposal | Entry::Confirmed(_) => true,
        }
    }

    /// `context.via` and `context.confirmed_by` of this entry; `None` for a
    /// `Confirmed` by anyone but a person.
    fn context(self) -> Option<(&'static str, Option<Principal>)> {
        match self {
            Entry::Direct | Entry::Proposal => Some((VIA_DIRECT, None)),
            Entry::Handler => Some((VIA_HANDLER, None)),
            Entry::Confirmed(person) if person.kind == PrincipalKind::Person => {
                Some((VIA_DIRECT, Some(person)))
            }
            Entry::Confirmed(_) => None,
        }
    }
}

/// A value of an attribute or of the context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Boolean.
    Bool(bool),
    /// Integer.
    Long(i64),
    /// Text.
    Text(String),
    /// A principal of the resource's root (`cedar_attr: owner`).
    Principal(Principal),
    /// Principals of the resource's root (`cedar_attr: role`).
    Principals(BTreeSet<Principal>),
}

/// Who calls: a principal of a root, with the roles it holds there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The principal.
    pub principal: Principal,
    /// Its root.
    pub root: RootId,
    /// Roles it holds in that root. This is a trust boundary: it must come
    /// from the caller's structural `member_of` Links, never from request
    /// data.
    pub roles: Vec<String>,
    /// For an agent acting for a person: the groups its delegation lets it
    /// use. Roles and grants (the person's) count only for these groups.
    pub delegated: Option<BTreeSet<String>>,
}

impl Caller {
    /// Whether the caller may use `group` (always, unless it acts on a
    /// delegation that leaves the group out).
    pub fn may_use(&self, group: &str) -> bool {
        self.delegated
            .as_ref()
            .is_none_or(|groups| groups.contains(group))
    }
}

/// What the Operation runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// Object type.
    pub type_name: String,
    /// Object id inside its root.
    pub id: u128,
    /// Its root.
    pub root: RootId,
    /// Its `access` and `cedar_attr` attributes.
    pub attrs: BTreeMap<String, Value>,
    /// Contacts linked to it.
    pub contacts: BTreeSet<u128>,
    /// Groups the caller holds on it through grants: Links `grant(...)` to
    /// the caller from it or from an ancestor (by `parent`). This is a trust
    /// boundary: it must come from structural Links, never from request
    /// data.
    pub grants: Vec<Held>,
}

/// A permission group held through a grant given on Object `at`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Held {
    /// The group.
    pub group: String,
    /// The Object the grant was given on (the target or an ancestor).
    pub at: u128,
}

/// Where a group the caller holds comes from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Via {
    /// A role, valid in the whole root.
    Role(String),
    /// A grant given on this Object, valid in its subtree.
    Grant(u128),
}

/// An authorization request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Who calls.
    pub caller: Caller,
    /// Operation name.
    pub operation: String,
    /// What it runs on.
    pub target: Target,
    /// Context declared by the Operation.
    pub context: BTreeMap<String, Value>,
}

/// What decided a request.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grounds {
    /// The permit of the Operation's permission group, and where the caller
    /// holds the group from.
    Group {
        /// The group.
        group: String,
        /// Roles and grants that give it.
        via: Vec<Via>,
    },
    /// A root policy, by its position in the root's policy text.
    RootPolicy(usize),
    /// A base forbid, by id (`base:cross_root`, `base:sensitive`, ...).
    Base(String),
}

/// The answer to a request, with what decided it. A denial without grounds
/// is the default deny: nothing permitted it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Allowed by the listed permits.
    Allow(Vec<Grounds>),
    /// Denied by the listed forbids, or by default when empty.
    Deny(Vec<Grounds>),
}

/// What someone gives, for the "do not escalate" check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gift<'a> {
    /// A role.
    Role(&'a str),
    /// A grant of a permission group.
    Grant(&'a str),
    /// A `cedar_attr` pointing at someone else, by attribute name.
    CedarAttr(&'a str),
    /// A write of an `access` attribute, by name (design §7: "não escalar"
    /// covers writing `access`).
    Access(&'a str),
}

/// Giving would escalate: the giver lacks these groups.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the giver lacks groups {missing:?}")]
pub struct Escalation {
    /// Groups (or unknown roles/groups) the giver does not hold.
    pub missing: Vec<String>,
}

/// A root policy text that cannot be installed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    /// Not Cedar.
    #[error("policy text does not parse: {message}")]
    Parse {
        /// Parser message.
        message: String,
    },
    /// Templates are not allowed in root policies.
    #[error("root policies cannot be templates")]
    Template,
    /// The policy applies to every action.
    #[error("policy {policy} does not name its actions")]
    UnrestrictedAction {
        /// Position in the text.
        policy: usize,
    },
    /// The policy reads an attribute outside `access`, `cedar_attr` and
    /// `context`.
    #[error("policy {policy} reads attribute `{attr}`")]
    ForbiddenAttribute {
        /// Position in the text.
        policy: usize,
        /// The attribute.
        attr: String,
    },
    /// The policy names a role, grant or permission group. Roles and groups are
    /// declared in code (one rule per Operation); root policies cannot
    /// extend them.
    #[error("policy {policy} names `{entity_type}` entities")]
    ForbiddenEntity {
        /// Position in the text.
        policy: usize,
        /// The entity type.
        entity_type: String,
    },
    /// A `permit` on an owned view's action (`<rm>.view_own` or
    /// `<rm>.view`): only the owner and the read model's groups list it.
    #[error(
        "policy {policy} permits `{action}`: an owner read model lists only by its owner and its groups"
    )]
    PermitOnOwnedView {
        /// Position in the text.
        policy: usize,
        /// The action.
        action: String,
    },
    /// The policy puts the resource `in` an entity (in its scope or a
    /// condition). Resources carry no parents in Cedar (a grant reaches a
    /// subtree through the executor), so it would hold only on that entity
    /// itself, never under it: use `==`, or an `access` attribute. A subtree
    /// is reached by grants; a root policy cannot say "under X".
    #[error(
        "policy {policy} puts the resource `in` an entity: resources have no parents here, so it would never mean \"under it\"; use `==`, or an `access` attribute"
    )]
    ResourceIn {
        /// Position in the text.
        policy: usize,
    },
    /// The policy names one action of an owned view but not the other: a
    /// `forbid` must hold on both paths to the rows.
    #[error("policy {policy} names `{named}` but not `{missing}`: name both")]
    HalfOwnedView {
        /// Position in the text.
        policy: usize,
        /// The action named.
        named: String,
        /// The one missing.
        missing: String,
    },
    /// The policy permits an aggregate's `view`: an aggregate is reached
    /// by its group only.
    // Refs: plan-leitura L4.
    #[error("policy {policy} permits `{action}`: an aggregate is reached by its group only")]
    PermitOnAggregate {
        /// Position in the text.
        policy: usize,
        /// The action.
        action: String,
    },
    /// The policy forbids an aggregate's `view` on a condition about the
    /// resource: an aggregate's scope has no attributes, so it would never
    /// fire (forbid rows with a forbid on `<type>.read` instead).
    #[error(
        "policy {policy} forbids `{action}` on a condition about the resource; an aggregate's scope has none: forbid `<type>.read` on those rows instead"
    )]
    ResourceForbidOnAggregate {
        /// Position in the text.
        policy: usize,
        /// The action.
        action: String,
    },
    /// The Cedar validator refuses it against the schema.
    #[error("policies do not validate: {messages:?}")]
    Invalid {
        /// Validator messages.
        messages: Vec<String>,
    },
}

/// The policies of one root, checked, merged with the base ones.
#[derive(Clone, Debug)]
pub struct RootPolicies {
    root: RootId,
    set: PolicySet,
    /// For each root policy, permit or forbid: the Operations it names and
    /// the resource attributes it reads. Changing one of those attributes can
    /// unlock those Operations (a permit that starts to hold, or a forbid
    /// that stops holding).
    unlocks: Vec<(BTreeSet<String>, BTreeSet<String>)>,
    /// The Operations some root `permit` names: they may be allowed without
    /// a role or a grant.
    permits: BTreeSet<String>,
    /// For each root policy, in text order: whether it is a permit, and
    /// whether its condition reads a resource or context attribute.
    effects: Vec<(bool, bool)>,
    /// The same root policies over the confirmation base set
    /// ([`Entry::Proposal`], [`Entry::Confirmed`]).
    confirmation_set: PolicySet,
    /// The forbids alone (base and root) over a permit of everything, for
    /// [`Authorizer::forbidden`]: built once, not per request, for each
    /// base set (`execute`, confirmation). `None` when it cannot be built
    /// (then everything is forbidden).
    forbids: ForbidSets,
    /// The same without the base owner forbids, for
    /// [`Authorizer::forbidden_for_agent`].
    agent_forbids: ForbidSets,
}

/// The forbids alone, one set per base set. `None` when it cannot be built
/// (then everything is forbidden).
#[derive(Clone, Debug)]
struct ForbidSets {
    /// Over the `execute` base set ([`Entry::Direct`], [`Entry::Handler`]).
    execute: Option<PolicySet>,
    /// Over the confirmation base set ([`Entry::Proposal`],
    /// [`Entry::Confirmed`]).
    confirmation: Option<PolicySet>,
}

impl ForbidSets {
    /// The set of `entry`.
    fn of(&self, entry: Entry) -> Option<&PolicySet> {
        match entry.confirmation() {
            false => self.execute.as_ref(),
            true => self.confirmation.as_ref(),
        }
    }
}

impl RootPolicies {
    /// The full set (base and root) of `entry`.
    fn set_of(&self, entry: Entry) -> &PolicySet {
        match entry.confirmation() {
            false => &self.set,
            true => &self.confirmation_set,
        }
    }

    /// The forbids alone of `entry`.
    fn forbids_of(&self, entry: Entry) -> Option<&PolicySet> {
        self.forbids.of(entry)
    }

    /// The forbids alone of `entry`, without the base owner forbids.
    fn agent_forbids_of(&self, entry: Entry) -> Option<&PolicySet> {
        self.agent_forbids.of(entry)
    }
}

/// One caller's forbid checks of one Operation, target after target (see
/// [`Authorizer::forbid_checks`]).
pub struct ForbidChecks<'a> {
    authorizer: &'a Authorizer,
    policies: &'a RootPolicies,
    /// The forbids of the entry the checks were built for.
    forbids: Option<&'a PolicySet>,
    entities: Entities,
    principal: EntityUid,
    action: EntityUid,
    context: Context,
    root: RootId,
    /// The entity types (with their namespace) some forbid names an entity
    /// of: a target of one of them is weighed on its own (its id may change
    /// the answer).
    named_types: BTreeSet<String>,
    /// Answers by what Cedar sees of a target besides its id.
    seen: BTreeMap<String, bool>,
    evaluations: usize,
}

impl ForbidChecks<'_> {
    /// What [`Authorizer::forbidden`] answers for this caller and Operation
    /// on `target`, without context. A target with grants is forbidden: a
    /// grant changes the caller's entities, built once here. Targets Cedar
    /// sees alike (same attributes, and no forbid names an entity of their
    /// type) share one evaluation.
    pub fn forbidden(&mut self, target: &Target) -> bool {
        if self.policies.root != target.root || target.root != self.root {
            return true;
        }
        if !target.grants.is_empty() {
            return true;
        }
        // What Cedar sees of the target but its id and type (both fixed
        // here, the root checked above): its attributes and contacts.
        let named = format!("{NAMESPACE}::{}", target.type_name);
        let alike = match self.named_types.contains(&named) {
            true => None,
            false => Some(format!(
                "{}{:?}{:?}",
                target.type_name, target.attrs, target.contacts
            )),
        };
        if let Some(answer) = alike.as_ref().and_then(|key| self.seen.get(key)) {
            return *answer;
        }
        let answer = match self.authorizer.target_entity(target) {
            Some(json) => self.evaluate(target, json),
            None => true,
        };
        if let Some(key) = alike {
            self.seen.insert(key, answer);
        }
        answer
    }

    /// Whether some forbid names an entity of `type_name`: then a target's
    /// id may change the answer, and no two targets share one.
    pub fn names_type(&self, type_name: &str) -> bool {
        self.named_types
            .contains(&format!("{NAMESPACE}::{type_name}"))
    }

    /// The Cedar evaluations made so far (one per target Cedar sees apart).
    pub fn evaluations(&self) -> usize {
        self.evaluations
    }

    fn evaluate(&mut self, target: &Target, json: Json) -> bool {
        self.evaluations += 1;
        let Some(set) = self.forbids else {
            return true;
        };
        let schema = &self.authorizer.schema;
        let Ok(entity) = cedar_policy::Entity::from_json_value(json, Some(schema)) else {
            return true;
        };
        let Ok(entities) = self.entities.clone().add_entities([entity], Some(schema)) else {
            return true;
        };
        let Some(resource) = uid(&target.type_name, &entity_id(target.root, target.id)) else {
            return true;
        };
        let Ok(request) = cedar_policy::Request::new(
            self.principal.clone(),
            self.action.clone(),
            resource,
            self.context.clone(),
            Some(schema),
        ) else {
            return true;
        };
        let response = cedar_policy::Authorizer::new().is_authorized(&request, set, &entities);
        if response.diagnostics().errors().next().is_some() {
            return true;
        }
        response.decision() == cedar_policy::Decision::Deny
    }
}

/// A root policy that names an Operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Naming {
    /// Its position in the root's policy text.
    pub index: usize,
    /// A permit (else a forbid).
    pub permit: bool,
    /// The resource attributes it reads (`access` and `cedar_attr`).
    pub reads: BTreeSet<String>,
    /// It has a condition that reads a resource or context attribute.
    pub conditional: bool,
}

impl RootPolicies {
    /// Whether some root `forbid` names `action` (an aggregate then checks
    /// each row against `<type>.read`'s forbids).
    // Refs: plan-leitura L4.
    pub fn forbid_names(&self, action: &str) -> bool {
        self.effects
            .iter()
            .zip(&self.unlocks)
            .any(|((permit, _), (actions, _))| !permit && actions.contains(action))
    }

    /// Whether some root `permit` names `operation` (it may allow it with
    /// no role nor grant).
    pub fn may_permit(&self, operation: &str) -> bool {
        self.permits.contains(operation)
    }

    /// The actions root `permit`s name when their condition reads `attr`,
    /// with each policy's position: what writing `attr` may allow.
    pub fn permits_reading(&self, attr: &str) -> Vec<(usize, String)> {
        self.unlocks
            .iter()
            .zip(&self.effects)
            .enumerate()
            .filter(|(_, ((_, read), (permit, _)))| *permit && read.contains(attr))
            .flat_map(|(index, ((actions, _), _))| actions.iter().map(move |a| (index, a.clone())))
            .collect()
    }

    /// The root policies that name `operation`, in text order.
    pub fn naming(&self, operation: &str) -> Vec<Naming> {
        self.unlocks
            .iter()
            .zip(&self.effects)
            .enumerate()
            .filter(|(_, ((actions, _), _))| actions.contains(operation))
            .map(|(index, ((_, reads), (permit, conditional)))| Naming {
                index,
                permit: *permit,
                reads: reads.clone(),
                conditional: *conditional,
            })
            .collect()
    }
}

/// The authorizer of an app: schema and base policies built from its catalog.
#[derive(Clone, Debug)]
pub struct Authorizer {
    catalog: Catalog,
    warnings: Vec<CatalogWarning>,
    schema: Schema,
    schema_text: String,
    /// The base set of `execute` ([`Entry::Direct`], [`Entry::Handler`]).
    base_text: String,
    base: PolicySet,
    /// The confirmation base set ([`Entry::Proposal`], [`Entry::Confirmed`]):
    /// `base:agents` forbids only `agents: never`.
    confirmation_text: String,
    confirmation_base: PolicySet,
}

impl Authorizer {
    /// Checks the catalog and builds the schema and base policies.
    pub fn new(catalog: Catalog) -> Result<Self, CatalogError> {
        let warnings = catalog.check()?;
        let schema_text = schema_text(&catalog);
        let (schema, _) =
            Schema::from_cedarschema_str(&schema_text).map_err(|e| CatalogError::Schema {
                message: e.to_string(),
            })?;
        let execute_text = base_text(&catalog, false);
        let base = checked_base(&schema, &execute_text)?;
        let confirmation_text = base_text(&catalog, true);
        let confirmation_base = checked_base(&schema, &confirmation_text)?;
        Ok(Self {
            catalog,
            warnings,
            schema,
            schema_text,
            base_text: execute_text,
            base,
            confirmation_text,
            confirmation_base,
        })
    }

    /// Warnings from the catalog check.
    pub fn warnings(&self) -> &[CatalogWarning] {
        &self.warnings
    }

    /// The generated Cedar schema.
    pub fn schema_text(&self) -> &str {
        &self.schema_text
    }

    /// The generated base policies: one permit per Operation, then the base
    /// forbids. The set of `execute`: `base_text_entry(Entry::Direct)`.
    pub fn base_text(&self) -> &str {
        &self.base_text
    }

    /// The generated base policies of `entry`'s set: `execute`'s for
    /// [`Entry::Direct`] and [`Entry::Handler`], the confirmation's (whose
    /// `base:agents` forbids only `agents: never`) for [`Entry::Proposal`]
    /// and [`Entry::Confirmed`].
    pub fn base_text_entry(&self, entry: Entry) -> &str {
        match entry.confirmation() {
            false => &self.base_text,
            true => &self.confirmation_text,
        }
    }

    /// Checks a root's policy text and merges it with the base policies.
    pub fn root_policies(&self, root: RootId, text: &str) -> Result<RootPolicies, PolicyError> {
        let parsed = PolicySet::from_str(text).map_err(|e| PolicyError::Parse {
            message: e.to_string(),
        })?;
        if parsed.templates().next().is_some() {
            return Err(PolicyError::Template);
        }

        // Policies in text order (the parser names them policy0, policy1...).
        let mut ordered: Vec<_> = parsed.policies().collect();
        ordered.sort_by_key(|p| {
            AsRef::<str>::as_ref(p.id())
                .trim_start_matches("policy")
                .parse::<usize>()
                .unwrap_or(usize::MAX)
        });

        let allowed = self.root_readable_attrs();
        let mut set = self.base.clone();
        let mut confirmation_set = self.confirmation_base.clone();
        let mut unlocks = Vec::new();
        let mut permits = BTreeSet::new();
        let mut effects = Vec::new();
        for (index, policy) in ordered.into_iter().enumerate() {
            // 1. Every policy names its actions.
            let actions: BTreeSet<String> = match policy.action_constraint() {
                ActionConstraint::Any => {
                    return Err(PolicyError::UnrestrictedAction { policy: index });
                }
                ActionConstraint::Eq(uid) => BTreeSet::from([uid.id().unescaped().to_owned()]),
                ActionConstraint::In(uids) => {
                    uids.iter().map(|u| u.id().unescaped().to_owned()).collect()
                }
            };

            // 2. Conditions read only access/cedar_attr attributes and context.
            let json = policy.to_json().map_err(|e| PolicyError::Parse {
                message: e.to_string(),
            })?;
            let mut read = BTreeSet::new();
            if let Some(attr) = forbidden_attr(&json, &allowed, &mut read) {
                return Err(PolicyError::ForbiddenAttribute {
                    policy: index,
                    attr,
                });
            }
            // 3. Roles and groups belong to the code, not to root policies.
            if let Some(entity_type) = names_role_or_group(&json) {
                return Err(PolicyError::ForbiddenEntity {
                    policy: index,
                    entity_type,
                });
            }
            // 3b. The resource has no parents: `in` would never mean "under".
            let in_scope = matches!(
                policy.resource_constraint(),
                ResourceConstraint::In(_) | ResourceConstraint::IsIn(_, _)
            );
            if in_scope || json.get("conditions").is_some_and(puts_resource_in) {
                return Err(PolicyError::ResourceIn { policy: index });
            }
            let permit = policy.effect() == cedar_policy::Effect::Permit;
            // 4. Owned views (L3): never a permit, and both actions or none.
            for owned in &self.catalog.owned_views {
                let pair = [(owned.view_own, owned.view), (owned.view, owned.view_own)];
                for (named, other) in pair {
                    if !actions.contains(named) {
                        continue;
                    }
                    if permit {
                        return Err(PolicyError::PermitOnOwnedView {
                            policy: index,
                            action: named.to_owned(),
                        });
                    }
                    if !actions.contains(other) {
                        return Err(PolicyError::HalfOwnedView {
                            policy: index,
                            named: named.to_owned(),
                            missing: other.to_owned(),
                        });
                    }
                }
            }
            // 5. Aggregates (L4): evaluated once per scope on an entity with
            //    no attributes, so never a permit, and a forbid that holds
            //    whatever the resource is.
            for view in &self.catalog.aggregate_views {
                if !actions.contains(*view) {
                    continue;
                }
                if permit {
                    return Err(PolicyError::PermitOnAggregate {
                        policy: index,
                        action: (*view).to_owned(),
                    });
                }
                let on_resource = !matches!(policy.resource_constraint(), ResourceConstraint::Any)
                    || json.get("conditions").is_some_and(reads_resource);
                if on_resource {
                    return Err(PolicyError::ResourceForbidOnAggregate {
                        policy: index,
                        action: (*view).to_owned(),
                    });
                }
            }
            if permit {
                permits.extend(actions.iter().cloned());
            }
            // A condition counts only if it reads something: an attribute
            // of the resource or of the context (`when { true }` does not).
            let conditional = !read.is_empty() || json.get("conditions").is_some_and(reads_context);
            effects.push((permit, conditional));
            unlocks.push((actions, read));

            let renamed = policy.new_id(PolicyId::new(format!("root:{index}")));
            for target in [&mut set, &mut confirmation_set] {
                target
                    .add(renamed.clone())
                    .map_err(|e| PolicyError::Parse {
                        message: e.to_string(),
                    })?;
            }
        }

        // 5. The Cedar validator, against the schema (both base sets).
        for checked in [&set, &confirmation_set] {
            let validation =
                Validator::new(self.schema.clone()).validate(checked, ValidationMode::Strict);
            if !validation.validation_passed() {
                return Err(PolicyError::Invalid {
                    messages: validation
                        .validation_errors()
                        .map(|e| e.to_string())
                        .collect(),
                });
            }
        }
        let not_owner = |id: &str| !id.starts_with(BASE_OWNER_PREFIX);
        let forbids = ForbidSets {
            execute: forbids_over_everything(&set, |_| true),
            confirmation: forbids_over_everything(&confirmation_set, |_| true),
        };
        let agent_forbids = ForbidSets {
            execute: forbids_over_everything(&set, not_owner),
            confirmation: forbids_over_everything(&confirmation_set, not_owner),
        };
        Ok(RootPolicies {
            root,
            set,
            unlocks,
            permits,
            effects,
            confirmation_set,
            forbids,
            agent_forbids,
        })
    }

    /// Decides a request against the base and the target root's policies,
    /// as [`Entry::Direct`]. Anything malformed (unknown Operation, wrong
    /// resource type, missing context, undeclared attribute, a context that
    /// carries `via` or `confirmed_by`, policies of another root) is denied,
    /// and so is any request where a policy fails to evaluate.
    pub fn authorize(&self, request: &Request, policies: &RootPolicies) -> Decision {
        self.authorize_entry(request, policies, Entry::Direct)
    }

    /// [`Authorizer::authorize`] for a request that came through `entry`:
    /// the base set and `context.via` (and `context.confirmed_by`) are the
    /// entry's.
    pub fn authorize_entry(
        &self,
        request: &Request,
        policies: &RootPolicies,
        entry: Entry,
    ) -> Decision {
        if policies.root != request.target.root {
            return Decision::Deny(vec![]);
        }
        let Some((cedar_request, entities)) = self.cedar_inputs(request, entry) else {
            return Decision::Deny(vec![]);
        };
        let response = cedar_policy::Authorizer::new().is_authorized(
            &cedar_request,
            policies.set_of(entry),
            &entities,
        );
        // Cedar skips a policy whose evaluation errors (e.g. overflow); a
        // skipped forbid would let the request through. Fail closed.
        if response.diagnostics().errors().next().is_some() {
            return Decision::Deny(vec![]);
        }
        let mut grounds: Vec<Grounds> = response
            .diagnostics()
            .reason()
            .filter_map(|id| self.grounds(AsRef::<str>::as_ref(id), request))
            .collect();
        grounds.sort();
        match response.decision() {
            cedar_policy::Decision::Allow => Decision::Allow(grounds),
            cedar_policy::Decision::Deny => Decision::Deny(grounds),
        }
    }

    /// Whether some `forbid`, of the base or of the root, denies `request`,
    /// leaving out every `permit`: a read model `scope: owner(...)` replaces
    /// `<type>.read`'s permits, never its forbids. Anything malformed, or a policy that fails to
    /// evaluate, counts as forbidden.
    pub fn forbidden(&self, request: &Request, policies: &RootPolicies) -> bool {
        self.forbidden_entry(request, policies, Entry::Direct)
    }

    /// [`Authorizer::forbidden`] for a request that came through `entry`.
    pub fn forbidden_entry(
        &self,
        request: &Request,
        policies: &RootPolicies,
        entry: Entry,
    ) -> bool {
        self.forbidden_by(request, policies, policies.forbids_of(entry), entry)
    }

    /// Like [`Authorizer::forbidden`], leaving out the base owner forbids
    /// (`base:owner:*`): only for an agent acting for a person, weighed as
    /// itself (design §12.1), whose person was weighed apart (the
    /// owner of a row is the person). Any other principal is forbidden
    /// here: use [`Authorizer::forbidden`]. An error counts as forbidden.
    // Refs: D-0037.
    pub fn forbidden_for_agent(&self, request: &Request, policies: &RootPolicies) -> bool {
        self.forbidden_for_agent_entry(request, policies, Entry::Direct)
    }

    /// [`Authorizer::forbidden_for_agent`] for a request that came through
    /// `entry`.
    pub fn forbidden_for_agent_entry(
        &self,
        request: &Request,
        policies: &RootPolicies,
        entry: Entry,
    ) -> bool {
        if request.caller.principal.kind != PrincipalKind::Agent {
            return true;
        }
        self.forbidden_by(request, policies, policies.agent_forbids_of(entry), entry)
    }

    /// The forbids of `set` over a permit of everything: denied, or anything
    /// malformed or failing to evaluate, is forbidden.
    fn forbidden_by(
        &self,
        request: &Request,
        policies: &RootPolicies,
        set: Option<&PolicySet>,
        entry: Entry,
    ) -> bool {
        if policies.root != request.target.root {
            return true;
        }
        let Some(set) = set else {
            return true;
        };
        let Some((cedar_request, entities)) = self.cedar_inputs(request, entry) else {
            return true;
        };
        let response =
            cedar_policy::Authorizer::new().is_authorized(&cedar_request, set, &entities);
        if response.diagnostics().errors().next().is_some() {
            return true;
        }
        response.decision() == cedar_policy::Decision::Deny
    }

    /// "Do not escalate": whoever gives a role, a grant or a `cedar_attr`
    /// must hold every permission group it unlocks. An unknown role or group
    /// cannot be checked and counts as missing.
    pub fn may_give(
        &self,
        giver_roles: &[String],
        gift: &Gift<'_>,
        policies: &RootPolicies,
    ) -> Result<(), Escalation> {
        let held: BTreeSet<&str> = giver_roles
            .iter()
            .flat_map(|r| self.catalog.groups_of_role(r))
            .collect();
        let missing: Vec<String> = self
            .gift_groups(gift, policies)?
            .into_iter()
            .filter(|g| !held.contains(g.as_str()))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Escalation { missing })
    }

    /// The permission groups a gift unlocks: the role's groups, the
    /// granted group, or the groups of the Operations root policies unlock
    /// through a `cedar_attr` or an `access` attribute. An unknown role or group is an error.
    pub fn gift_groups(
        &self,
        gift: &Gift<'_>,
        policies: &RootPolicies,
    ) -> Result<BTreeSet<String>, Escalation> {
        Ok(match *gift {
            Gift::Role(role) if self.catalog.roles.iter().any(|r| r.name == role) => self
                .catalog
                .groups_of_role(role)
                .into_iter()
                .map(String::from)
                .collect(),
            Gift::Grant(group) if self.catalog.groups.iter().any(|g| g.name == group) => {
                BTreeSet::from([group.to_owned()])
            }
            Gift::CedarAttr(attr) if self.cedar_attr_names().contains(attr) => policies
                .unlocks
                .iter()
                .filter(|(_, read)| read.contains(attr))
                .flat_map(|(actions, _)| actions.iter())
                .filter_map(|op| self.catalog.group_of(op))
                .map(String::from)
                .collect(),
            Gift::Access(attr) if self.access_names().contains(attr) => policies
                .unlocks
                .iter()
                .filter(|(_, read)| read.contains(attr))
                .flat_map(|(actions, _)| actions.iter())
                .filter_map(|op| self.catalog.group_of(op))
                .map(String::from)
                .collect(),
            Gift::Role(name) | Gift::Grant(name) | Gift::CedarAttr(name) | Gift::Access(name) => {
                return Err(Escalation {
                    missing: vec![name.to_owned()],
                });
            }
        })
    }

    /// Names of every `access` attribute.
    fn access_names(&self) -> BTreeSet<&'static str> {
        self.catalog
            .types
            .iter()
            .flat_map(|t| t.access.iter().map(|a| a.name))
            .collect()
    }

    /// Names of every `cedar_attr`.
    fn cedar_attr_names(&self) -> BTreeSet<&'static str> {
        self.catalog
            .links
            .iter()
            .filter_map(|l| l.cedar_attr.map(CedarAttr::name))
            .collect()
    }

    /// Attributes a target of `type_name` may carry: its `access` ones and
    /// the `cedar_attr`s of Links from it. The base attributes are set by the
    /// base alone.
    fn declared_attrs(&self, type_name: &str) -> BTreeSet<&'static str> {
        let access = self
            .catalog
            .types
            .iter()
            .filter(|t| t.name == type_name)
            .flat_map(|t| t.access.iter().map(|a| a.name));
        let cedar = self
            .catalog
            .links
            .iter()
            .filter(|l| l.from == type_name)
            .filter_map(|l| l.cedar_attr.map(CedarAttr::name));
        access.chain(cedar).collect()
    }

    /// Attributes root policies may read on a resource.
    fn root_readable_attrs(&self) -> BTreeSet<&'static str> {
        let access = self
            .catalog
            .types
            .iter()
            .flat_map(|t| t.access.iter().map(|a| a.name));
        let cedar = self
            .catalog
            .links
            .iter()
            .filter_map(|l| l.cedar_attr.map(CedarAttr::name));
        access.chain(cedar).collect()
    }

    fn grounds(&self, id: &str, request: &Request) -> Option<Grounds> {
        if let Some(operation) = id.strip_prefix("rule:") {
            let group = self.catalog.group_of(operation)?;
            let roles = request
                .caller
                .roles
                .iter()
                .filter(|_| request.caller.may_use(group))
                .filter(|r| self.catalog.groups_of_role(r).contains(&group))
                .map(|r| Via::Role(r.clone()));
            let grants = request
                .target
                .grants
                .iter()
                .filter(|h| h.group == group && request.caller.may_use(group))
                .map(|h| Via::Grant(h.at));
            let mut via: Vec<Via> = roles.chain(grants).collect();
            via.sort();
            via.dedup();
            return Some(Grounds::Group {
                group: group.to_owned(),
                via,
            });
        }
        if let Some(index) = id.strip_prefix("root:") {
            return index.parse().ok().map(Grounds::RootPolicy);
        }
        Some(Grounds::Base(id.to_owned()))
    }

    /// The Cedar request and entities for a request that came through
    /// `entry`, if it is well formed. A request's own context never says
    /// how it came: one with `via` or `confirmed_by` is malformed.
    fn cedar_inputs(
        &self,
        request: &Request,
        entry: Entry,
    ) -> Option<(cedar_policy::Request, Entities)> {
        if request.context.contains_key(VIA) || request.context.contains_key(CONFIRMED_BY) {
            return None;
        }
        let (via, confirmed_by) = entry.context()?;
        let operation = self
            .catalog
            .operations
            .iter()
            .find(|o| o.name == request.operation)?;
        let action = uid("Action", operation.name)?;
        let resource = uid(
            &request.target.type_name,
            &entity_id(request.target.root, request.target.id),
        )?;
        let (principal, mut entities) =
            self.caller_entities(&request.caller, request.target.root, &request.target.grants)?;
        entities.push(self.target_entity(&request.target)?);
        let entities = Entities::from_json_value(Json::Array(entities), Some(&self.schema)).ok()?;

        let mut context = serde_json::Map::new();
        for (name, value) in &request.context {
            context.insert(name.clone(), value_json(value, request.target.root)?);
        }
        // Every request says how it came, by its entry and by nothing else
        // (plan 0.3 RV-26, plan 0.4 D-0196): written over anything.
        context.insert(VIA.to_owned(), Json::String(via.to_owned()));
        if let Some(person) = confirmed_by {
            context.insert(
                CONFIRMED_BY.to_owned(),
                entity_ref("Person", &entity_id(request.target.root, person.id)),
            );
        }
        let context =
            Context::from_json_value(Json::Object(context), Some((&self.schema, &action))).ok()?;
        let cedar_request =
            cedar_policy::Request::new(principal, action, resource, context, Some(&self.schema))
                .ok()?;
        Some((cedar_request, entities))
    }

    /// The entities of a request but its target: the root(s), every group,
    /// the caller's roles, the grants it holds on the target, the caller.
    fn caller_entities(
        &self,
        caller: &Caller,
        target_root: RootId,
        grants: &[Held],
    ) -> Option<(EntityUid, Vec<Json>)> {
        let principal_kind = cedar_kind(caller.principal.kind)?;
        let principal = uid(principal_kind, &entity_id(caller.root, caller.principal.id))?;
        let roots = BTreeSet::from([root_id(caller.root), root_id(target_root)]);
        let mut entities: Vec<Json> = roots
            .iter()
            .map(|r| entity("Root", r, json!({}), &[]))
            .collect();
        for group in &self.catalog.groups {
            entities.push(entity("Group", group.name, json!({}), &[]));
        }
        let mut role_refs = Vec::new();
        let roles: BTreeSet<&String> = caller.roles.iter().collect();
        for role in roles {
            let id = format!("{}/{role}", root_id(caller.root));
            let groups: Vec<Json> = self
                .catalog
                .groups_of_role(role)
                .into_iter()
                .filter(|g| caller.may_use(g))
                .map(|g| entity_ref("Group", g))
                .collect();
            entities.push(entity("Role", &id, json!({}), &groups));
            role_refs.push(entity_ref("Role", &id));
        }
        // Grants on the target (or an ancestor) put the caller in a group
        // for this request only. An unknown group fails closed.
        let held: BTreeSet<&Held> = grants.iter().collect();
        for grant in held {
            if !self.catalog.groups.iter().any(|g| g.name == grant.group) {
                return None;
            }
            if !caller.may_use(&grant.group) {
                continue;
            }
            let id = format!("{}/{}", entity_id(target_root, grant.at), grant.group);
            entities.push(entity(
                "Grant",
                &id,
                json!({}),
                &[entity_ref("Group", &grant.group)],
            ));
            role_refs.push(entity_ref("Grant", &id));
        }
        entities.push(entity(
            principal_kind,
            &entity_id(caller.root, caller.principal.id),
            json!({ "root": entity_ref("Root", &root_id(caller.root)) }),
            &role_refs,
        ));
        Some((principal, entities))
    }

    /// The target's entity: its root, contacts and declared attributes
    /// (`None`: an attribute its type does not declare).
    fn target_entity(&self, target: &Target) -> Option<Json> {
        let mut attrs = serde_json::Map::new();
        attrs.insert("root".into(), entity_ref("Root", &root_id(target.root)));
        attrs.insert(
            "linked_contacts".into(),
            Json::Array(
                target
                    .contacts
                    .iter()
                    .map(|c| entity_ref("Contact", &entity_id(target.root, *c)))
                    .collect(),
            ),
        );
        let declared = self.declared_attrs(&target.type_name);
        for (name, value) in &target.attrs {
            if !declared.contains(name.as_str()) {
                return None;
            }
            attrs.insert(name.clone(), value_json(value, target.root)?);
        }
        Some(entity(
            &target.type_name,
            &entity_id(target.root, target.id),
            Json::Object(attrs),
            &[],
        ))
    }

    /// The forbid checks of one caller and one Operation, without context,
    /// on many targets (an aggregate's rows): what is the same for every
    /// target (roots, groups, roles, the caller) is built once. `None` when
    /// the caller or the Operation does not build.
    pub fn forbid_checks<'a>(
        &'a self,
        caller: &Caller,
        operation: &str,
        policies: &'a RootPolicies,
    ) -> Option<ForbidChecks<'a>> {
        self.forbid_checks_entry(caller, operation, policies, Entry::Direct)
    }

    /// [`Authorizer::forbid_checks`] for calls that came through `entry`
    /// (`None` also for a `Confirmed` by anyone but a person).
    pub fn forbid_checks_entry<'a>(
        &'a self,
        caller: &Caller,
        operation: &str,
        policies: &'a RootPolicies,
        entry: Entry,
    ) -> Option<ForbidChecks<'a>> {
        let (via, confirmed_by) = entry.context()?;
        let operation = self
            .catalog
            .operations
            .iter()
            .find(|o| o.name == operation)?;
        let action = uid("Action", operation.name)?;
        let (principal, entities) = self.caller_entities(caller, caller.root, &[])?;
        let entities = Entities::from_json_value(Json::Array(entities), Some(&self.schema)).ok()?;
        let mut context = serde_json::Map::new();
        context.insert(VIA.to_owned(), Json::String(via.to_owned()));
        if let Some(person) = confirmed_by {
            context.insert(
                CONFIRMED_BY.to_owned(),
                entity_ref("Person", &entity_id(caller.root, person.id)),
            );
        }
        let context =
            Context::from_json_value(Json::Object(context), Some((&self.schema, &action))).ok()?;
        let forbids = policies.forbids_of(entry);
        let named_types = forbids
            .iter()
            .flat_map(|set| set.policies())
            .flat_map(|p| p.entity_literals())
            .map(|uid| uid.type_name().to_string())
            .collect();
        Some(ForbidChecks {
            authorizer: self,
            policies,
            forbids,
            entities,
            principal,
            action,
            context,
            root: caller.root,
            named_types,
            seen: BTreeMap::new(),
            evaluations: 0,
        })
    }
}

/// The Cedar schema for a catalog.
fn schema_text(catalog: &Catalog) -> String {
    let mut out = format!("namespace {NAMESPACE} {{\n");
    out.push_str(
        "  entity Root;\n  entity Group;\n  entity Role in [Group];\n  entity Grant in [Group];\n",
    );
    for kind in CALLER_KINDS.iter().filter_map(|k| cedar_kind(*k)) {
        out.push_str(&format!(
            "  entity {kind} in [Role, Grant] {{ root: Root }};\n"
        ));
    }
    for decl in &catalog.types {
        let mut attrs = vec![
            "root: Root".to_string(),
            "linked_contacts: Set<Contact>".to_string(),
        ];
        attrs.extend(
            decl.access
                .iter()
                .map(|a| format!("{}: {}", a.name, attr_type(a.ty))),
        );
        for link in catalog.links.iter().filter(|l| l.from == decl.name) {
            let LinkEnd::Principal(to) = link.to else {
                continue;
            };
            let (Some(cedar_attr), Some(kind)) = (link.cedar_attr, cedar_kind(to)) else {
                continue;
            };
            attrs.push(match cedar_attr {
                CedarAttr::Owner(name) => format!("{name}?: {kind}"),
                CedarAttr::Role(name) => format!("{name}?: Set<{kind}>"),
            });
        }
        out.push_str(&format!(
            "  entity {} {{ {} }};\n",
            decl.name,
            attrs.join(", ")
        ));
    }
    let principals: Vec<&str> = CALLER_KINDS.iter().filter_map(|k| cedar_kind(*k)).collect();
    out.push_str(
        "  // `context.via` is \"direct\" for a confirmed call too; only `context has confirmed_by` says a person confirmed it.\n",
    );
    for decl in &catalog.operations {
        // `via` and `confirmed_by` first: the base's, never declared by
        // the Operation.
        let context: Vec<String> = [format!("{VIA}: String"), format!("{CONFIRMED_BY}?: Person")]
            .into_iter()
            .chain(
                decl.context
                    .iter()
                    .filter(|a| a.name != VIA && a.name != CONFIRMED_BY)
                    .map(|a| format!("{}: {}", a.name, attr_type(a.ty))),
            )
            .collect();
        let context = format!("{{ {} }}", context.join(", "));
        out.push_str(&format!(
            "  action \"{}\" appliesTo {{ principal: [{}], resource: [{}], context: {context} }};\n",
            decl.name,
            principals.join(", "),
            decl.on,
        ));
    }
    out.push_str("}\n");
    out
}

/// Prefix of the base forbid that keeps an owned view's `view_own` to the
/// rows the caller owns (`base:owner:<rm>.view_own`).
pub const BASE_OWNER_PREFIX: &str = "base:owner:";

/// Parses a base text and validates it against the schema.
fn checked_base(schema: &Schema, text: &str) -> Result<PolicySet, CatalogError> {
    let base = named_policies(text).ok_or_else(|| CatalogError::Schema {
        message: "base policies do not parse".into(),
    })?;
    let validation = Validator::new(schema.clone()).validate(&base, ValidationMode::Strict);
    if !validation.validation_passed() {
        return Err(CatalogError::Schema {
            message: validation
                .validation_errors()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    Ok(base)
}

/// The base policies for a catalog, each with an `@id`: the set of
/// `execute`, or the confirmation set (`confirmation`), which differ only
/// in `base:agents`.
fn base_text(catalog: &Catalog, confirmation: bool) -> String {
    let action = |name: &str| format!("{NAMESPACE}::Action::\"{name}\"");
    let actions = |names: Vec<&str>| names.into_iter().map(action).collect::<Vec<_>>().join(", ");
    let mut out = String::new();

    // One rule per Operation: its permission group.
    for decl in &catalog.operations {
        let Some(group) = catalog.group_of(decl.name) else {
            continue;
        };
        out.push_str(&format!(
            "@id(\"rule:{}\")\npermit(principal in {NAMESPACE}::Group::\"{group}\", action == {}, resource);\n\n",
            decl.name,
            action(decl.name)
        ));
    }

    // An owned view's `view_own` reaches only the rows the caller owns.
    for owned in &catalog.owned_views {
        out.push_str(&format!(
            "@id(\"{BASE_OWNER_PREFIX}{}\")\nforbid(principal, action == {}, resource)\n  unless {{ resource has {attr} && resource.{attr} == principal }};\n\n",
            owned.view_own,
            action(owned.view_own),
            attr = owned.owner_attr
        ));
    }

    // Nothing crosses roots.
    out.push_str(
        "@id(\"base:cross_root\")\nforbid(principal, action, resource)\n  unless { principal.root == resource.root };\n\n",
    );

    // A Contact only reaches what is linked to it.
    out.push_str(&format!(
        "@id(\"base:contacts\")\nforbid(principal is {NAMESPACE}::Contact, action, resource)\n  unless {{ principal in resource.linked_contacts }};\n\n"
    ));

    // Callers outside `callers` (agents are handled by `agents`).
    let mut callers = Vec::new();
    for kind in CALLER_KINDS.iter().filter(|k| **k != PrincipalKind::Agent) {
        let excluded: Vec<&str> = catalog
            .operations
            .iter()
            .filter(|o| !o.callers.contains(kind))
            .map(|o| o.name)
            .collect();
        let (Some(name), false) = (cedar_kind(*kind), excluded.is_empty()) else {
            continue;
        };
        callers.push(format!(
            "(principal is {NAMESPACE}::{name} && action in [{}])",
            actions(excluded)
        ));
    }
    if !callers.is_empty() {
        out.push_str(&format!(
            "@id(\"base:callers\")\nforbid(principal, action, resource)\n  when {{ {} }};\n\n",
            callers.join("\n    || ")
        ));
    }

    // Agents only on `agents: allow`; through a confirmation, also on
    // `agents: confirm`. Exhaustive: a new `Agents` is decided here.
    let not_for_agents: Vec<&str> = catalog
        .operations
        .iter()
        .filter(|o| match o.agents {
            Agents::Allow => false,
            Agents::Confirm => !confirmation,
            Agents::Never => true,
        })
        .map(|o| o.name)
        .collect();
    if !not_for_agents.is_empty() {
        out.push_str(&format!(
            "@id(\"base:agents\")\nforbid(principal is {NAMESPACE}::Agent, action in [{}], resource);\n\n",
            actions(not_for_agents)
        ));
    }

    // Never sensitive: agents, integrations, the system.
    let sensitive: Vec<&str> = catalog
        .operations
        .iter()
        .filter(|o| o.sensitive)
        .map(|o| o.name)
        .collect();
    if !sensitive.is_empty() {
        let kinds: Vec<String> = NEVER_SENSITIVE
            .iter()
            .filter_map(|k| cedar_kind(*k))
            .map(|k| format!("principal is {NAMESPACE}::{k}"))
            .collect();
        out.push_str(&format!(
            "@id(\"base:sensitive\")\nforbid(principal, action in [{}], resource)\n  when {{ {} }};\n",
            actions(sensitive),
            kinds.join(" || ")
        ));
    }
    out
}

/// Parses policies and renames each to its `@id` annotation.
fn named_policies(text: &str) -> Option<PolicySet> {
    let parsed = PolicySet::from_str(text).ok()?;
    let renamed: Option<Vec<_>> = parsed
        .policies()
        .map(|p| p.annotation("id").map(|id| p.new_id(PolicyId::new(id))))
        .collect();
    PolicySet::from_policies(renamed?).ok()
}

/// Whether a policy's conditions read `resource` at all.
fn reads_resource(json: &Json) -> bool {
    match json {
        Json::Object(map) => {
            map.get("Var").is_some_and(|var| var == "resource") || map.values().any(reads_resource)
        }
        Json::Array(items) => items.iter().any(reads_resource),
        _ => false,
    }
}

/// Whether a condition puts the resource itself on either side of `in`,
/// or on the left of `is ... in` (`principal in resource.attr` is fine: an
/// attribute). Objects have neither parents nor children in Cedar.
fn puts_resource_in(json: &Json) -> bool {
    match json {
        Json::Object(map) => {
            let side_of = |op: &str, side: &str| {
                map.get(op)
                    .and_then(|node| node.get(side))
                    .is_some_and(bare_resource)
            };
            let is_in = map.get("is").is_some_and(|node| node.get("in").is_some());
            side_of("in", "left")
                || side_of("in", "right")
                || (is_in && side_of("is", "left"))
                || map.values().any(puts_resource_in)
        }
        Json::Array(items) => items.iter().any(puts_resource_in),
        _ => false,
    }
}

/// Whether an expression holds the resource itself, not only an attribute
/// of it (`resource.x`, `resource has x`).
fn bare_resource(json: &Json) -> bool {
    match json {
        Json::Object(map) => {
            if map.get("Var").is_some_and(|var| var == "resource") {
                return true;
            }
            map.iter()
                .any(|(key, value)| match (key.as_str(), value.get("left")) {
                    (".", Some(left)) | ("has", Some(left)) => {
                        left.get("Var").is_none_or(|var| var != "resource") && bare_resource(left)
                    }
                    _ => bare_resource(value),
                })
        }
        Json::Array(items) => items.iter().any(bare_resource),
        _ => false,
    }
}

/// Whether a condition reads a context attribute (`context.x`).
fn reads_context(json: &Json) -> bool {
    match json {
        Json::Object(map) => {
            let here = map
                .get(".")
                .and_then(|dot| dot.get("left"))
                .and_then(|left| left.get("Var"))
                .is_some_and(|var| var == "context");
            here || map.values().any(reads_context)
        }
        Json::Array(items) => items.iter().any(reads_context),
        _ => false,
    }
}

/// The first attribute a policy reads that root policies may not, while
/// collecting into `read` the resource attributes it does read. Allowed:
/// `context.*`, and `access`/`cedar_attr` attributes read directly on
/// `resource`.
fn forbidden_attr(
    json: &Json,
    allowed: &BTreeSet<&str>,
    read: &mut BTreeSet<String>,
) -> Option<String> {
    match json {
        Json::Object(map) => {
            for key in [".", "has"] {
                let Some(Json::Object(access)) = map.get(key) else {
                    continue;
                };
                let attr = access
                    .get("attr")
                    .and_then(Json::as_str)
                    .unwrap_or_default();
                let var = access
                    .get("left")
                    .and_then(|l| l.get("Var"))
                    .and_then(Json::as_str);
                match var {
                    Some("context") => {}
                    Some("resource") if allowed.contains(attr) => {
                        read.insert(attr.to_owned());
                    }
                    _ => return Some(attr.to_owned()),
                }
            }
            map.values()
                .find_map(|value| forbidden_attr(value, allowed, read))
        }
        Json::Array(items) => items
            .iter()
            .find_map(|value| forbidden_attr(value, allowed, read)),
        _ => None,
    }
}

/// The first role or group entity type a policy mentions, anywhere: scope
/// constraints, literals or type tests.
fn names_role_or_group(json: &Json) -> Option<String> {
    let reserved = [
        format!("{NAMESPACE}::Role"),
        format!("{NAMESPACE}::Group"),
        format!("{NAMESPACE}::Grant"),
    ];
    match json {
        Json::String(text) if reserved.contains(text) => Some(text.clone()),
        Json::Object(map) => map.values().find_map(names_role_or_group),
        Json::Array(items) => items.iter().find_map(names_role_or_group),
        _ => None,
    }
}

const fn cedar_kind(kind: PrincipalKind) -> Option<&'static str> {
    match kind {
        PrincipalKind::Person => Some("Person"),
        PrincipalKind::Agent => Some("Agent"),
        PrincipalKind::Integration => Some("Integration"),
        PrincipalKind::Contact => Some("Contact"),
        PrincipalKind::System => Some("System"),
        PrincipalKind::External => None,
    }
}

const fn attr_type(ty: AttrType) -> &'static str {
    match ty {
        AttrType::Bool => "Bool",
        AttrType::Long => "Long",
        AttrType::Text => "String",
    }
}

fn root_id(root: RootId) -> String {
    format!("{:032x}", root.raw())
}

/// Entity ids carry the root, so equal ids in two roots never meet.
fn entity_id(root: RootId, id: u128) -> String {
    format!("{:032x}/{id:032x}", root.raw())
}

fn uid(type_name: &str, id: &str) -> Option<EntityUid> {
    let type_name = EntityTypeName::from_str(&format!("{NAMESPACE}::{type_name}")).ok()?;
    Some(EntityUid::from_type_name_and_id(
        type_name,
        EntityId::new(id),
    ))
}

fn entity_ref(type_name: &str, id: &str) -> Json {
    json!({ "__entity": { "type": format!("{NAMESPACE}::{type_name}"), "id": id } })
}

fn entity(type_name: &str, id: &str, attrs: Json, parents: &[Json]) -> Json {
    let parents: Vec<Json> = parents
        .iter()
        .filter_map(|p| p.get("__entity").cloned())
        .collect();
    json!({
        "uid": { "type": format!("{NAMESPACE}::{type_name}"), "id": id },
        "attrs": attrs,
        "parents": parents,
    })
}

fn value_json(value: &Value, root: RootId) -> Option<Json> {
    Some(match value {
        Value::Bool(b) => json!(b),
        Value::Long(n) => json!(n),
        Value::Text(t) => json!(t),
        Value::Principal(p) => entity_ref(cedar_kind(p.kind)?, &entity_id(root, p.id)),
        Value::Principals(set) => Json::Array(
            set.iter()
                .map(|p| Some(entity_ref(cedar_kind(p.kind)?, &entity_id(root, p.id))))
                .collect::<Option<Vec<_>>>()?,
        ),
    })
}

/// `set`'s forbids over a permit of everything (`None`: it cannot be built).
fn forbids_over_everything(set: &PolicySet, keep: impl Fn(&str) -> bool) -> Option<PolicySet> {
    let mut forbids = PolicySet::new();
    for policy in set.policies() {
        if policy.effect() == cedar_policy::Effect::Forbid && keep(policy.id().as_ref()) {
            forbids.add(policy.clone()).ok()?;
        }
    }
    let everything = cedar_policy::Policy::parse(
        Some(PolicyId::new("forbids:allow")),
        "permit(principal, action, resource);",
    )
    .ok()?;
    forbids.add(everything).ok()?;
    Some(forbids)
}
