//! The Event chain (design §1.4).
//!
//! Events of a root form a hash chain:
//!
//! `hash_n = SHA-256(domain ‖ hash_{n-1} ‖ header_n ‖ fields_n)`
//!
//! The header carries the format version, root, sequence, type, actor (with
//! `on_behalf_of`) and origin. Each field contributes its salted
//! [`Commitment`] and the authors of its value, never the value itself. Value and salt are stored apart and can be erased together;
//! the chain stays verifiable as long as every missing value is on the signed
//! erasure list. Verification checks structure only: it never needs a value.
//!
//! Everything is encoded canonically (fixed-width integers, length-prefixed
//! strings, fields and authors in sorted order), so a given Event has exactly
//! one encoding.
// Refs: B4.

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::Signature;
pub use ed25519_dalek::{SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::commitment::{Commitment, Salt};
use crate::id::RootId;
use crate::principal::{Actor, Principal};

/// Domain of the chain hash. The version changes with the encoding.
const CHAIN_DOMAIN: &str = "aprumo/event-chain/v1";
/// Domain of the hash that starts each root's chain.
const GENESIS_DOMAIN: &str = "aprumo/event-chain/v1/genesis";
/// Domain of the message signed for each erasure.
const ERASURE_DOMAIN: &str = "aprumo/erasure/v1";

/// How the content of an Event came to be (design §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    /// Written by the actor directly.
    Direct,
    /// Written by an agent (confirmed or not).
    ByAgent,
    /// Written by the base (handlers, jobs).
    System,
    /// Imported from a Blob.
    Imported,
}

impl Origin {
    /// Stable name, used in storage.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::ByAgent => "by_agent",
            Self::System => "system",
            Self::Imported => "imported",
        }
    }

    /// Parses the stable name.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "direct" => Some(Self::Direct),
            "by_agent" => Some(Self::ByAgent),
            "system" => Some(Self::System),
            "imported" => Some(Self::Imported),
            _ => None,
        }
    }

    const fn tag(self) -> u8 {
        match self {
            Self::Direct => 1,
            Self::ByAgent => 2,
            Self::System => 3,
            Self::Imported => 4,
        }
    }
}

/// Version of the Event format this code writes and verifies. Stored with
/// every Event and covered by its hash.
pub const FORMAT_VERSION: u16 = 1;

/// Header of an Event: everything but the fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// Format the Event was written in.
    pub format_version: u16,
    /// Root the Event belongs to.
    pub root: RootId,
    /// Position in the root's chain, starting at 1.
    pub seq: u64,
    /// Event type, e.g. `account.opened`.
    pub kind: String,
    /// Who caused it, and on whose behalf.
    pub actor: Actor,
    /// How its content came to be.
    pub origin: Origin,
    /// For an Event about one Object or Link written by an Operation: the
    /// sequence of that Operation's Event. `None` for an Operation's Event.
    pub cause: Option<u64>,
}

/// What the chain holds for one field: the commitment to its value and the
/// authors of that value (design §5: provenance is per author, per value).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldCommitment {
    /// Commitment to the value.
    pub commitment: Commitment,
    /// Authors of the value, sorted and without repeats.
    pub authors: BTreeSet<Principal>,
}

/// A link of the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChainHash([u8; 32]);

impl ChainHash {
    /// The hash every root's chain starts from (the "previous" of Event 1).
    pub fn genesis(root: RootId) -> Self {
        let mut out = Encoder::new(GENESIS_DOMAIN);
        out.u128(root.raw());
        Self(out.digest())
    }

    /// Rebuilds a hash read from storage.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Bytes, for storage.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Computes the hash of an Event from the previous hash, its header and what
/// it holds for each field.
pub fn chain_hash(
    prev: &ChainHash,
    header: &Header,
    fields: &BTreeMap<String, FieldCommitment>,
) -> ChainHash {
    let mut out = Encoder::new(CHAIN_DOMAIN);
    out.raw(&prev.0);
    out.u16(header.format_version);
    out.u128(header.root.raw());
    out.u64(header.seq);
    out.text(&header.kind);
    out.principal(&header.actor.principal);
    match header.actor.on_behalf_of {
        None => out.u8(0),
        Some(delegator) => {
            out.u8(delegator.tag());
            out.u128(delegator.id());
        }
    }
    out.u8(header.origin.tag());
    match header.cause {
        None => out.u8(0),
        Some(seq) => {
            out.u8(1);
            out.u64(seq);
        }
    }
    out.len(fields.len());
    for (field, entry) in fields {
        out.text(field);
        out.raw(entry.commitment.as_bytes());
        out.len(entry.authors.len());
        for author in &entry.authors {
            out.principal(author);
        }
    }
    ChainHash(out.digest())
}

/// Domain of a field's commitment: binds it to the Event type and field.
/// The type's length is part of it, so no type/field pair can spell another.
pub fn field_domain(kind: &str, field: &str) -> String {
    format!("aprumo/event/v1/{}/{kind}/{field}", kind.len())
}

/// A field value about to be appended, with its authors.
#[derive(Clone, Debug)]
pub struct DraftField {
    /// Value in clear.
    pub value: Vec<u8>,
    /// Authors of the value.
    pub authors: BTreeSet<Principal>,
}

/// An Event about to be appended: header data and field values in clear.
#[derive(Clone, Debug)]
pub struct Draft {
    /// Event type.
    pub kind: String,
    /// Who causes it, and on whose behalf.
    pub actor: Actor,
    /// How its content comes to be.
    pub origin: Origin,
    /// Sequence of the Operation's Event this one follows from, if any.
    pub cause: Option<u64>,
    /// Field values, by field name.
    pub fields: BTreeMap<String, DraftField>,
}

/// A field value with its salt: what goes to redactable storage.
#[derive(Clone, Debug)]
pub struct FieldValue {
    /// Field name.
    pub field: String,
    /// Salt of this occurrence.
    pub salt: Salt,
    /// Value in clear.
    pub value: Vec<u8>,
}

/// A sealed Event: ready to store.
#[derive(Clone, Debug)]
pub struct Sealed {
    /// Header.
    pub header: Header,
    /// Commitment and authors of each field, covered by the chain.
    pub fields: BTreeMap<String, FieldCommitment>,
    /// Values and salts, stored apart and erasable.
    pub values: Vec<FieldValue>,
    /// Hash of this Event in the chain.
    pub hash: ChainHash,
}

/// Seals a draft as Event `seq` of `root`, after `prev`, in the current
/// [`FORMAT_VERSION`]. Every field gets a fresh salt, so the same value in
/// two Events gives unrelated commitments.
pub fn seal(
    draft: Draft,
    root: RootId,
    seq: u64,
    prev: &ChainHash,
) -> Result<Sealed, getrandom::Error> {
    let header = Header {
        format_version: FORMAT_VERSION,
        root,
        seq,
        kind: draft.kind,
        actor: draft.actor,
        origin: draft.origin,
        cause: draft.cause,
    };
    let mut fields = BTreeMap::new();
    let mut values = Vec::with_capacity(draft.fields.len());
    for (field, DraftField { value, authors }) in draft.fields {
        let salt = Salt::generate()?;
        let commitment = Commitment::new(&field_domain(&header.kind, &field), &salt, &value);
        fields.insert(
            field.clone(),
            FieldCommitment {
                commitment,
                authors,
            },
        );
        values.push(FieldValue { field, salt, value });
    }
    let hash = chain_hash(prev, &header, &fields);
    Ok(Sealed {
        header,
        fields,
        values,
        hash,
    })
}

/// An erasure of one field of one Event, as entered on the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Erasure {
    /// Root of the Event.
    pub root: RootId,
    /// Sequence of the Event.
    pub seq: u64,
    /// Field erased.
    pub field: String,
    /// Commitment of the erased value, binding the entry to that occurrence.
    pub commitment: Commitment,
}

impl Erasure {
    fn message(&self) -> Vec<u8> {
        let mut out = Encoder::new(ERASURE_DOMAIN);
        out.u128(self.root.raw());
        out.u64(self.seq);
        out.text(&self.field);
        out.raw(self.commitment.as_bytes());
        out.bytes
    }

    /// Signs the entry. Must happen before the value is erased.
    pub fn sign(self, key: &SigningKey) -> SignedErasure {
        let signature = ed25519_dalek::Signer::sign(key, &self.message());
        SignedErasure {
            public_key: key.verifying_key().to_bytes(),
            signature: signature.to_bytes(),
            erasure: self,
        }
    }
}

/// An entry of the signed erasure list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedErasure {
    /// The entry.
    pub erasure: Erasure,
    /// Ed25519 public key of the signer.
    pub public_key: [u8; 32],
    /// Ed25519 signature over the entry.
    pub signature: [u8; 64],
}

impl SignedErasure {
    /// True when signed, under strict verification, by one of `trusted`.
    fn is_valid(&self, trusted: &[VerifyingKey]) -> bool {
        let Ok(key) = VerifyingKey::from_bytes(&self.public_key) else {
            return false;
        };
        if !trusted.contains(&key) {
            return false;
        }
        let signature = Signature::from_bytes(&self.signature);
        key.verify_strict(&self.erasure.message(), &signature)
            .is_ok()
    }
}

/// An Event as read back from storage, for verification.
#[derive(Clone, Debug)]
pub struct Recorded {
    /// Header.
    pub header: Header,
    /// Commitment and authors of each field.
    pub fields: BTreeMap<String, FieldCommitment>,
    /// Fields whose value is still stored.
    pub present: BTreeSet<String>,
    /// Hash stored with the Event.
    pub hash: ChainHash,
}

/// What a successful verification vouches for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainHead {
    /// Number of Events verified.
    pub events: u64,
    /// Hash of the last one (genesis when there are none).
    pub hash: ChainHash,
}

/// A broken chain. Each variant names the Event (and field) at fault.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChainError {
    /// The Event was written in a format this code does not verify.
    #[error("event {seq} has unsupported format version {version}")]
    UnsupportedFormat {
        /// Sequence of the Event.
        seq: u64,
        /// Format version found.
        version: u16,
    },
    /// `cause` does not point to an earlier Operation Event (one without
    /// `cause`) of this chain.
    #[error("event {seq} has an invalid cause")]
    BadCause {
        /// Sequence of the Event.
        seq: u64,
    },
    /// An Event of another root showed up in this root's chain.
    #[error("event {seq} belongs to another root")]
    WrongRoot {
        /// Sequence of the Event.
        seq: u64,
    },
    /// The sequence skipped or repeated a number.
    #[error("expected event {expected}, found {found}")]
    Gap {
        /// Sequence expected.
        expected: u64,
        /// Sequence found.
        found: u64,
    },
    /// The stored hash does not match the Event's content and predecessor.
    #[error("event {seq} does not match its hash")]
    HashMismatch {
        /// Sequence of the Event.
        seq: u64,
    },
    /// A value is stored for a field the Event never committed to.
    #[error("event {seq} has a value for uncommitted field {field}")]
    UnknownValue {
        /// Sequence of the Event.
        seq: u64,
        /// Field name.
        field: String,
    },
    /// A value is missing and no erasure entry covers it: the alarm.
    #[error("event {seq} lost field {field} without an erasure entry")]
    UnlistedErasure {
        /// Sequence of the Event.
        seq: u64,
        /// Field name.
        field: String,
    },
    /// An erasure entry has a bad signature or an untrusted signer; the
    /// whole list is refused.
    #[error("erasure entry for event {seq} field {field} is not validly signed")]
    InvalidErasure {
        /// Sequence of the Event.
        seq: u64,
        /// Field name.
        field: String,
    },
    /// An erasure entry names another root; the whole list is refused.
    #[error("erasure entry for event {seq} field {field} belongs to another root")]
    ForeignErasure {
        /// Sequence of the Event.
        seq: u64,
        /// Field name.
        field: String,
    },
    /// The list has two entries for the same field.
    #[error("erasure list has two entries for event {seq} field {field}")]
    DuplicateErasure {
        /// Sequence of the Event.
        seq: u64,
        /// Field name.
        field: String,
    },
    /// The entry covers another value than the one the chain committed to.
    #[error("erasure entry for event {seq} field {field} names another value")]
    ErasureMismatch {
        /// Sequence of the Event.
        seq: u64,
        /// Field name.
        field: String,
    },
}

/// Verifies a root's chain, one Event at a time, in sequence order.
///
/// Missing values are only judged in [`Verifier::finish`], against the
/// erasure list. Read the list after the Events: a value erased while the
/// Events are being read then still finds its entry.
#[derive(Debug)]
pub struct Verifier {
    root: RootId,
    prev: ChainHash,
    next_seq: u64,
    missing: Vec<(u64, String, Commitment)>,
    /// Sequences of the Operation Events seen so far (those without cause).
    operations: BTreeSet<u64>,
}

impl Verifier {
    /// Starts at the genesis of `root`.
    pub fn new(root: RootId) -> Self {
        Self {
            root,
            prev: ChainHash::genesis(root),
            next_seq: 1,
            missing: Vec::new(),
            operations: BTreeSet::new(),
        }
    }

    /// Checks the next Event.
    pub fn push(&mut self, record: &Recorded) -> Result<(), ChainError> {
        let seq = record.header.seq;
        if record.header.format_version != FORMAT_VERSION {
            return Err(ChainError::UnsupportedFormat {
                seq,
                version: record.header.format_version,
            });
        }
        if record.header.root != self.root {
            return Err(ChainError::WrongRoot { seq });
        }
        if seq != self.next_seq {
            return Err(ChainError::Gap {
                expected: self.next_seq,
                found: seq,
            });
        }
        if let Some(field) = record
            .present
            .iter()
            .find(|f| !record.fields.contains_key(*f))
        {
            return Err(ChainError::UnknownValue {
                seq,
                field: field.clone(),
            });
        }
        if chain_hash(&self.prev, &record.header, &record.fields) != record.hash {
            return Err(ChainError::HashMismatch { seq });
        }
        match record.header.cause {
            None => {
                self.operations.insert(seq);
            }
            Some(cause) if self.operations.contains(&cause) => {}
            Some(_) => return Err(ChainError::BadCause { seq }),
        }
        for (field, entry) in &record.fields {
            if !record.present.contains(field) {
                self.missing.push((seq, field.clone(), entry.commitment));
            }
        }
        self.prev = record.hash;
        self.next_seq += 1;
        Ok(())
    }

    /// Checks the erasure list and that it covers every missing value.
    ///
    /// The list is refused as a whole if any entry is unsigned, signed by a
    /// key outside `trusted`, from another root, or duplicated. Since the
    /// list is append-only, such an entry keeps the alarm on until someone
    /// investigates; keys retired after signing entries must stay in
    /// `trusted`. Entries for
    /// values still present, or for Events past the ones pushed, are
    /// accepted: the value may not be erased yet, or the Event may have been
    /// appended after the read.
    pub fn finish(
        self,
        erasures: &[SignedErasure],
        trusted: &[VerifyingKey],
    ) -> Result<ChainHead, ChainError> {
        let mut listed: BTreeMap<(u64, &str), Commitment> = BTreeMap::new();
        for entry in erasures {
            let erasure = &entry.erasure;
            let key = (erasure.seq, erasure.field.as_str());
            if erasure.root != self.root {
                return Err(ChainError::ForeignErasure {
                    seq: erasure.seq,
                    field: erasure.field.clone(),
                });
            }
            if !entry.is_valid(trusted) {
                return Err(ChainError::InvalidErasure {
                    seq: erasure.seq,
                    field: erasure.field.clone(),
                });
            }
            if listed.insert(key, erasure.commitment).is_some() {
                return Err(ChainError::DuplicateErasure {
                    seq: erasure.seq,
                    field: erasure.field.clone(),
                });
            }
        }
        for (seq, field, commitment) in &self.missing {
            match listed.get(&(*seq, field.as_str())) {
                None => {
                    return Err(ChainError::UnlistedErasure {
                        seq: *seq,
                        field: field.clone(),
                    });
                }
                Some(entry) if entry != commitment => {
                    return Err(ChainError::ErasureMismatch {
                        seq: *seq,
                        field: field.clone(),
                    });
                }
                Some(_) => {}
            }
        }
        Ok(ChainHead {
            events: self.next_seq - 1,
            hash: self.prev,
        })
    }
}

/// Canonical encoder: fixed-width big-endian integers, length-prefixed text.
struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    fn new(domain: &str) -> Self {
        let mut out = Self { bytes: Vec::new() };
        out.text(domain);
        out
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.raw(&value.to_be_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.raw(&value.to_be_bytes());
    }

    fn u128(&mut self, value: u128) {
        self.raw(&value.to_be_bytes());
    }

    fn len(&mut self, len: usize) {
        self.u64(len as u64);
    }

    fn text(&mut self, text: &str) {
        self.len(text.len());
        self.raw(text.as_bytes());
    }

    fn principal(&mut self, principal: &Principal) {
        self.u8(principal.kind.tag());
        self.u128(principal.id);
    }

    fn digest(&self) -> [u8; 32] {
        Sha256::digest(&self.bytes).into()
    }
}
