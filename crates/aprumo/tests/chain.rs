//! Properties of the Event chain (design §1.4, B4).

use std::collections::{BTreeMap, BTreeSet};

use aprumo::commitment::Commitment;
use aprumo::event::{
    ChainError, ChainHash, Draft, Erasure, Origin, Provenance, Recorded, Sealed, SignedErasure,
    SigningKey, Verifier, VerifyingKey, field_domain, seal,
};
use aprumo::id::RootId;
use aprumo::principal::{Principal, PrincipalKind};
use proptest::prelude::*;

/// Cases per property. The plan asks for at least 10,000.
const CASES: u32 = 10_000;
/// Cases a property may discard (a tamper that does not apply, e.g. flipping
/// a commitment of an Event without fields) before proptest gives up. The
/// discarded ones do not count toward `CASES`.
const MAX_DISCARDED: u32 = CASES;
const ROOT: RootId = RootId::from_raw(0xa);

fn key(byte: u8) -> SigningKey {
    SigningKey::from_bytes(&[byte; 32])
}

fn principal() -> impl Strategy<Value = Principal> {
    (0u8..5, any::<u128>()).prop_map(|(kind, id)| Principal {
        kind: [
            PrincipalKind::Person,
            PrincipalKind::Agent,
            PrincipalKind::Integration,
            PrincipalKind::Contact,
            PrincipalKind::System,
        ][usize::from(kind)],
        id,
    })
}

fn draft() -> impl Strategy<Value = Draft> {
    (
        "[a-z]{1,8}\\.[a-z]{1,8}",
        principal(),
        0u8..4,
        prop::collection::btree_set(principal(), 0..3),
        prop::collection::btree_map(
            "[a-z]{1,6}",
            prop::collection::vec(any::<u8>(), 0..12),
            0..4,
        ),
    )
        .prop_map(|(kind, actor, origin, authors, fields)| Draft {
            kind,
            actor,
            provenance: Provenance {
                origin: [
                    Origin::Direct,
                    Origin::ByAgent,
                    Origin::System,
                    Origin::Imported,
                ][usize::from(origin)],
                authors,
            },
            fields,
        })
}

/// Seals drafts into a chain and records them as storage would, with every
/// value present.
fn build(drafts: Vec<Draft>) -> Result<Vec<Recorded>, TestCaseError> {
    let mut prev = ChainHash::genesis(ROOT);
    let mut chain = Vec::new();
    for (index, draft) in drafts.into_iter().enumerate() {
        let seq = u64::try_from(index).map_err(|e| TestCaseError::fail(e.to_string()))? + 1;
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
        commitments: sealed.commitments.clone(),
        present: sealed.commitments.keys().cloned().collect(),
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
    /// Replaces an Event with the same-position Event of another valid chain.
    Splice {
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
    DropCommitment {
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
}

fn tamper() -> impl Strategy<Value = Tamper> {
    let i = any::<prop::sample::Index>();
    prop_oneof![
        (i.clone(), any::<prop::sample::Index>()).prop_map(|(e, b)| Tamper::KindByte {
            event: e.index(usize::MAX),
            byte: b.index(usize::MAX)
        }),
        i.clone().prop_map(|e| Tamper::ActorKind {
            event: e.index(usize::MAX)
        }),
        (i.clone(), 0u32..128).prop_map(|(e, bit)| Tamper::ActorId {
            event: e.index(usize::MAX),
            bit
        }),
        i.clone().prop_map(|e| Tamper::Origin {
            event: e.index(usize::MAX)
        }),
        (i.clone(), principal()).prop_map(|(e, author)| Tamper::AddAuthor {
            event: e.index(usize::MAX),
            author
        }),
        i.clone().prop_map(|e| Tamper::DropAuthor {
            event: e.index(usize::MAX)
        }),
        (i.clone(), principal()).prop_map(|(e, author)| Tamper::ReplaceAuthor {
            event: e.index(usize::MAX),
            author
        }),
        i.clone().prop_map(|e| Tamper::Splice {
            event: e.index(usize::MAX)
        }),
        (i.clone(), 0usize..32, 0u8..8).prop_map(|(e, byte, bit)| Tamper::CommitmentByte {
            event: e.index(usize::MAX),
            byte,
            bit
        }),
        i.clone().prop_map(|e| Tamper::FieldNameByte {
            event: e.index(usize::MAX)
        }),
        i.clone().prop_map(|e| Tamper::DropCommitment {
            event: e.index(usize::MAX)
        }),
        (i.clone(), 0usize..32, 0u8..8).prop_map(|(e, byte, bit)| Tamper::HashByte {
            event: e.index(usize::MAX),
            byte,
            bit
        }),
        i.clone().prop_map(|e| Tamper::SeqShift {
            event: e.index(usize::MAX)
        }),
        (i.clone(), any::<prop::sample::Index>()).prop_map(|(a, b)| Tamper::Swap {
            a: a.index(usize::MAX),
            b: b.index(usize::MAX)
        }),
        i.prop_map(|e| Tamper::Remove {
            event: e.index(usize::MAX)
        }),
    ]
}

/// Applies the tamper. Returns false when it does not apply (e.g. an event
/// without fields has no commitment to flip, swapping identical events).
fn apply(chain: &mut Vec<Recorded>, other: &[Recorded], tamper: &Tamper) -> bool {
    let n = chain.len();
    match *tamper {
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
            let actor = &mut chain[event % n].header.actor;
            actor.kind = if actor.kind == PrincipalKind::Person {
                PrincipalKind::Agent
            } else {
                PrincipalKind::Person
            };
            true
        }
        Tamper::ActorId { event, bit } => {
            chain[event % n].header.actor.id ^= 1u128 << bit;
            true
        }
        Tamper::Origin { event } => {
            let origin = &mut chain[event % n].header.provenance.origin;
            *origin = if *origin == Origin::Direct {
                Origin::ByAgent
            } else {
                Origin::Direct
            };
            true
        }
        Tamper::AddAuthor { event, author } => {
            chain[event % n].header.provenance.authors.insert(author)
        }
        Tamper::DropAuthor { event } => {
            let authors = &mut chain[event % n].header.provenance.authors;
            authors.pop_first().is_some()
        }
        Tamper::ReplaceAuthor { event, author } => {
            let authors = &mut chain[event % n].header.provenance.authors;
            if authors.contains(&author) || authors.pop_first().is_none() {
                return false;
            }
            authors.insert(author)
        }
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
        Tamper::CommitmentByte { event, byte, bit } => {
            let record = &mut chain[event % n];
            let Some((field, commitment)) = record
                .commitments
                .iter()
                .next()
                .map(|(f, c)| (f.clone(), *c))
            else {
                return false;
            };
            let mut bytes = *commitment.as_bytes();
            bytes[byte] ^= 1 << bit;
            record
                .commitments
                .insert(field, Commitment::from_bytes(bytes));
            true
        }
        Tamper::FieldNameByte { event } => {
            let record = &mut chain[event % n];
            let Some(field) = record.commitments.keys().next().cloned() else {
                return false;
            };
            let renamed = format!("{field}x");
            if record.commitments.contains_key(&renamed) {
                return false;
            }
            if let Some(commitment) = record.commitments.remove(&field) {
                record.commitments.insert(renamed.clone(), commitment);
            }
            if record.present.remove(&field) {
                record.present.insert(renamed);
            }
            true
        }
        Tamper::DropCommitment { event } => {
            let record = &mut chain[event % n];
            let Some(field) = record.commitments.keys().next().cloned() else {
                return false;
            };
            record.commitments.remove(&field);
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
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        max_global_rejects: MAX_DISCARDED,
        ..ProptestConfig::default()
    })]

    /// Any change to any header field, commitment, stored hash or order is
    /// detected.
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
            for (field, commitment) in &record.commitments {
                if !pick.next().unwrap_or(false) {
                    continue;
                }
                record.present.remove(field);
                erasures.push(
                    Erasure { root: ROOT, seq: record.header.seq, field: field.clone(), commitment: *commitment }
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
            .flat_map(|(i, r)| r.commitments.keys().map(move |f| (i, f.clone())))
            .collect();
        prop_assume!(!fields.is_empty());
        let (event, field) = fields[which.index(fields.len())].clone();
        chain[event].present.remove(&field);
        let seq = chain[event].header.seq;
        prop_assert_eq!(verify(&chain, &[], &[]), Err(ChainError::UnlistedErasure { seq, field }));
    }
}

fn one_event_chain() -> Result<(Vec<Recorded>, Erasure), Box<dyn std::error::Error>> {
    let draft = Draft {
        kind: "person.registered".into(),
        actor: Principal {
            kind: PrincipalKind::Person,
            id: 7,
        },
        provenance: Provenance {
            origin: Origin::Direct,
            authors: BTreeSet::new(),
        },
        fields: BTreeMap::from([("national_id".to_string(), b"12345678900".to_vec())]),
    };
    let sealed = seal(draft, ROOT, 1, &ChainHash::genesis(ROOT))?;
    let mut record = recorded(&sealed);
    record.present.clear();
    let erasure = Erasure {
        root: ROOT,
        seq: 1,
        field: "national_id".into(),
        commitment: sealed.commitments["national_id"],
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
    let draft = || Draft {
        kind: "person.registered".into(),
        actor: Principal {
            kind: PrincipalKind::System,
            id: 0,
        },
        provenance: Provenance {
            origin: Origin::System,
            authors: BTreeSet::new(),
        },
        fields: BTreeMap::from([("national_id".to_string(), b"12345678900".to_vec())]),
    };
    let first = seal(draft(), ROOT, 1, &ChainHash::genesis(ROOT))?;
    let second = seal(draft(), ROOT, 2, &first.hash)?;
    assert_ne!(
        first.commitments["national_id"],
        second.commitments["national_id"]
    );
    assert_ne!(
        first.values[0].salt.as_bytes(),
        second.values[0].salt.as_bytes()
    );
    Ok(())
}

#[test]
fn chain_head_reports_the_last_event() -> Result<(), Box<dyn std::error::Error>> {
    let (mut chain, _) = one_event_chain()?;
    chain[0].present = chain[0].commitments.keys().cloned().collect();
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
