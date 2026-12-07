//! Principals: who acts in a root.
//!
//! Only the identity lives here (kind and id). Authorization over principals
//! comes with the Cedar layer.

/// Kind of principal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PrincipalKind {
    /// A human user.
    Person,
    /// An agent acting for a person or a role.
    Agent,
    /// An external integration (provider connection).
    Integration,
    /// An external contact (customer, supplier) linked to the root.
    Contact,
    /// The base itself (handlers, jobs).
    System,
    /// The minimal principal for content from outside the root that no
    /// linked Contact vouches for (design §4.1).
    External,
}

impl PrincipalKind {
    /// Stable name, used in storage.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Agent => "agent",
            Self::Integration => "integration",
            Self::Contact => "contact",
            Self::System => "system",
            Self::External => "external",
        }
    }

    /// Parses the stable name.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "person" => Some(Self::Person),
            "agent" => Some(Self::Agent),
            "integration" => Some(Self::Integration),
            "contact" => Some(Self::Contact),
            "system" => Some(Self::System),
            "external" => Some(Self::External),
            _ => None,
        }
    }

    /// Stable one-byte tag, used in the Event chain encoding.
    pub(crate) const fn tag(self) -> u8 {
        match self {
            Self::Person => 1,
            Self::Agent => 2,
            Self::Integration => 3,
            Self::Contact => 4,
            Self::System => 5,
            Self::External => 6,
        }
    }
}

/// A principal of a root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Principal {
    /// Kind of principal.
    pub kind: PrincipalKind,
    /// Identifier inside the root.
    pub id: u128,
}

/// On whose behalf an actor acts: the delegating human, or the role that owns
/// an agent (`define_agent!`) or a `system` handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Delegator {
    /// A person, by id.
    Person(u128),
    /// A role (cargo), by id.
    Role(u128),
}

impl Delegator {
    /// Stable name of the variant, used in storage.
    pub const fn kind_str(self) -> &'static str {
        match self {
            Self::Person(_) => "person",
            Self::Role(_) => "role",
        }
    }

    /// Identifier.
    pub const fn id(self) -> u128 {
        match self {
            Self::Person(id) | Self::Role(id) => id,
        }
    }

    /// Rebuilds from the stable name and id.
    pub fn parse(kind: &str, id: u128) -> Option<Self> {
        match kind {
            "person" => Some(Self::Person(id)),
            "role" => Some(Self::Role(id)),
            _ => None,
        }
    }

    /// Stable one-byte tag, used in the Event chain encoding.
    pub(crate) const fn tag(self) -> u8 {
        match self {
            Self::Person(_) => 1,
            Self::Role(_) => 2,
        }
    }
}

/// Who caused something: a principal, possibly acting for someone else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Actor {
    /// The principal that acted.
    pub principal: Principal,
    /// On whose behalf, when delegated.
    pub on_behalf_of: Option<Delegator>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_names_round_trip() {
        for kind in [
            PrincipalKind::Person,
            PrincipalKind::Agent,
            PrincipalKind::Integration,
            PrincipalKind::Contact,
            PrincipalKind::System,
            PrincipalKind::External,
        ] {
            assert_eq!(PrincipalKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(PrincipalKind::parse("role"), None);

        for delegator in [Delegator::Person(7), Delegator::Role(7)] {
            assert_eq!(
                Delegator::parse(delegator.kind_str(), delegator.id()),
                Some(delegator)
            );
        }
        assert_eq!(Delegator::parse("agent", 7), None);
    }
}
