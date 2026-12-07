//! The Event chain in Postgres: append, verify and erase (design §1.4, B4).
//!
//! Each function reads top to bottom as the steps it takes. The chain logic
//! itself (hashing, signatures, verification) lives in [`aprumo::event`];
//! this module only moves rows.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::commitment::Commitment;
use aprumo::event::{
    ChainHash, ChainHead, Draft, Erasure, Header, Origin, Provenance, Recorded, Sealed,
    SignedErasure, SigningKey, Verifier, VerifyingKey, seal,
};
use aprumo::id::RootId;
use aprumo::principal::{Principal, PrincipalKind};
use tokio_postgres::{Client, Row, Transaction};

use crate::{Error, begin_root, parse_uuid, uuid_text};

/// Namespace of the advisory lock that serializes appends to one root's
/// chain: `pg_advisory_xact_lock(CHAIN_LOCK, hashtext(root))`.
const CHAIN_LOCK: i32 = 0x6170_0001;

/// Events read per transaction while verifying. Each batch is its own
/// transaction and must finish well inside the 5 s limit.
const VERIFY_BATCH: i64 = 5_000;

/// Appends a sealed Event to `root`'s chain inside `tx`, which must be a
/// transaction from [`begin_root`] for the same root.
///
/// Takes the root's chain lock, so concurrent appends queue instead of
/// forking the chain. Returns the sealed Event (with values and salts).
pub async fn append(tx: &Transaction<'_>, root: RootId, draft: Draft) -> Result<Sealed, Error> {
    let root_text = uuid_text(root.raw());

    // 1. One writer per chain at a time. The head is read after the lock,
    //    which only sees the latest head under READ COMMITTED.
    let isolation: String = tx
        .query_one(
            "SELECT current_setting('transaction_isolation'),
                    pg_advisory_xact_lock($1, hashtext($2))::text",
            &[&CHAIN_LOCK, &root_text],
        )
        .await?
        .try_get(0)?;
    if isolation != "read committed" {
        return Err(Error::UnsupportedIsolation);
    }

    // 2. Current head of the chain.
    let head = tx
        .query_opt(
            "SELECT seq, hash FROM aprumo.events
             WHERE root = $1::text::uuid ORDER BY seq DESC LIMIT 1",
            &[&root_text],
        )
        .await?;
    let (seq, prev) = match head {
        None => (1, ChainHash::genesis(root)),
        Some(row) => {
            let last: i64 = row.try_get(0)?;
            let hash = bytes32(row.try_get(1)?).ok_or(Error::Malformed { seq: last })?;
            let next = u64::try_from(last).map_err(|_| Error::Malformed { seq: last })? + 1;
            (next, ChainHash::from_bytes(hash))
        }
    };

    // 3. Seal: fresh salt per field, commitments, chain hash.
    let sealed = seal(draft, root, seq, &prev).map_err(|_| Error::Randomness)?;
    let header = &sealed.header;
    let seq_sql = i64::try_from(seq).map_err(|_| Error::Malformed { seq: i64::MAX })?;

    // 4. Header and hash.
    let (author_kinds, author_ids): (Vec<&str>, Vec<String>) = header
        .provenance
        .authors
        .iter()
        .map(|a| (a.kind.as_str(), uuid_text(a.id)))
        .unzip();
    tx.execute(
        "INSERT INTO aprumo.events
           (root, seq, kind, actor_kind, actor_id, origin, author_kinds, author_ids, hash)
         VALUES ($1::text::uuid, $2, $3, $4, $5::text::uuid, $6, $7, $8::text[]::uuid[], $9)",
        &[
            &root_text,
            &seq_sql,
            &header.kind,
            &header.actor.kind.as_str(),
            &uuid_text(header.actor.id),
            &header.provenance.origin.as_str(),
            &author_kinds,
            &author_ids,
            &sealed.hash.as_bytes().as_slice(),
        ],
    )
    .await?;

    // 5. Commitments (covered by the chain), then values and salts (erasable).
    let fields: Vec<&str> = sealed.values.iter().map(|v| v.field.as_str()).collect();
    let commitments: Vec<&[u8]> = sealed
        .values
        .iter()
        .filter_map(|v| sealed.commitments.get(&v.field))
        .map(|c| c.as_bytes().as_slice())
        .collect();
    let salts: Vec<&[u8]> = sealed
        .values
        .iter()
        .map(|v| v.salt.as_bytes().as_slice())
        .collect();
    let values: Vec<&[u8]> = sealed.values.iter().map(|v| v.value.as_slice()).collect();
    tx.execute(
        "INSERT INTO aprumo.event_commitments (root, seq, field, commitment)
         SELECT $1::text::uuid, $2, f, c FROM unnest($3::text[], $4::bytea[]) AS t(f, c)",
        &[&root_text, &seq_sql, &fields, &commitments],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.event_values (root, seq, field, salt, value)
         SELECT $1::text::uuid, $2, f, s, v FROM unnest($3::text[], $4::bytea[], $5::bytea[]) AS t(f, s, v)",
        &[&root_text, &seq_sql, &fields, &salts, &values],
    )
    .await?;

    Ok(sealed)
}

/// Verifies `root`'s chain up to its head at the start of the call.
///
/// Reads Events in batches (one short transaction each), then the erasure
/// list. Never reads a value, only whether it is still stored. Returns the
/// verified head, or [`Error::Chain`] naming the Event (and field) at fault.
/// `trusted` are the public keys allowed to sign erasures.
pub async fn verify(
    client: &mut Client,
    root: RootId,
    trusted: &[VerifyingKey],
) -> Result<ChainHead, Error> {
    let root_text = uuid_text(root.raw());

    // 1. Head at the start: Events appended later are left for the next run.
    let tx = begin_root(client, root).await?;
    let last: i64 = tx
        .query_one(
            "SELECT coalesce(max(seq), 0) FROM aprumo.events WHERE root = $1::text::uuid",
            &[&root_text],
        )
        .await?
        .try_get(0)?;
    tx.commit().await?;

    // 2. Events in order, batch by batch.
    let mut verifier = Verifier::new(root);
    let mut after = 0i64;
    while after < last {
        let until = last.min(after + VERIFY_BATCH);
        let tx = begin_root(client, root).await?;
        let rows = tx
            .query(
                "SELECT e.seq, e.kind, e.actor_kind, e.actor_id::text, e.origin,
                        e.author_kinds, e.author_ids::text[], e.hash,
                        coalesce(array_agg(c.field ORDER BY c.field)
                                 FILTER (WHERE c.field IS NOT NULL), '{}'),
                        coalesce(array_agg(c.commitment ORDER BY c.field)
                                 FILTER (WHERE c.field IS NOT NULL), '{}'),
                        coalesce(array_agg(v.field IS NOT NULL ORDER BY c.field)
                                 FILTER (WHERE c.field IS NOT NULL), '{}')
                 FROM aprumo.events e
                 LEFT JOIN aprumo.event_commitments c ON c.root = e.root AND c.seq = e.seq
                 LEFT JOIN aprumo.event_values v
                        ON v.root = c.root AND v.seq = c.seq AND v.field = c.field
                 WHERE e.root = $1::text::uuid AND e.seq > $2 AND e.seq <= $3
                 GROUP BY e.root, e.seq
                 ORDER BY e.seq",
                &[&root_text, &after, &until],
            )
            .await?;
        tx.commit().await?;
        for row in &rows {
            verifier.push(&recorded(root, row)?)?;
        }
        after = until;
    }

    // 3. The erasure list, read after the Events: a value erased meanwhile
    //    still finds its entry.
    let tx = begin_root(client, root).await?;
    let rows = tx
        .query(
            "SELECT seq, field, commitment, public_key, signature
             FROM aprumo.erasures WHERE root = $1::text::uuid ORDER BY seq, field",
            &[&root_text],
        )
        .await?;
    tx.commit().await?;
    let erasures = rows
        .iter()
        .map(|row| signed_erasure(root, row))
        .collect::<Result<Vec<_>, _>>()?;

    // 4. Every missing value must be on the list, validly signed.
    Ok(verifier.finish(&erasures, trusted)?)
}

/// Erases one field of one Event: signs the entry, puts it on the list, then
/// deletes the value and its salt, in one transaction.
///
/// `client` must log in as the shredder role. The commitment stays in the
/// chain, so the chain still verifies.
pub async fn erase(
    client: &mut Client,
    root: RootId,
    seq: u64,
    field: &str,
    key: &SigningKey,
) -> Result<SignedErasure, Error> {
    let root_text = uuid_text(root.raw());
    let seq_sql = i64::try_from(seq).map_err(|_| Error::NoSuchField)?;
    let tx = begin_root(client, root).await?;

    // 1. The commitment the chain holds for this field.
    let row = tx
        .query_opt(
            "SELECT commitment FROM aprumo.event_commitments
             WHERE root = $1::text::uuid AND seq = $2 AND field = $3",
            &[&root_text, &seq_sql, &field],
        )
        .await?
        .ok_or(Error::NoSuchField)?;
    let commitment = bytes32(row.try_get(0)?).ok_or(Error::Malformed { seq: seq_sql })?;

    // 2. Signed entry on the list, before anything is erased.
    let entry = Erasure {
        root,
        seq,
        field: field.to_owned(),
        commitment: Commitment::from_bytes(commitment),
    }
    .sign(key);
    tx.execute(
        "INSERT INTO aprumo.erasures (root, seq, field, commitment, public_key, signature)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6)",
        &[
            &root_text,
            &seq_sql,
            &field,
            &commitment.as_slice(),
            &entry.public_key.as_slice(),
            &entry.signature.as_slice(),
        ],
    )
    .await?;

    // 3. Value and salt go together.
    tx.execute(
        "DELETE FROM aprumo.event_values
         WHERE root = $1::text::uuid AND seq = $2 AND field = $3",
        &[&root_text, &seq_sql, &field],
    )
    .await?;
    tx.commit().await?;
    Ok(entry)
}

/// Rebuilds a stored Event from a row of the verify query.
fn recorded(root: RootId, row: &Row) -> Result<Recorded, Error> {
    let seq_sql: i64 = row.try_get(0)?;
    let malformed = Error::Malformed { seq: seq_sql };
    let seq = u64::try_from(seq_sql).map_err(|_| Error::Malformed { seq: seq_sql })?;

    let actor =
        principal(row.try_get(2)?, row.try_get(3)?).ok_or(Error::Malformed { seq: seq_sql })?;
    let origin = Origin::parse(row.try_get(4)?).ok_or(Error::Malformed { seq: seq_sql })?;
    let author_kinds: Vec<String> = row.try_get(5)?;
    let author_ids: Vec<String> = row.try_get(6)?;
    if author_kinds.len() != author_ids.len() {
        return Err(malformed);
    }
    // Authors are stored as written by append: sorted, without repeats.
    let mut authors = BTreeSet::new();
    for (kind, id) in author_kinds.iter().zip(&author_ids) {
        let author = principal(kind, id).ok_or(Error::Malformed { seq: seq_sql })?;
        if authors.last().is_some_and(|last| *last >= author) {
            return Err(Error::Malformed { seq: seq_sql });
        }
        authors.insert(author);
    }
    let hash = bytes32(row.try_get(7)?).ok_or(Error::Malformed { seq: seq_sql })?;

    let fields: Vec<String> = row.try_get(8)?;
    let commitment_bytes: Vec<Vec<u8>> = row.try_get(9)?;
    let stored: Vec<bool> = row.try_get(10)?;
    if fields.len() != commitment_bytes.len() || fields.len() != stored.len() {
        return Err(malformed);
    }
    let mut commitments = BTreeMap::new();
    let mut present = BTreeSet::new();
    for ((field, bytes), is_stored) in fields.into_iter().zip(commitment_bytes).zip(stored) {
        let commitment = bytes32(bytes).ok_or(Error::Malformed { seq: seq_sql })?;
        if is_stored {
            present.insert(field.clone());
        }
        commitments.insert(field, Commitment::from_bytes(commitment));
    }

    Ok(Recorded {
        header: Header {
            root,
            seq,
            kind: row.try_get(1)?,
            actor,
            provenance: Provenance { origin, authors },
        },
        commitments,
        present,
        hash: ChainHash::from_bytes(hash),
    })
}

/// Rebuilds an erasure list entry from a row.
fn signed_erasure(root: RootId, row: &Row) -> Result<SignedErasure, Error> {
    let seq_sql: i64 = row.try_get(0)?;
    let seq = u64::try_from(seq_sql).map_err(|_| Error::Malformed { seq: seq_sql })?;
    let commitment = bytes32(row.try_get(2)?).ok_or(Error::Malformed { seq: seq_sql })?;
    let public_key = bytes32(row.try_get(3)?).ok_or(Error::Malformed { seq: seq_sql })?;
    let signature: Vec<u8> = row.try_get(4)?;
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| Error::Malformed { seq: seq_sql })?;
    Ok(SignedErasure {
        erasure: Erasure {
            root,
            seq,
            field: row.try_get(1)?,
            commitment: Commitment::from_bytes(commitment),
        },
        public_key,
        signature,
    })
}

fn principal(kind: &str, id: &str) -> Option<Principal> {
    Some(Principal {
        kind: PrincipalKind::parse(kind)?,
        id: parse_uuid(id)?,
    })
}

fn bytes32(bytes: Vec<u8>) -> Option<[u8; 32]> {
    bytes.try_into().ok()
}
