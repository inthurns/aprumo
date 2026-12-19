//! What an app declares: types, Links that feed authorization, Operations,
//! permission groups and roles.
//!
//! The declaration macros will generate a [`Catalog`]; until then it is
//! written by hand. [`Catalog::check`] refuses inconsistent catalogs and
//! warns about unused groups.

use std::collections::{BTreeMap, BTreeSet};

use crate::principal::PrincipalKind;

/// Names the base reserves in the authorization schema.
pub const RESERVED_NAMES: [&str; 9] = [
    "Root",
    "Group",
    "Role",
    "Person",
    "Agent",
    "Integration",
    "Contact",
    "System",
    "External",
];

/// Attribute names the base puts on every resource. Root policies cannot
/// read them.
pub const BASE_ATTRIBUTES: [&str; 2] = ["root", "linked_contacts"];

/// Type of an attribute visible to authorization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrType {
    /// `true` or `false`.
    Bool,
    /// 64-bit signed integer.
    Long,
    /// Text.
    Text,
}

/// An attribute visible to authorization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    /// Name.
    pub name: &'static str,
    /// Type.
    pub ty: AttrType,
}

/// A type of Object and its `access` attributes (usable in root policies).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeDecl {
    /// Type name, e.g. `Account`.
    pub name: &'static str,
    /// Attributes marked `access`.
    pub access: Vec<Attr>,
}

/// How a Link to a principal shows up in authorization (`cedar_attr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CedarAttr {
    /// `owner(name)`: the resource gets attribute `name`, one principal.
    Owner(&'static str),
    /// `role(name)`: the resource gets attribute `name`, a set of principals.
    Role(&'static str),
}

impl CedarAttr {
    /// Attribute name on the resource.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Owner(name) | Self::Role(name) => name,
        }
    }
}

/// Kind of Link (design §3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// `parent` (structural).
    Parent,
    /// `member_of` (structural).
    MemberOf,
    /// `grant(groups)` (structural): gives permission groups on the subtree
    /// of `from`.
    Grant,
    /// `ref`.
    Ref,
}

/// What a Link points to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkEnd {
    /// An Object type.
    Type(&'static str),
    /// A principal.
    Principal(PrincipalKind),
}

/// Which end of a Link a requirement is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkSide {
    /// `from`.
    From,
    /// `to`.
    To,
}

/// `requires: op(side)`: creating or removing the Link needs Operation `op`
/// of the type at that end (e.g. `edit(from)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Requirement {
    /// Short Operation name.
    pub operation: &'static str,
    /// End it applies to.
    pub side: LinkSide,
}

/// A Link between an Object type and an Object type or principal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkDecl {
    /// Link name, e.g. `Holder`.
    pub name: &'static str,
    /// Object type it starts from.
    pub from: &'static str,
    /// What it points to.
    pub to: LinkEnd,
    /// Kind.
    pub kind: LinkKind,
    /// Groups a `grant` Link gives (empty for other kinds).
    pub grants: Vec<&'static str>,
    /// Operations required to create or remove it.
    pub requires: Vec<Requirement>,
    /// Attribute it becomes in authorization, if any (Links to principals).
    pub cedar_attr: Option<CedarAttr>,
}

/// What an agent may do with an Operation (`agents:` of
/// `define_operation!`; omitted is `never`).
///
/// Not `#[non_exhaustive]`: the design closes the set, and a `match` with a
/// wildcard would be a place to fail open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agents {
    /// `agents: never`: no agent runs it.
    Never,
    /// `agents: allow`: an agent runs it, within its delegation.
    Allow,
    /// `agents: confirm`: an agent's call waits for a person to confirm it
    /// (the executor's `propose`); a plain call by an agent is denied.
    Confirm,
}

/// An Operation, as far as authorization is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationDecl {
    /// Name, e.g. `transfer.make`.
    pub name: &'static str,
    /// Object type it runs on.
    pub on: &'static str,
    /// Principal kinds that may call it (agents are governed by `agents`).
    pub callers: Vec<PrincipalKind>,
    /// What an agent may do with it.
    pub agents: Agents,
    /// `sensitive: true`.
    pub sensitive: bool,
    /// Context the caller passes, usable in root policies.
    pub context: Vec<Attr>,
}

/// A permission group: the rule of each Operation in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupDecl {
    /// Name.
    pub name: &'static str,
    /// Operations it allows. Each Operation is in exactly one group.
    pub operations: Vec<&'static str>,
}

/// A role (cargo): a set of permission groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleDecl {
    /// Name.
    pub name: &'static str,
    /// Groups it includes.
    pub groups: Vec<&'static str>,
}

/// Everything an app declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// Object types.
    pub types: Vec<TypeDecl>,
    /// Links to principals.
    pub links: Vec<LinkDecl>,
    /// Operations.
    pub operations: Vec<OperationDecl>,
    /// Permission groups.
    pub groups: Vec<GroupDecl>,
    /// Roles.
    pub roles: Vec<RoleDecl>,
    /// The two actions of each read model `scope: owner(<Link>)`.
    pub owned_views: Vec<OwnedViewDecl>,
    /// The `<rm>.view` of every read model `scope: aggregate(...)`:
    /// root policies never permit it, and forbid it only unconditionally
    /// on the resource.
    // Refs: L4.
    pub aggregate_views: Vec<&'static str>,
}

/// The two actions of a read model `scope: owner(<Link>)`:
/// `view_own` for the rows the caller owns (its group, and the base
/// forbids it on any other row), `view` for a manager (its group, by a role
/// or a grant). Root policies never `permit` either, and a root policy that
/// names one names both (a `forbid` always holds on both paths).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedViewDecl {
    /// `<rm>.view_own`.
    pub view_own: &'static str,
    /// `<rm>.view`.
    pub view: &'static str,
    /// The Object type listed.
    pub on: &'static str,
    /// The `cedar_attr: owner(...)` attribute that names the owner.
    pub owner_attr: &'static str,
}

/// A catalog that cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CatalogError {
    /// Two declarations share a name.
    #[error("`{name}` is declared twice")]
    Duplicate {
        /// The name.
        name: String,
    },
    /// A name the base reserves.
    #[error("`{name}` is reserved by the base")]
    Reserved {
        /// The name.
        name: String,
    },
    /// A reference to an undeclared type.
    #[error("unknown type `{name}`")]
    UnknownType {
        /// The name.
        name: String,
    },
    /// A reference to an undeclared Operation.
    #[error("unknown operation `{name}`")]
    UnknownOperation {
        /// The name.
        name: String,
    },
    /// A reference to an undeclared group.
    #[error("unknown group `{name}`")]
    UnknownGroup {
        /// The name.
        name: String,
    },
    /// An Operation in no group: it would never run.
    #[error("operation `{operation}` has no rule (it is in no group)")]
    NoRule {
        /// The Operation.
        operation: String,
    },
    /// An Operation in more than one group.
    #[error("operation `{operation}` is in more than one group")]
    SeveralRules {
        /// The Operation.
        operation: String,
    },
    /// A caller kind that cannot call Operations (agents use `agents`).
    #[error("operation `{operation}` lists `{kind}` as caller")]
    InvalidCaller {
        /// The Operation.
        operation: String,
        /// The kind.
        kind: &'static str,
    },
    /// Cedar refuses the generated schema or base policies (e.g. a name that
    /// is not a valid Cedar identifier).
    #[error("generated authorization schema refused: {message}")]
    Schema {
        /// Cedar's message.
        message: String,
    },
    /// A Link that cannot be: `cedar_attr` to a non-principal, `grant`
    /// without groups or of an unknown group, an unknown end type.
    #[error("link `{link}` is inconsistent: {reason}")]
    InvalidLink {
        /// The Link.
        link: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// A read model `scope: owner(...)` whose owner attribute is no
    /// `cedar_attr: owner` Link from its type.
    #[error(
        "read model `{view}`: no `cedar_attr: owner(\"{owner_attr}\")` Link from `{on}` in the catalog"
    )]
    OwnedViewWithoutOwner {
        /// The read model's `<rm>.view`.
        view: String,
        /// The type it lists.
        on: String,
        /// The owner attribute it names.
        owner_attr: String,
    },
    /// The group of an owned view's `view_own` is given by a `grant` Link,
    /// or holds another action (the owner's group comes by a role only and
    /// shows only the owner's rows).
    #[error(
        "read model `{view}`: its own group `{group}` is given by a grant or holds more than owners' views"
    )]
    OwnGroupReach {
        /// The read model's `<rm>.view`.
        view: String,
        /// The group.
        group: String,
    },
    /// Two attributes with the same name on one type, or a base attribute.
    #[error("type `{type_name}` has attribute `{attr}` twice or reserved")]
    AttributeClash {
        /// The type.
        type_name: String,
        /// The attribute.
        attr: String,
    },
}

/// A catalog that works but probably is not what was meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogWarning {
    /// A group no role includes: its Operations can only be reached through
    /// grants or root policies.
    GroupInNoRole {
        /// The group.
        group: String,
    },
}

impl Catalog {
    /// Checks the catalog. Returns warnings when it is usable.
    pub fn check(&self) -> Result<Vec<CatalogWarning>, CatalogError> {
        // 1. Names: unique within their kind, none reserved.
        let mut names = BTreeSet::new();
        for name in self.types.iter().map(|t| t.name) {
            if RESERVED_NAMES.contains(&name) {
                return Err(CatalogError::Reserved { name: name.into() });
            }
            if !names.insert(name) {
                return Err(CatalogError::Duplicate { name: name.into() });
            }
        }
        unique(self.operations.iter().map(|o| o.name))?;
        unique(self.groups.iter().map(|g| g.name))?;
        unique(self.roles.iter().map(|r| r.name))?;
        unique(self.links.iter().map(|l| l.name))?;
        // Every request's context has the base's `via` (`direct` or
        // `handler`, plan 0.3 RV-26) and, on a confirmed call, its
        // `confirmed_by` (plan 0.4): no Operation declares its own.
        for operation in &self.operations {
            let reserved = operation
                .context
                .iter()
                .find(|a| a.name == crate::authz::VIA || a.name == crate::authz::CONFIRMED_BY);
            if let Some(attr) = reserved {
                return Err(CatalogError::Reserved {
                    name: format!("{}: context.{}", operation.name, attr.name),
                });
            }
        }

        // 2. Attributes of each type: access ones plus cedar_attr ones,
        //    unique and never a base attribute.
        let mut attrs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for decl in &self.types {
            attrs.insert(decl.name, BTreeSet::new());
        }

        let cedar_attrs = self
            .links
            .iter()
            .filter_map(|l| l.cedar_attr.map(|a| (l.from, a.name())));
        let access = self
            .types
            .iter()
            .flat_map(|t| t.access.iter().map(move |a| (t.name, a.name)));
        for (type_name, attr) in access.chain(cedar_attrs) {
            let Some(set) = attrs.get_mut(type_name) else {
                return Err(CatalogError::UnknownType {
                    name: type_name.into(),
                });
            };
            if BASE_ATTRIBUTES.contains(&attr) || !set.insert(attr) {
                return Err(CatalogError::AttributeClash {
                    type_name: type_name.into(),
                    attr: attr.into(),
                });
            }
        }

        // 3. Operations: known type, valid callers.
        for decl in &self.operations {
            if !names.contains(decl.on) {
                return Err(CatalogError::UnknownType {
                    name: decl.on.into(),
                });
            }
            if let Some(kind) = decl
                .callers
                .iter()
                .find(|k| matches!(k, PrincipalKind::Agent | PrincipalKind::External))
            {
                return Err(CatalogError::InvalidCaller {
                    operation: decl.name.into(),
                    kind: kind.as_str(),
                });
            }
        }

        // 3b. Links: known types, cedar_attr only to principals, grants of
        //     known groups.
        for link in &self.links {
            if !names.contains(link.from) {
                return Err(CatalogError::UnknownType {
                    name: link.from.into(),
                });
            }
            if let LinkEnd::Type(to) = link.to
                && !names.contains(to)
            {
                return Err(CatalogError::UnknownType { name: to.into() });
            }
            let invalid = |reason| CatalogError::InvalidLink {
                link: link.name.into(),
                reason,
            };
            if link.cedar_attr.is_some() && !matches!(link.to, LinkEnd::Principal(_)) {
                return Err(invalid("cedar_attr needs a principal at `to`"));
            }
            if (link.kind == LinkKind::Grant) == link.grants.is_empty() {
                return Err(invalid("grant names its groups, and only grant does"));
            }
            if link
                .grants
                .iter()
                .any(|g| !self.groups.iter().any(|d| d.name == *g))
            {
                return Err(invalid("grant of an unknown group"));
            }
        }

        // 4. One rule per Operation: exactly one group.
        let mut rule_of: BTreeMap<&str, usize> = BTreeMap::new();
        for group in &self.groups {
            for operation in &group.operations {
                if !self.operations.iter().any(|o| o.name == *operation) {
                    return Err(CatalogError::UnknownOperation {
                        name: (*operation).into(),
                    });
                }
                *rule_of.entry(operation).or_default() += 1;
            }
        }
        for decl in &self.operations {
            match rule_of.get(decl.name) {
                None => {
                    return Err(CatalogError::NoRule {
                        operation: decl.name.into(),
                    });
                }
                Some(1) => {}
                Some(_) => {
                    return Err(CatalogError::SeveralRules {
                        operation: decl.name.into(),
                    });
                }
            }
        }

        // 5. Roles reference known groups; unused groups are a warning.
        let mut used = BTreeSet::new();
        for role in &self.roles {
            for group in &role.groups {
                if !self.groups.iter().any(|g| g.name == *group) {
                    return Err(CatalogError::UnknownGroup {
                        name: (*group).into(),
                    });
                }
                used.insert(*group);
            }
        }

        // 6. Owned views: both actions are Operations on the type, and the
        // owner attribute is a `cedar_attr: owner` of a Link from it.
        for owned in &self.owned_views {
            for action in [owned.view_own, owned.view] {
                let on_type = self
                    .operations
                    .iter()
                    .any(|o| o.name == action && o.on == owned.on);
                if !on_type {
                    return Err(CatalogError::UnknownOperation {
                        name: action.into(),
                    });
                }
            }
            let owner = self.links.iter().any(|l| {
                l.from == owned.on
                    && matches!(l.cedar_attr, Some(CedarAttr::Owner(a)) if a == owned.owner_attr)
            });
            if !owner {
                return Err(CatalogError::OwnedViewWithoutOwner {
                    view: owned.view.into(),
                    on: owned.on.into(),
                    owner_attr: owned.owner_attr.into(),
                });
            }
            // The owner's group (D-0020): by a role only, and holding
            // nothing but owners' views (never a manager's `view`).
            let own_groups = self
                .groups
                .iter()
                .filter(|g| g.operations.contains(&owned.view_own));
            for group in own_groups {
                let granted = self.links.iter().any(|l| l.grants.contains(&group.name));
                let only_own = group
                    .operations
                    .iter()
                    .all(|a| self.owned_views.iter().any(|o| o.view_own == *a));
                if granted || !only_own {
                    return Err(CatalogError::OwnGroupReach {
                        view: owned.view.into(),
                        group: group.name.into(),
                    });
                }
            }
        }

        Ok(self
            .groups
            .iter()
            .filter(|g| !used.contains(g.name))
            .map(|g| CatalogWarning::GroupInNoRole {
                group: g.name.into(),
            })
            .collect())
    }

    /// The group (rule) of an Operation.
    pub fn group_of(&self, operation: &str) -> Option<&'static str> {
        self.groups
            .iter()
            .find(|g| g.operations.contains(&operation))
            .map(|g| g.name)
    }

    /// Groups a role includes; empty for an unknown role.
    pub fn groups_of_role(&self, role: &str) -> Vec<&'static str> {
        self.roles
            .iter()
            .find(|r| r.name == role)
            .map(|r| r.groups.clone())
            .unwrap_or_default()
    }
}

fn unique<'a>(names: impl Iterator<Item = &'a str>) -> Result<(), CatalogError> {
    let mut seen = BTreeSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(CatalogError::Duplicate { name: name.into() });
        }
    }
    Ok(())
}
