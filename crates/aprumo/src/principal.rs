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
