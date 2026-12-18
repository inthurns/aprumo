//! Who wrote each value (design §4, §5; plan 0.3, R4).
//!
//! Every attribute of an Object keeps, next to its value, the provenance of
//! its last write: its [`Origin`], its authors (the principals the value
//! came from, up to [`MAX_AUTHORS`], then [`Authors::Many`]) and who wrote
//! it. A Link keeps the same for its `to`.
//!
//! What `apply` sets says where the value came from, through [`Given`]:
//! - [`Input<T>`]: a field of the Operation's input, authored by whoever
//!   called;
//! - [`Authored<T>`]: a value read with `view().with_authors()`, which keeps
//!   the authors of the Object it was read from;
//! - a plain `T` (a literal, `format!`, `to_string`, a sum): derived, whose
//!   authors are the caller's together with the authors of every Object
//!   the Operation read. A derived value is never cleaner than what was
//!   read.
//!
//! Only the base builds an [`Input<T>`] or an [`Authored<T>`]: neither has
//! a public constructor, and `clone` keeps the wrapper.

use std::collections::BTreeSet;
use std::ops::Deref;

use serde_json::{Value as Json, json};

use crate::event::Origin;
use crate::money::{Money, MoneyDelta, Qty, QtyDelta};
use crate::principal::{Principal, PrincipalKind};
use crate::wire::{parse_uuid, uuid_text};

/// Most authors a value keeps by name; past it, [`Authors::Many`], which
/// counts as untrusted everywhere.
pub const MAX_AUTHORS: usize = 16;

/// The authors of a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authors {
    /// These principals, at most [`MAX_AUTHORS`].
    Listed(BTreeSet<Principal>),
    /// Too many to keep, or not known (written before provenance existed,
    /// or its Event erased): untrusted.
    Many,
}

impl Authors {
    /// One author.
    pub fn one(principal: Principal) -> Self {
        Self::Listed(BTreeSet::from([principal]))
    }

    /// Adds `principal`, becoming [`Authors::Many`] past [`MAX_AUTHORS`].
    pub fn insert(&mut self, principal: Principal) {
        let Self::Listed(set) = self else {
            return;
        };
        set.insert(principal);
        if set.len() > MAX_AUTHORS {
            *self = Self::Many;
        }
    }

    /// Adds every author of `other`; with [`Authors::Many`] on either side,
    /// the result is `Many`.
    pub fn extend(&mut self, other: &Self) {
        let Self::Listed(theirs) = other else {
            *self = Self::Many;
            return;
        };
        for principal in theirs {
            self.insert(*principal);
        }
    }

    /// Whether `principal` is the only author.
    pub fn is_only(&self, principal: Principal) -> bool {
        matches!(self, Self::Listed(set) if set.len() == 1 && set.contains(&principal))
    }

    /// The count a read shows: `"2"`, or `"many"` (never the ids).
    pub fn count_text(&self) -> String {
        match self {
            Self::Listed(set) => set.len().to_string(),
            Self::Many => MANY.to_owned(),
        }
    }
}

/// How [`Authors::Many`] is written, stored and shown.
const MANY: &str = "many";

/// Where the last write of an attribute (or a Link) came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    /// How it was written.
    pub origin: Origin,
    /// Whose value it is.
    pub authors: Authors,
    /// Who wrote it (the actor of the write); `None` when not known.
    pub by: Option<Principal>,
}

impl Provenance {
    /// The provenance of a value written before provenance existed:
    /// `direct`, authors not known.
    pub fn unknown() -> Self {
        Self {
            origin: Origin::Direct,
            authors: Authors::Many,
            by: None,
        }
    }

    /// Storage form in `objects.attr_meta` and `links.provenance`.
    pub fn to_json(&self) -> Json {
        let authors = match &self.authors {
            Authors::Listed(set) => {
                json!(set.iter().map(|p| principal_text(*p)).collect::<Vec<_>>())
            }
            Authors::Many => json!(MANY),
        };
        let mut out = json!({ "origin": self.origin.as_str(), "authors": authors });
        if let (Some(by), Some(map)) = (self.by, out.as_object_mut()) {
            map.insert("by".to_owned(), json!(principal_text(by)));
        }
        out
    }

    /// Reads the storage form back; `None` when it is not one.
    pub fn from_json(json: &Json) -> Option<Self> {
        let origin = Origin::parse(json.get("origin")?.as_str()?)?;
        let authors = match json.get("authors")? {
            Json::String(text) if text == MANY => Authors::Many,
            Json::Array(items) => {
                let mut set = BTreeSet::new();
                for item in items {
                    set.insert(parse_principal(item.as_str()?)?);
                }
                if set.len() > MAX_AUTHORS {
                    return None;
                }
                Authors::Listed(set)
            }
            _ => return None,
        };
        let by = match json.get("by") {
            None => None,
            Some(by) => Some(parse_principal(by.as_str()?)?),
        };
        Some(Self {
            origin,
            authors,
            by,
        })
    }

    /// Whether a read shows it: when not `direct`, or when its authors are
    /// not exactly who wrote it.
    pub fn shown(&self) -> bool {
        let own = self.by.is_some_and(|by| self.authors.is_only(by));
        self.origin != Origin::Direct || !own
    }

    /// What a read shows: the origin and the count of authors, never who.
    pub fn public_json(&self) -> Json {
        json!({ "origin": self.origin.as_str(), "authors": self.authors.count_text() })
    }
}

/// Domain of [`system_author`].
const SYSTEM_AUTHOR_DOMAIN: &[u8] = b"aprumo/system-author/v1";

/// Who the base writes as, for the provenance of what a `system` handler
/// with this `owner` writes (review R4-1): one author per owner role, so
/// that what the base wrote for one role is never trusted by a handler of
/// another. Never the base's own principal, which no handler is an author
/// as. Derived from the role's name (SHA-256, domain
/// `aprumo/system-author/v1`).
pub fn system_author(owner: &str) -> Principal {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(SYSTEM_AUTHOR_DOMAIN);
    hasher.update([0]);
    hasher.update(owner.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    for (byte, from) in bytes.iter_mut().zip(digest.iter()) {
        *byte = *from;
    }
    Principal {
        kind: PrincipalKind::System,
        id: u128::from_be_bytes(bytes),
    }
}

/// `<kind>:<uuid>`, how a principal is stored in provenance.
pub fn principal_text(principal: Principal) -> String {
    format!("{}:{}", principal.kind.as_str(), uuid_text(principal.id))
}

/// Reads [`principal_text`] back.
pub fn parse_principal(text: &str) -> Option<Principal> {
    let (kind, id) = text.split_once(':')?;
    Some(Principal {
        kind: PrincipalKind::parse(kind)?,
        id: parse_uuid(id)?,
    })
}

/// Where a value `apply` sets came from (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A literal or a value computed in `apply`.
    Derived,
    /// A field of the Operation's input.
    Input,
    /// A value read with its authors.
    Authored(Authors),
}

/// A field of an Operation's input, as `apply` and `check` see it: authored
/// by whoever called. Reads as `T` (`Deref`, comparisons with `T`); a
/// setter given it records the caller as the author. Only the base builds
/// one.
#[derive(Clone, Copy, Debug, Hash)]
pub struct Input<T>(T);

impl<T> Input<T> {
    /// Built by the code `define_operation!` generates only.
    #[doc(hidden)]
    pub fn __aprumo_given(value: T) -> Self {
        Self(value)
    }
}

impl<T> Deref for Input<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: PartialEq> PartialEq<T> for Input<T> {
    fn eq(&self, other: &T) -> bool {
        self.0 == *other
    }
}

impl<T: std::fmt::Display> std::fmt::Display for Input<T> {
    /// As the value: what `format!` makes of it is derived (a plain `T`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: PartialOrd> PartialOrd<T> for Input<T> {
    fn partial_cmp(&self, other: &T) -> Option<std::cmp::Ordering> {
        self.0.partial_cmp(other)
    }
}

/// A value read from an Object together with its authors (from
/// `view().with_authors()`). Reads as `T`; `clone` keeps the authors, and a
/// setter given it records them. Anything made from it (`to_string`,
/// `format!`) is a plain, derived value. Only the base builds one.
#[derive(Clone, Debug)]
pub struct Authored<T> {
    value: T,
    authors: Authors,
}

impl<T> Authored<T> {
    /// Built by the code `define_type!` generates only.
    #[doc(hidden)]
    pub fn __aprumo_read(value: T, authors: Authors) -> Self {
        Self { value, authors }
    }

    /// How many authors it has: `"2"` or `"many"`, never who.
    pub fn author_count(&self) -> String {
        self.authors.count_text()
    }
}

impl<T> Deref for Authored<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: PartialEq> PartialEq<T> for Authored<T> {
    fn eq(&self, other: &T) -> bool {
        self.value == *other
    }
}

mod sealed {
    /// Implemented only in this crate: nothing else passes for a value
    /// with a source.
    pub trait Sealed {}
}

/// What a setter (and an action) of `apply` takes for a value of type `T`:
/// `T` itself (derived), [`Input<T>`] or [`Authored<T>`]. Sealed.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be written as a `{T}`",
    note = "a setter takes the value itself, an input field (`input.x`, cloned) or a value read with `view().with_authors()`"
)]
pub trait Given<T>: sealed::Sealed {
    /// The value and where it came from.
    fn given(self) -> (T, Source);
}

macro_rules! given {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl Given<$ty> for $ty {
            fn given(self) -> ($ty, Source) {
                (self, Source::Derived)
            }
        }
        impl sealed::Sealed for Input<$ty> {}
        impl Given<$ty> for Input<$ty> {
            fn given(self) -> ($ty, Source) {
                (self.0, Source::Input)
            }
        }
        impl sealed::Sealed for Authored<$ty> {}
        impl Given<$ty> for Authored<$ty> {
            fn given(self) -> ($ty, Source) {
                (self.value, Source::Authored(self.authors))
            }
        }
    )*};
}
given!(String, bool, i64, Money, Qty, MoneyDelta, QtyDelta);

/// What a named write of `apply` takes (`src.debit(...)`): for an action,
/// anything [`Given`] its delta; for an Operation written through, its
/// input struct (whose values count as derived).
pub trait WriteArg<A> {
    /// The argument and where it came from.
    fn split(self) -> (A, Source);
}

impl<A, G: Given<A>> WriteArg<A> for G {
    fn split(self) -> (A, Source) {
        self.given()
    }
}

impl sealed::Sealed for &str {}
impl Given<String> for &str {
    fn given(self) -> (String, Source) {
        (self.to_owned(), Source::Derived)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn person(id: u128) -> Principal {
        Principal {
            kind: PrincipalKind::Person,
            id,
        }
    }

    #[test]
    fn stored_form_reads_back() {
        let provenance = Provenance {
            origin: Origin::ByAgent,
            authors: Authors::Listed(BTreeSet::from([person(1), person(2)])),
            by: Some(person(3)),
        };
        assert_eq!(
            Provenance::from_json(&provenance.to_json()),
            Some(provenance)
        );
        let many = Provenance::unknown();
        assert_eq!(Provenance::from_json(&many.to_json()), Some(many));
    }

    #[test]
    fn a_value_by_its_own_writer_is_not_shown() {
        let own = Provenance {
            origin: Origin::Direct,
            authors: Authors::one(person(1)),
            by: Some(person(1)),
        };
        assert!(!own.shown());
        let copied = Provenance {
            by: Some(person(2)),
            ..own.clone()
        };
        assert!(copied.shown());
        assert!(Provenance::unknown().shown());
    }
}
