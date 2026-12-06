//! Typed identifiers.
//!
//! Every identifier carries the root (tenant) it belongs to. Comparing or
//! linking identifiers from different roots is a checked error, never a silent
//! success.

use core::fmt;

/// Identifier of a root (a tenant). Nothing crosses roots implicitly.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RootId(u128);

impl RootId {
    /// Builds a root id from its raw value.
    pub const fn from_raw(raw: u128) -> Self {
        Self(raw)
    }

    /// Raw value, for storage.
    pub const fn raw(self) -> u128 {
        self.0
    }
}

impl fmt::Debug for RootId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RootId({:032x})", self.0)
    }
}

/// Identifier of an Object, always scoped to its root.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId {
    root: RootId,
    local: u128,
}

impl ObjectId {
    /// Builds an object id inside a root.
    pub const fn new(root: RootId, local: u128) -> Self {
        Self { root, local }
    }

    /// The root this object belongs to.
    pub const fn root(self) -> RootId {
        self.root
    }

    /// Raw value inside the root, for storage.
    pub const fn local(self) -> u128 {
        self.local
    }
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjectId({:032x}/{:032x})", self.root.0, self.local)
    }
}

/// Error returned when two identifiers belong to different roots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrossRoot {
    /// Root of the first identifier.
    pub left: RootId,
    /// Root of the second identifier.
    pub right: RootId,
}

impl fmt::Display for CrossRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "identifiers belong to different roots")
    }
}

impl std::error::Error for CrossRoot {}

/// The two ends of a Link. Can only be built when both ends share a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LinkEnds {
    from: ObjectId,
    to: ObjectId,
}

impl LinkEnds {
    /// Builds the ends of a Link, refusing ends from different roots.
    pub fn new(from: ObjectId, to: ObjectId) -> Result<Self, CrossRoot> {
        if from.root != to.root {
            return Err(CrossRoot {
                left: from.root,
                right: to.root,
            });
        }
        Ok(Self { from, to })
    }

    /// Origin of the Link.
    pub const fn from(self) -> ObjectId {
        self.from
    }

    /// Destination of the Link.
    pub const fn to(self) -> ObjectId {
        self.to
    }

    /// Root shared by both ends.
    pub const fn root(self) -> RootId {
        self.from.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_inside_one_root_is_allowed() {
        let root = RootId::from_raw(1);
        let ends = LinkEnds::new(ObjectId::new(root, 10), ObjectId::new(root, 20));
        assert_eq!(ends.map(LinkEnds::root), Ok(root));
    }

    #[test]
    fn link_across_roots_is_refused() {
        let a = ObjectId::new(RootId::from_raw(1), 10);
        let b = ObjectId::new(RootId::from_raw(2), 10);
        assert_eq!(
            LinkEnds::new(a, b),
            Err(CrossRoot {
                left: RootId::from_raw(1),
                right: RootId::from_raw(2),
            })
        );
    }

    #[test]
    fn same_local_id_in_different_roots_is_a_different_object() {
        let a = ObjectId::new(RootId::from_raw(1), 10);
        let b = ObjectId::new(RootId::from_raw(2), 10);
        assert_ne!(a, b);
    }
}
