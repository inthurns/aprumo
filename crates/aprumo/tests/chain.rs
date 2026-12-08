//! Properties of the Event chain (design §1.4, B4).

use std::collections::{BTreeMap, BTreeSet};

use aprumo::commitment::Commitment;
use aprumo::event::{
    ChainError, ChainHash, Draft, DraftField, Erasure, FORMAT_VERSION, Origin, Recorded, Sealed,
    SignedErasure, SigningKey, Verifier, VerifyingKey, chain_hash, field_domain, seal,
};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use proptest::prelude::*;

/// Cases per property. The plan asks for at least 10,000.
const CASES: u32 = 10_000;
/// Cases a property may discard (a tamper that does not apply, e.g. flipping
/// a commitment of an Event without fields) before proptest gives up. The
/// discarded ones do not count toward `CASES`.
const MAX_DISCARDED: u32 = CASES;
const ROOT: RootId = RootId::from_raw(0xa);
const KINDS: [PrincipalKind; 6] = [
    PrincipalKind::Person,
    PrincipalKind::Agent,
    PrincipalKind::Integration,
    PrincipalKind::Contact,
    PrincipalKind::System,
    PrincipalKind::External,
];
const ORIGINS: [Origin; 4] = [
    Origin::Direct,
    Origin::ByAgent,
    Origin::System,
    Origin::Imported,
];

fn key(byte: u8) -> SigningKey {
    SigningKey::from_bytes(&[byte; 32])
}

fn principal() -> impl Strategy<Value = Principal> {
    (0..KINDS.len(), any::<u128>()).prop_map(|(kind, id)| Principal {
        kind: KINDS[kind],
        id,
    })
}

fn delegator() -> impl Strategy<Value = Delegator> {
    (any::<bool>(), any::<u128>()).prop_map(|(role, id)| {
        if role {
            Delegator::Role(id)
        } else {
            Delegator::Person(id)
        }
    })
}

fn draft() -> impl Strategy<Value = Draft> {
    (
        "[a-z]{1,8}\\.[a-z]{1,8}",
        principal(),
        prop::option::of(delegator()),
        0..ORIGINS.len(),
        prop::collection::btree_map(
            "[a-z]{1,6}",
            (
                prop::collection::vec(any::<u8>(), 0..12),
                prop::collection::btree_set(principal(), 0..3),
            ),
            0..4,
        ),
    )
        .prop_map(|(kind, principal, on_behalf_of, origin, fields)| Draft {
            kind,
            actor: Actor {
                principal,
                on_behalf_of,
            },
            origin: ORIGINS[origin],
            cause: None,
            fields: fields
                .into_iter()
                .map(|(name, (value, authors))| (name, DraftField { value, authors }))
                .collect(),
        })
}

/// Seals drafts into a chain and records them as storage would, with every
/// value present.
fn build(drafts: Vec<Draft>) -> Result<Vec<Recorded>, TestCaseError> {
    let mut prev = ChainHash::genesis(ROOT);
    let mut chain = Vec::new();
    let mut last_operation = None;
    for (index, mut draft) in drafts.into_iter().enumerate() {
        let seq = u64::try_from(index).map_err(|e| TestCaseError::fail(e.to_string()))? + 1;
        // Every second Event is caused by the last Operation Event.
        draft.cause = if index % 2 == 1 { last_operation } else { None };
        if draft.cause.is_none() {
            last_operation = Some(seq);
        }
        let sealed =
            seal(draft, ROOT, seq, &prev).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prev = sealed.hash;
        chain.push(recorded(&sealed));
    }
    Ok(chain)
}

fn recorded(sealed: &Sealed) -> Recorded {
    Recorded {
        header: sealed.header.clone(),
        fields: sealed.fields.clone(),
        present: sealed.fields.keys().cloned().collect(),
        hash: sealed.hash,
    }
}

fn verify(
    chain: &[Recorded],
    erasures: &[SignedErasure],
    trusted: &[VerifyingKey],
) -> Result<(), ChainError> {
    let mut verifier = Verifier::new(ROOT);
    for record in chain {
        verifier.push(record)?;
    }
    verifier.finish(erasures, trusted).map(|_| ())
}

/// Ways to tamper with a recorded chain.
#[derive(Debug, Clone)]
enum Tamper {
    FormatVersion {
        event: usize,
        version: u16,
    },
    KindByte {
        event: usize,
        byte: usize,
    },
    ActorKind {
        event: usize,
    },
    ActorId {
        event: usize,
        bit: u32,
    },
    SetOnBehalfOf {
        event: usize,
        delegator: Delegator,
    },
    ClearOnBehalfOf {
        event: usize,
    },
    /// Same id, Person ↔ Role.
    SwitchDelegatorKind {
        event: usize,
    },
    Origin {
        event: usize,
    },
    AddAuthor {
        event: usize,
        author: Principal,
    },
    DropAuthor {
        event: usize,
    },
    ReplaceAuthor {
        event: usize,
        author: Principal,
    },
    /// Moves an author from one field to another of the same Event.
    MoveAuthor {
        event: usize,
    },
    CommitmentByte {
        event: usize,
        byte: usize,
        bit: u8,
    },
    FieldNameByte {
        event: usize,
    },
    DropField {
        event: usize,
    },
    HashByte {
        event: usize,
        byte: usize,
        bit: u8,
    },
    SeqShift {
        event: usize,
    },
    Swap {
        a: usize,
        b: usize,
    },
    Remove {
        event: usize,
    },
    /// Replaces an Event with the same-position Event of another valid chain.
    Splice {
        event: usize,
    },
    SetCause {
        event: usize,
        cause: u64,
    },
    ClearCause {
        event: usize,
    },
}

fn index() -> impl Strategy<Value = usize> {
    any::<prop::sample::Index>().prop_map(|i| i.index(usize::MAX))
}

fn tamper() -> impl Strategy<Value = Tamper> {
    prop_oneof![
        (index(), any::<u16>())
            .prop_map(|(event, version)| Tamper::FormatVersion { event, version }),
        (index(), index()).prop_map(|(event, byte)| Tamper::KindByte { event, byte }),
        index().prop_map(|event| Tamper::ActorKind { event }),
        (index(), 0u32..128).prop_map(|(event, bit)| Tamper::ActorId { event, bit }),
        (index(), delegator())
            .prop_map(|(event, delegator)| Tamper::SetOnBehalfOf { event, delegator }),
        index().prop_map(|event| Tamper::ClearOnBehalfOf { event }),
        index().prop_map(|event| Tamper::SwitchDelegatorKind { event }),
        index().prop_map(|event| Tamper::Origin { event }),
        (index(), principal()).prop_map(|(event, author)| Tamper::AddAuthor { event, author }),
        index().prop_map(|event| Tamper::DropAuthor { event }),
        (index(), principal()).prop_map(|(event, author)| Tamper::ReplaceAuthor { event, author }),
        index().prop_map(|event| Tamper::MoveAuthor { event }),
        (index(), 0usize..32, 0u8..8).prop_map(|(event, byte, bit)| Tamper::CommitmentByte {
            event,
            byte,
            bit
        }),
        index().prop_map(|event| Tamper::FieldNameByte { event }),
        index().prop_map(|event| Tamper::DropField { event }),
        (index(), 0usize..32, 0u8..8).prop_map(|(event, byte, bit)| Tamper::HashByte {
            event,
            byte,
            bit
        }),
        index().prop_map(|event| Tamper::SeqShift { event }),
        (index(), index()).prop_map(|(a, b)| Tamper::Swap { a, b }),
        index().prop_map(|event| Tamper::Remove { event }),
        index().prop_map(|event| Tamper::Splice { event }),
        (index(), 1u64..10).prop_map(|(event, cause)| Tamper::SetCause { event, cause }),
        index().prop_map(|event| Tamper::ClearCause { event }),
    ]
}

/// Authors of the first field of a record, if it has one.
fn first_authors(record: &mut Recorded) -> Option<&mut BTreeSet<Principal>> {
    record.fields.values_mut().next().map(|f| &mut f.authors)
}

/// Applies the tamper. Returns false when it does not apply (e.g. an event
/// without fields has no commitment to flip, swapping identical events).
fn apply(chain: &mut Vec<Recorded>, other: &[Recorded], tamper: &Tamper) -> bool {
    let n = chain.len();
    match *tamper {
        Tamper::FormatVersion { event, version } => {
            let header = &mut chain[event % n].header;
            if header.format_version == version {
                return false;
            }
            header.format_version = version;
            true
        }
        Tamper::KindByte { event, byte } => {
            let header = &mut chain[event % n].header;
            let mut bytes = header.kind.clone().into_bytes();
            let at = byte % bytes.len();
            bytes[at] = if bytes[at] == b'z' {
                b'a'
            } else {
                bytes[at] + 1
            };
            header.kind = String::from_utf8_lossy(&bytes).into_owned();
            true
        }
        Tamper::ActorKind { event } => {
            let principal = &mut chain[event % n].header.actor.principal;
            principal.kind = if principal.kind == PrincipalKind::Person {
                PrincipalKind::Agent
            } else {
                PrincipalKind::Person
            };
            true
        }
        Tamper::ActorId { event, bit } => {
            chain[event % n].header.actor.principal.id ^= 1u128 << bit;
            true
        }
        Tamper::SetOnBehalfOf { event, delegator } => {
            let on_behalf_of = &mut chain[event % n].header.actor.on_behalf_of;
            if *on_behalf_of == Some(delegator) {
                return false;
            }
            *on_behalf_of = Some(delegator);
            true
        }
        Tamper::ClearOnBehalfOf { event } => {
            chain[event % n].header.actor.on_behalf_of.take().is_some()
        }
        Tamper::SwitchDelegatorKind { event } => {
            let on_behalf_of = &mut chain[event % n].header.actor.on_behalf_of;
            *on_behalf_of = match *on_behalf_of {
                None => return false,
                Some(Delegator::Person(id)) => Some(Delegator::Role(id)),
                Some(Delegator::Role(id)) => Some(Delegator::Person(id)),
            };
            true
        }
        Tamper::Origin { event } => {
            let origin = &mut chain[event % n].header.origin;
            *origin = if *origin == Origin::Direct {
                Origin::ByAgent
            } else {
                Origin::Direct
            };
            true
        }
        Tamper::AddAuthor { event, author } => {
            first_authors(&mut chain[event % n]).is_some_and(|authors| authors.insert(author))
        }
        Tamper::DropAuthor { event } => first_authors(&mut chain[event % n])
            .is_some_and(|authors| authors.pop_first().is_some()),
        Tamper::ReplaceAuthor { event, author } => {
            let Some(authors) = first_authors(&mut chain[event % n]) else {
                return false;
            };
            if authors.contains(&author) || authors.pop_first().is_none() {
                return false;
            }
            authors.insert(author)
        }
        Tamper::MoveAuthor { event } => {
            let mut fields = chain[event % n].fields.values_mut();
            let (Some(from), Some(to)) = (fields.next(), fields.next()) else {
                return false;
            };
            let Some(author) = from.authors.pop_first() else {
                return false;
            };
            to.authors.insert(author)
        }
        Tamper::CommitmentByte { event, byte, bit } => {
            let Some(entry) = chain[event % n].fields.values_mut().next() else {
                return false;
            };
            let mut bytes = *entry.commitment.as_bytes();
            bytes[byte] ^= 1 << bit;
            entry.commitment = Commitment::from_bytes(bytes);
            true
        }
        Tamper::FieldNameByte { event } => {
            let record = &mut chain[event % n];
            let Some(field) = record.fields.keys().next().cloned() else {
                return false;
            };
            let renamed = format!("{field}x");
            if record.fields.contains_key(&renamed) {
                return false;
            }
            if let Some(entry) = record.fields.remove(&field) {
                record.fields.insert(renamed.clone(), entry);
            }
            if record.present.remove(&field) {
                record.present.insert(renamed);
            }
            true
        }
        Tamper::DropField { event } => {
            let record = &mut chain[event % n];
            let Some(field) = record.fields.keys().next().cloned() else {
                return false;
            };
            record.fields.remove(&field);
            record.present.remove(&field);
            true
        }
        Tamper::HashByte { event, byte, bit } => {
            let record = &mut chain[event % n];
            let mut bytes = *record.hash.as_bytes();
            bytes[byte] ^= 1 << bit;
            record.hash = ChainHash::from_bytes(bytes);
            true
        }
        Tamper::SeqShift { event } => {
            chain[event % n].header.seq += 1;
            true
        }
        Tamper::Swap { a, b } => {
            let (a, b) = (a % n, b % n);
            if a == b {
                return false;
            }
            chain.swap(a, b);
            true
        }
        Tamper::Remove { event } => {
            // Removing the last event is a truncation: only the anchor (B4)
            // can see it, so it is not part of this property.
            let at = event % n;
            if at == n - 1 {
                return false;
            }
            chain.remove(at);
            true
        }
        Tamper::SetCause { event, cause } => {
            let header = &mut chain[event % n].header;
            if header.cause == Some(cause) {
                return false;
            }
            header.cause = Some(cause);
            true
        }
        Tamper::ClearCause { event } => chain[event % n].header.cause.take().is_some(),
        Tamper::Splice { event } => {
            // Splicing the last Event is a truncation plus an append: only
            // the anchor (B4) can see it.
            let at = event % n;
            if at == n - 1 || other[at].hash == chain[at].hash {
                return false;
            }
            chain[at] = other[at].clone();
            true
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        max_global_rejects: MAX_DISCARDED,
        ..ProptestConfig::default()
    })]

    /// Any change to the format version, any header field (on_behalf_of
    /// included), any field's commitment or authors, the stored hash or the
    /// order is detected.
    #[test]
    fn any_tampering_is_detected(
        drafts in prop::collection::vec(draft(), 1..8),
        other_drafts in prop::collection::vec(draft(), 8),
        tamper in tamper(),
    ) {
        let mut chain = build(drafts)?;
        let other = build(other_drafts)?;
        prop_assert_eq!(verify(&chain, &[], &[]), Ok(()));
        prop_assume!(apply(&mut chain, &other, &tamper));
        prop_assert!(verify(&chain, &[], &[]).is_err(), "undetected: {:?}", tamper);
    }

    /// Erasing values that are on the signed list keeps the chain valid.
    #[test]
    fn listed_erasures_keep_the_chain_valid(
        drafts in prop::collection::vec(draft(), 1..8),
        picks in prop::collection::vec(any::<bool>(), 0..32),
    ) {
        let mut chain = build(drafts)?;
        let signer = key(1);
        let mut erasures = Vec::new();
        let mut pick = picks.into_iter().cycle();
        for record in &mut chain {
            for (field, entry) in &record.fields {
                if !pick.next().unwrap_or(false) {
                    continue;
                }
                record.present.remove(field);
                erasures.push(
                    Erasure {
                        root: ROOT,
                        seq: record.header.seq,
                        field: field.clone(),
                        commitment: entry.commitment,
                    }
                    .sign(&signer),
                );
            }
        }
        prop_assume!(!erasures.is_empty());
        prop_assert_eq!(verify(&chain, &erasures, &[signer.verifying_key()]), Ok(()));
    }

    /// A value missing without a list entry is reported as exactly that
    /// Event and field.
    #[test]
    fn unlisted_erasure_names_the_event_and_field(
        drafts in prop::collection::vec(draft(), 1..8),
        which in any::<prop::sample::Index>(),
    ) {
        let mut chain = build(drafts)?;
        let fields: Vec<(usize, String)> = chain
            .iter()
            .enumerate()
            .flat_map(|(i, r)| r.fields.keys().map(move |f| (i, f.clone())))
            .collect();
        prop_assume!(!fields.is_empty());
        let (event, field) = fields[which.index(fields.len())].clone();
        chain[event].present.remove(&field);
        let seq = chain[event].header.seq;
        prop_assert_eq!(verify(&chain, &[], &[]), Err(ChainError::UnlistedErasure { seq, field }));
    }
}

fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

fn national_id_draft() -> Draft {
    Draft {
        kind: "person.registered".into(),
        actor: Actor {
            principal: person(7),
            on_behalf_of: None,
        },
        origin: Origin::Direct,
        cause: None,
        fields: BTreeMap::from([(
            "national_id".to_string(),
            DraftField {
                value: b"12345678900".to_vec(),
                authors: BTreeSet::from([person(7)]),
            },
        )]),
    }
}

fn one_event_chain() -> Result<(Vec<Recorded>, Erasure), Box<dyn std::error::Error>> {
    let sealed = seal(national_id_draft(), ROOT, 1, &ChainHash::genesis(ROOT))?;
    let mut record = recorded(&sealed);
    record.present.clear();
    let erasure = Erasure {
        root: ROOT,
        seq: 1,
        field: "national_id".into(),
        commitment: sealed.fields["national_id"].commitment,
    };
    Ok((vec![record], erasure))
}

#[test]
fn list_with_an_invalid_signature_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let (chain, erasure) = one_event_chain()?;
    let signer = key(1);
    let trusted = [signer.verifying_key()];
    let good = erasure.clone().sign(&signer);
    assert_eq!(
        verify(&chain, std::slice::from_ref(&good), &trusted),
        Ok(())
    );

    let mut forged = good.clone();
    forged.signature[0] ^= 1;
    assert_eq!(
        verify(&chain, &[forged], &trusted),
        Err(ChainError::InvalidErasure {
            seq: 1,
            field: "national_id".into()
        })
    );

    // Signed by a key nobody trusts.
    let rogue = erasure.clone().sign(&key(2));
    assert_eq!(
        verify(&chain, &[rogue], &trusted),
        Err(ChainError::InvalidErasure {
            seq: 1,
            field: "national_id".into()
        })
    );

    // A valid signature over another commitment does not cover this value.
    let other = Erasure {
        commitment: Commitment::from_bytes([9; 32]),
        ..erasure
    }
    .sign(&signer);
    assert_eq!(
        verify(&chain, &[other], &trusted),
        Err(ChainError::ErasureMismatch {
            seq: 1,
            field: "national_id".into()
        })
    );
    Ok(())
}

#[test]
fn erasure_of_another_root_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let (chain, erasure) = one_event_chain()?;
    let signer = key(1);
    let foreign = Erasure {
        root: RootId::from_raw(0xb),
        ..erasure
    }
    .sign(&signer);
    assert_eq!(
        verify(&chain, &[foreign], &[signer.verifying_key()]),
        Err(ChainError::ForeignErasure {
            seq: 1,
            field: "national_id".into()
        })
    );
    Ok(())
}

#[test]
fn same_value_in_two_events_gives_unrelated_commitments() -> Result<(), Box<dyn std::error::Error>>
{
    let first = seal(national_id_draft(), ROOT, 1, &ChainHash::genesis(ROOT))?;
    let second = seal(national_id_draft(), ROOT, 2, &first.hash)?;
    assert_ne!(
        first.fields["national_id"].commitment,
        second.fields["national_id"].commitment
    );
    assert_ne!(
        first.values[0].salt.as_bytes(),
        second.values[0].salt.as_bytes()
    );
    Ok(())
}

#[test]
fn unknown_format_version_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let (mut chain, _) = one_event_chain()?;
    chain[0].present = chain[0].fields.keys().cloned().collect();
    chain[0].header.format_version = FORMAT_VERSION + 1;
    assert_eq!(
        verify(&chain, &[], &[]),
        Err(ChainError::UnsupportedFormat {
            seq: 1,
            version: FORMAT_VERSION + 1
        })
    );
    Ok(())
}

#[test]
fn chain_head_reports_the_last_event() -> Result<(), Box<dyn std::error::Error>> {
    let (mut chain, _) = one_event_chain()?;
    chain[0].present = chain[0].fields.keys().cloned().collect();
    let mut verifier = Verifier::new(ROOT);
    verifier.push(&chain[0])?;
    let head = verifier.finish(&[], &[])?;
    assert_eq!(head.events, 1);
    assert_eq!(head.hash, chain[0].hash);
    Ok(())
}

#[test]
fn duplicate_entry_refuses_the_list() -> Result<(), Box<dyn std::error::Error>> {
    let (chain, erasure) = one_event_chain()?;
    let signer = key(1);
    let entry = erasure.sign(&signer);
    assert_eq!(
        verify(&chain, &[entry.clone(), entry], &[signer.verifying_key()]),
        Err(ChainError::DuplicateErasure {
            seq: 1,
            field: "national_id".into()
        })
    );
    Ok(())
}

#[test]
fn signature_with_non_canonical_s_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    // Order of the Ed25519 group, little-endian. Adding it to S gives a
    // second encoding of the same signature (malleability).
    const L: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
        0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];
    let (chain, erasure) = one_event_chain()?;
    let signer = key(1);
    let mut entry = erasure.sign(&signer);
    let mut carry = 0u16;
    for (byte, l) in entry.signature[32..].iter_mut().zip(L) {
        let sum = u16::from(*byte) + u16::from(l) + carry;
        *byte = sum.to_le_bytes()[0];
        carry = sum >> 8;
    }
    assert_eq!(
        verify(&chain, &[entry], &[signer.verifying_key()]),
        Err(ChainError::InvalidErasure {
            seq: 1,
            field: "national_id".into()
        })
    );
    Ok(())
}

#[test]
fn field_domain_is_unambiguous() {
    assert_ne!(field_domain("a/b", "c"), field_domain("a", "b/c"));
}

#[test]
fn the_hash_covers_the_format_version() -> Result<(), Box<dyn std::error::Error>> {
    // verify refuses unknown versions before hashing; this checks the hash
    // itself also binds the version, for when a second version exists.
    let prev = ChainHash::genesis(ROOT);
    let sealed = seal(national_id_draft(), ROOT, 1, &prev)?;
    let mut other = sealed.header.clone();
    other.format_version = FORMAT_VERSION + 1;
    assert_ne!(
        chain_hash(&prev, &sealed.header, &sealed.fields),
        chain_hash(&prev, &other, &sealed.fields)
    );
    Ok(())
}

#[test]
fn cause_must_point_to_an_earlier_operation_event() -> Result<(), Box<dyn std::error::Error>> {
    // The third Event names the second as cause, but the second is itself
    // caused (not an Operation Event): the hash matches, the rule does not.
    let first = seal(national_id_draft(), ROOT, 1, &ChainHash::genesis(ROOT))?;
    let mut caused = national_id_draft();
    caused.cause = Some(1);
    let second = seal(caused, ROOT, 2, &first.hash)?;
    let mut bad = national_id_draft();
    bad.cause = Some(2);
    let third = seal(bad, ROOT, 3, &second.hash)?;
    let chain: Vec<Recorded> = [&first, &second, &third]
        .into_iter()
        .map(recorded)
        .collect();
    assert_eq!(verify(&chain[..2], &[], &[]), Ok(()));
    assert_eq!(
        verify(&chain, &[], &[]),
        Err(ChainError::BadCause { seq: 3 })
    );
    Ok(())
}
