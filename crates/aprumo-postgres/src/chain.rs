//! The Event chain in Postgres: append, verify and erase (design §1.4, B4).
//!
//! Each function reads top to bottom as the steps it takes. The chain logic
//! itself (hashing, signatures, verification) lives in [`aprumo::event`];
//! this module only moves rows.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::commitment::Commitment;
use aprumo::event::{
    ChainHash, ChainHead, Draft, Erasure, FieldCommitment, Header, Origin, Recorded, Sealed,
    SignedErasure, SigningKey, Verifier, VerifyingKey, seal,
};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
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
    let version =
        i16::try_from(header.format_version).map_err(|_| Error::Malformed { seq: seq_sql })?;

    // 4. Header and hash.
    let cause_sql = header
        .cause
        .map(i64::try_from)
        .transpose()
        .map_err(|_| Error::Malformed { seq: seq_sql })?;
    let on_behalf_kind = header.actor.on_behalf_of.map(Delegator::kind_str);
    let on_behalf_id = header.actor.on_behalf_of.map(|d| uuid_text(d.id()));
    tx.execute(
        "INSERT INTO aprumo.events
           (root, seq, format_version, kind, actor_kind, actor_id, on_behalf_kind, on_behalf_id,
            origin, cause_seq, hash)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6::text::uuid, $7, $8::text::uuid, $9, $10, $11)",
        &[
            &root_text,
            &seq_sql,
            &version,
            &header.kind,
            &header.actor.principal.kind.as_str(),
            &uuid_text(header.actor.principal.id),
            &on_behalf_kind,
            &on_behalf_id,
            &header.origin.as_str(),
            &cause_sql,
            &sealed.hash.as_bytes().as_slice(),
        ],
    )
    .await?;

    // 5. Each field's commitment and authors (covered by the chain).
    for (field, entry) in &sealed.fields {
        let (author_kinds, author_ids): (Vec<&str>, Vec<String>) = entry
            .authors
            .iter()
            .map(|a| (a.kind.as_str(), uuid_text(a.id)))
            .unzip();
        tx.execute(
            "INSERT INTO aprumo.event_commitments
               (root, seq, field, commitment, author_kinds, author_ids)
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6::text[]::uuid[])",
            &[
                &root_text,
                &seq_sql,
                field,
                &entry.commitment.as_bytes().as_slice(),
                &author_kinds,
                &author_ids,
            ],
        )
        .await?;
    }

    // 6. Values and salts (erasable).
    let fields: Vec<&str> = sealed.values.iter().map(|v| v.field.as_str()).collect();
    let salts: Vec<&[u8]> = sealed
        .values
        .iter()
        .map(|v| v.salt.as_bytes().as_slice())
        .collect();
    let values: Vec<&[u8]> = sealed.values.iter().map(|v| v.value.as_slice()).collect();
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
        let headers = tx
            .query(
                "SELECT seq, format_version, kind, actor_kind, actor_id::text,
                        on_behalf_kind, on_behalf_id::text, origin, hash, cause_seq
                 FROM aprumo.events
                 WHERE root = $1::text::uuid AND seq > $2 AND seq <= $3
                 ORDER BY seq",
                &[&root_text, &after, &until],
            )
            .await?;
        let field_rows = tx
            .query(
                "SELECT c.seq, c.field, c.commitment, c.author_kinds, c.author_ids::text[],
                        v.field IS NOT NULL
                 FROM aprumo.event_commitments c
                 LEFT JOIN aprumo.event_values v
                        ON v.root = c.root AND v.seq = c.seq AND v.field = c.field
                 WHERE c.root = $1::text::uuid AND c.seq > $2 AND c.seq <= $3
                 ORDER BY c.seq, c.field",
                &[&root_text, &after, &until],
            )
            .await?;
        tx.commit().await?;

        let mut fields = fields_by_seq(&field_rows)?;
        for row in &headers {
            let seq: i64 = row.try_get(0)?;
            let (fields, present) = fields.remove(&seq).unwrap_or_default();
            verifier.push(&Recorded {
                header: header(root, row)?,
                fields,
                present,
                hash: ChainHash::from_bytes(
                    bytes32(row.try_get(8)?).ok_or(Error::Malformed { seq })?,
                ),
            })?;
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

/// Rebuilds an Event header from a row of the verify header query.
fn header(root: RootId, row: &Row) -> Result<Header, Error> {
    let seq_sql: i64 = row.try_get(0)?;
    let malformed = || Error::Malformed { seq: seq_sql };
    let seq = u64::try_from(seq_sql).map_err(|_| malformed())?;
    let version: i16 = row.try_get(1)?;
    let format_version = u16::try_from(version).map_err(|_| malformed())?;

    let principal = principal(row.try_get(3)?, row.try_get(4)?).ok_or_else(malformed)?;
    let on_behalf_kind: Option<&str> = row.try_get(5)?;
    let on_behalf_id: Option<&str> = row.try_get(6)?;
    let on_behalf_of = match (on_behalf_kind, on_behalf_id) {
        (None, None) => None,
        (Some(kind), Some(id)) => Some(
            Delegator::parse(kind, parse_uuid(id).ok_or_else(malformed)?).ok_or_else(malformed)?,
        ),
        _ => return Err(malformed()),
    };

    Ok(Header {
        format_version,
        root,
        seq,
        kind: row.try_get(2)?,
        actor: Actor {
            principal,
            on_behalf_of,
        },
        origin: Origin::parse(row.try_get(7)?).ok_or_else(malformed)?,
        cause: row
            .try_get::<_, Option<i64>>(9)?
            .map(u64::try_from)
            .transpose()
            .map_err(|_| malformed())?,
    })
}

/// Fields of a batch of Events, by sequence: what the chain holds for each
/// field, and which fields still have their value stored.
type BatchFields = BTreeMap<i64, (BTreeMap<String, FieldCommitment>, BTreeSet<String>)>;

/// Groups the rows of the verify field query by Event.
fn fields_by_seq(rows: &[Row]) -> Result<BatchFields, Error> {
    let mut by_seq = BatchFields::new();
    for row in rows {
        let seq: i64 = row.try_get(0)?;
        let malformed = || Error::Malformed { seq };
        let field: String = row.try_get(1)?;
        let commitment = bytes32(row.try_get(2)?).ok_or_else(malformed)?;

        // Authors are stored as written by append: sorted, without repeats.
        let author_kinds: Vec<String> = row.try_get(3)?;
        let author_ids: Vec<String> = row.try_get(4)?;
        if author_kinds.len() != author_ids.len() {
            return Err(malformed());
        }
        let mut authors = BTreeSet::new();
        for (kind, id) in author_kinds.iter().zip(&author_ids) {
            let author = principal(kind, id).ok_or_else(malformed)?;
            if authors.last().is_some_and(|last| *last >= author) {
                return Err(malformed());
            }
            authors.insert(author);
        }

        let (fields, present) = by_seq.entry(seq).or_default();
        if row.try_get(5)? {
            present.insert(field.clone());
        }
        fields.insert(
            field,
            FieldCommitment {
                commitment: Commitment::from_bytes(commitment),
                authors,
            },
        );
    }
    Ok(by_seq)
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
