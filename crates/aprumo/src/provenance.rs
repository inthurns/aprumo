//! Who wrote each value (design §4, §5).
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
//! Only the base builds an [`Authored<T>`] (from the Object as loaded), and
//! `clone` keeps the wrapper. What a setter records is a claim
//! ([`Source`]), opaque and sealed: the executor holds an input field as
//! the caller's, and a read value as its authors', only when the value
//! written is the one the claim names; anything else counts as derived.
// Refs: plan 0.3; R4.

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
/// with this `owner` writes: one author per owner role, so
/// that what the base wrote for one role is never trusted by a handler of
/// another. Never the base's own principal, which no handler is an author
/// as. Derived from the role's name (SHA-256, domain
/// `aprumo/system-author/v1`).
// Refs: review R4-1.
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

/// Where a value `apply` sets says it came from (see the module docs):
/// what the setter or named write recorded. Opaque: only the base's own
/// wrappers ([`Input<T>`], [`Authored<T>`]) say anything but "derived",
/// and the executor believes them only when the value is the one the
/// claim names (the input field, or the attribute it loaded with
/// `read`); otherwise the value counts as derived. Sealed with
/// [`WriteArg`] and [`Given`], so no code of the app can pair a value
/// with a claim of its choosing.
// Refs: 0.3 R5, the condition of review R4 for the 0.3 tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source(Claim);

/// What a [`Source`] claims, as the executor reads it. Non-exhaustive: a
/// claim the executor does not know is derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Claim {
    /// A literal or a value computed in `apply`: never cleaner than the
    /// caller and everything the Operation read.
    Derived,
    /// The value of input field `field` of the Operation.
    Input {
        /// The field, as declared.
        field: &'static str,
    },
    /// The value of attribute `attr` of Object `object`, as loaded.
    Read {
        /// The Object it was read from.
        object: u128,
        /// The attribute.
        attr: &'static str,
    },
}

impl Source {
    /// A derived value: the only claim anyone may make.
    pub const fn derived() -> Self {
        Self(Claim::Derived)
    }

    /// What it claims.
    pub fn claim(&self) -> Claim {
        self.0
    }
}

/// A field of an Operation's input, as `apply` and `check` see it: authored
/// by whoever called. Reads as `T` (`Deref`, comparisons with `T`); a
/// setter given it records the caller as the author, and the executor
/// holds that only when the value is the one the input has in the field
/// it names (a wrapper made up around another value counts as derived).
#[derive(Clone, Copy, Debug, Hash)]
pub struct Input<T> {
    value: T,
    field: &'static str,
}

impl<T> Input<T> {
    /// Built by the code `define_operation!` generates only, for input
    /// field `field` (any other wrapper counts as derived: see [`Input`]).
    #[doc(hidden)]
    pub fn __aprumo_given(field: &'static str, value: T) -> Self {
        Self { value, field }
    }
}

impl<T> Deref for Input<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: PartialEq> PartialEq<T> for Input<T> {
    fn eq(&self, other: &T) -> bool {
        self.value == *other
    }
}

impl<T: std::fmt::Display> std::fmt::Display for Input<T> {
    /// As the value: what `format!` makes of it is derived (a plain `T`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.value.fmt(f)
    }
}

impl<T: PartialOrd> PartialOrd<T> for Input<T> {
    fn partial_cmp(&self, other: &T) -> Option<std::cmp::Ordering> {
        self.value.partial_cmp(other)
    }
}

/// A value read from an Object together with its authors (from
/// `view().with_authors()`). Reads as `T`; `clone` keeps the authors, and a
/// setter given it records them. Anything made from it (`to_string`,
/// `format!`) is a plain, derived value. Only the base builds one
/// ([`crate::run::Loaded::authored`]), and the executor records its
/// authors only for the value of the attribute it names, as loaded.
#[derive(Clone, Debug)]
pub struct Authored<T> {
    value: T,
    authors: Authors,
    object: u128,
    attr: &'static str,
}

impl<T> Authored<T> {
    /// Attribute `attr` of Object `object`, with `authors`.
    pub(crate) fn read(value: T, authors: Authors, object: u128, attr: &'static str) -> Self {
        Self {
            value,
            authors,
            object,
            attr,
        }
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
    /// Implemented only in this crate, per argument type: nothing else
    /// passes for the argument of a named write.
    pub trait SealedArg<A> {}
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

/// What a named write of `apply` takes (`src.debit(...)`): for an action,
/// its delta (itself, an input field or a value read with its authors);
/// for an Operation written through, its input struct (whose values count
/// as derived). Sealed: the app cannot add a type of its own.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be the argument of this write",
    note = "an action takes its delta (a value, an input field such as `input.amount`), an Operation written through takes its input struct"
)]
pub trait WriteArg<A>: sealed::SealedArg<A> {
    /// The argument and where it came from.
    fn split(self) -> (A, Source);
}

impl<I: crate::run::Input> sealed::SealedArg<I> for I {}
impl<I: crate::run::Input> WriteArg<I> for I {
    fn split(self) -> (I, Source) {
        (self, Source::derived())
    }
}

// Each type a setter or an action takes, by itself (derived) and as an
// input field.
macro_rules! given {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl Given<$ty> for $ty {
            fn given(self) -> ($ty, Source) {
                (self, Source::derived())
            }
        }
        impl sealed::Sealed for Input<$ty> {}
        impl Given<$ty> for Input<$ty> {
            fn given(self) -> ($ty, Source) {
                (self.value, Source(Claim::Input { field: self.field }))
            }
        }
        impl sealed::SealedArg<$ty> for $ty {}
        impl WriteArg<$ty> for $ty {
            fn split(self) -> ($ty, Source) {
                self.given()
            }
        }
        impl sealed::SealedArg<$ty> for Input<$ty> {}
        impl WriteArg<$ty> for Input<$ty> {
            fn split(self) -> ($ty, Source) {
                self.given()
            }
        }
    )*};
}
given!(String, bool, i64, Money, Qty, MoneyDelta, QtyDelta);

// Each type an attribute is stored as ([`Stored`]), also as read with its
// authors. A delta is never stored: no `Authored<MoneyDelta>`.
macro_rules! authored {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for Authored<$ty> {}
        impl Given<$ty> for Authored<$ty> {
            fn given(self) -> ($ty, Source) {
                let claim = Claim::Read { object: self.object, attr: self.attr };
                (self.value, Source(claim))
            }
        }
        impl sealed::SealedArg<$ty> for Authored<$ty> {}
        impl WriteArg<$ty> for Authored<$ty> {
            fn split(self) -> ($ty, Source) {
                self.given()
            }
        }
    )*};
}
authored!(String, bool, i64, Money, Qty);

impl sealed::Sealed for &str {}
impl Given<String> for &str {
    fn given(self) -> (String, Source) {
        (self.to_owned(), Source::derived())
    }
}
impl sealed::SealedArg<String> for &str {}
impl WriteArg<String> for &str {
    fn split(self) -> (String, Source) {
        self.given()
    }
}

/// A type an attribute is stored as, read back by
/// [`crate::run::Loaded::authored`]. Sealed.
pub trait Stored: Sized + sealed::Sealed {
    /// The value, if `value` is one of this type.
    fn from_stored(value: &crate::run::Value) -> Option<Self>;
}

impl Stored for String {
    fn from_stored(value: &crate::run::Value) -> Option<Self> {
        match value {
            crate::run::Value::Text(text) => Some(text.clone()),
            _ => None,
        }
    }
}
impl Stored for bool {
    fn from_stored(value: &crate::run::Value) -> Option<Self> {
        match value {
            crate::run::Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
}
impl Stored for i64 {
    fn from_stored(value: &crate::run::Value) -> Option<Self> {
        match value {
            crate::run::Value::Int(n) => Some(*n),
            _ => None,
        }
    }
}
impl Stored for Money {
    fn from_stored(value: &crate::run::Value) -> Option<Self> {
        match value {
            crate::run::Value::Money(m) => Some(*m),
            _ => None,
        }
    }
}
impl Stored for Qty {
    fn from_stored(value: &crate::run::Value) -> Option<Self> {
        match value {
            crate::run::Value::Qty(q) => Some(*q),
            _ => None,
        }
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
