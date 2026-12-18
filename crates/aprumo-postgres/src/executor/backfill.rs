//! The backfill of provenance for what was written before it existed: Objects
//! and Links written before 0.3.0.
//!
//! Migration 0015 adds `objects.attr_meta` and `links.provenance` empty: a
//! migration cannot enter a root without turning the root triggers off.
//! Until a root is backfilled, its old values read as `"authors": "many"`
//! (untrusted everywhere), never cleaner than they are.
//!
//! [`Executor::backfill_provenance`] fills one batch of one root per call,
//! in one short transaction as the app role, bound to the root: up to
//! [`BACKFILL_BATCH`] Objects and as many Links. Run it until it says
//! `done`; it can stop and start again at any point (what it wrote stays,
//! and what a newer write gave a value is never replaced).
//!
//! - An attribute gets the origin, authors and actor of the last Event of
//!   its Object that holds it (an agent's Event: `by_agent`); with
//!   none (its Object's `id` erased, say), `"many"`.
//! - A Link gets the origin and actor of the last Event that created it;
//!   its authors are that actor when the `to` came from the input of the
//!   Operation that caused it (or is the actor itself), `"many"` otherwise.
//!
//! The Objects and Links of the base itself (principals, roles,
//! delegations) are left alone: their types are not the app's.
//!
//! Once nothing is left to fill, the same call puts back to `pending` the
//! handler runs that died because a Link they judged had no provenance yet
//! (`provenance_unknown`, a worker of 0.3 started before the backfill), up
//! to [`BACKFILL_BATCH`] per call and only within
//! `worker::MAX_PENDING_PER_ROOT`, as [`Executor::retry_handler`] would
//! (attempts from zero, due now), and each row once only: one that dies
//! again for the same want stays `dead`, for an admin's retry, instead of
//! coming back at every call. What the ceiling leaves out stays `dead`
//! until a later call of the backfill finds room (or an admin retries it).
//! The batch's Event names the rows it put back. No other dead row is
//! touched.
// Refs: RV-6.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::event::{Draft, DraftField, Origin};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::provenance::{Authors, MAX_AUTHORS, Provenance};
use serde_json::Value as Json;
use tokio_postgres::{Client, Transaction};

use super::{ExecError, Executor};
use crate::worker::{MAX_PENDING_PER_ROOT, PROVENANCE_UNKNOWN};
use crate::{begin_root, chain, parse_uuid, roles, uuid_text};

/// Most Objects, and most Links, one call of
/// [`Executor::backfill_provenance`] fills: one short transaction, far
/// below the 5 s `transaction_timeout` (measured in the perf test).
pub const BACKFILL_BATCH: usize = 200;

/// What one call of [`Executor::backfill_provenance`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Backfill {
    /// Objects given provenance.
    pub objects: u64,
    /// Links given provenance.
    pub links: u64,
    /// Handler runs put back to `pending` (they had died as
    /// `provenance_unknown`).
    pub requeued: u64,
    /// Nothing is left to fill in the root, and this call put back fewer
    /// runs than [`BACKFILL_BATCH`]. It can be `true` with runs still dead
    /// as `provenance_unknown`: those the ceiling of pending rows left out
    /// (a later call puts them back once there is room) and those already
    /// put back once (only an admin's retry brings them back).
    pub done: bool,
}

impl Executor {
    /// Fills the provenance of one batch of `root`'s Objects and Links
    /// written before 0.3.0 (see the module docs). `client` logs in as the
    /// app role. Call it again until `done`.
    pub async fn backfill_provenance(
        &self,
        client: &mut Client,
        root: RootId,
    ) -> Result<Backfill, ExecError> {
        let tx = begin_root(client, root).await?;
        let types: Vec<&str> = self.declarations.types.iter().map(|t| t.name).collect();
        let links: Vec<&str> = self.declarations.links.iter().map(|l| l.name).collect();
        let objects = backfill_objects(&tx, root, &types).await?;
        let link_count = backfill_links(&tx, root, &links).await?;
        let filled = objects < BACKFILL_BATCH && link_count < BACKFILL_BATCH;
        // The runs that died for want of it come back once all is filled.
        let requeued = match filled {
            true => requeue_unknown(&tx, root).await?,
            false => Vec::new(),
        };
        // A batch that did anything leaves its trace in the chain.
        if objects > 0 || link_count > 0 || !requeued.is_empty() {
            chain::append(&tx, root, backfill_draft(objects, link_count, &requeued)).await?;
        }
        tx.commit().await?;
        Ok(Backfill {
            objects: objects as u64,
            links: link_count as u64,
            requeued: requeued.len() as u64,
            done: filled && requeued.len() < BACKFILL_BATCH,
        })
    }
}

/// Kind of the Event a batch of the backfill leaves.
pub const BACKFILL_EVENT: &str = "aprumo.provenance.backfill";

/// Puts back to `pending` up to [`BACKFILL_BATCH`] rows of `root` that
/// died as [`PROVENANCE_UNKNOWN`] and were never put back before, oldest
/// first, within the room `MAX_PENDING_PER_ROOT` leaves (the root's
/// counter row locked first, as every writer of the queue does). Returns
/// their ids sorted by id (as text), not in the order they died.
async fn requeue_unknown(tx: &Transaction<'_>, root: RootId) -> Result<Vec<String>, ExecError> {
    let root_text = uuid_text(root.raw());
    tx.execute(
        "INSERT INTO aprumo.work_index (root, pending) VALUES ($1::text::uuid, 0)
         ON CONFLICT (root) DO NOTHING",
        &[&root_text],
    )
    .await?;
    let pending: i64 = tx
        .query_one(
            "SELECT pending FROM aprumo.work_index WHERE root = $1::text::uuid FOR UPDATE",
            &[&root_text],
        )
        .await?
        .try_get(0)?;
    let batch = i64::try_from(BACKFILL_BATCH).unwrap_or(i64::MAX);
    let room = MAX_PENDING_PER_ROOT.saturating_sub(pending).clamp(0, batch);
    if room == 0 {
        return Ok(Vec::new());
    }
    let rows = tx
        .query(
            "UPDATE aprumo.outbox
             SET state = 'pending', attempts = 0, due_at = statement_timestamp(),
                 leased_until = NULL, lease_id = NULL, reason = NULL, finished_at = NULL,
                 waits = false, backfill_requeued = true
             WHERE root = $1::text::uuid AND id IN (
                 SELECT id FROM aprumo.outbox
                 WHERE root = $1::text::uuid AND state = 'dead' AND reason = $2
                   AND NOT backfill_requeued
                 ORDER BY finished_at, id LIMIT $3
                 FOR UPDATE)
             RETURNING id::text",
            &[&root_text, &PROVENANCE_UNKNOWN, &room],
        )
        .await?;
    let mut requeued = Vec::with_capacity(rows.len());
    for row in &rows {
        requeued.push(row.try_get::<_, String>(0)?);
    }
    requeued.sort_unstable();
    if requeued.is_empty() {
        return Ok(requeued);
    }
    let n = i64::try_from(requeued.len()).unwrap_or(i64::MAX);
    tx.execute(
        "UPDATE aprumo.work_index
         SET pending = pending + $2,
             next_due = CASE WHEN pending + waiting = 0 THEN statement_timestamp()
                             ELSE least(next_due, statement_timestamp()) END
         WHERE root = $1::text::uuid",
        &[&root_text, &n],
    )
    .await?;
    Ok(requeued)
}

/// The Event of one batch: by the base, with how many Objects and Links it
/// filled, how many runs it put back and which (`rows`, their ids joined
/// by `,`, as `retry_handler`'s Event names its one row).
fn backfill_draft(objects: usize, links: usize, requeued: &[String]) -> Draft {
    let actor = Actor {
        principal: roles::system_principal(),
        on_behalf_of: None,
    };
    let authors = BTreeSet::from([actor.principal]);
    let field = |value: usize| DraftField {
        value: value.to_string().into_bytes(),
        authors: authors.clone(),
    };
    Draft {
        kind: BACKFILL_EVENT.to_owned(),
        actor,
        origin: Origin::System,
        cause: None,
        fields: BTreeMap::from([
            ("objects".to_owned(), field(objects)),
            ("links".to_owned(), field(links)),
            ("requeued".to_owned(), field(requeued.len())),
            (
                "rows".to_owned(),
                DraftField {
                    value: requeued.join(",").into_bytes(),
                    authors: authors.clone(),
                },
            ),
        ]),
    }
}

/// One batch of Objects with an attribute that has no provenance.
async fn backfill_objects(
    tx: &Transaction<'_>,
    root: RootId,
    types: &[&str],
) -> Result<usize, ExecError> {
    let root_text = uuid_text(root.raw());
    let limit = i64::try_from(BACKFILL_BATCH).unwrap_or(i64::MAX);
    let rows = tx
        .query(
            "SELECT id::text, attrs FROM aprumo.objects
             WHERE root = $1::text::uuid AND type = ANY($2)
               AND (attr_meta IS NULL
                    OR NOT attr_meta ?& ARRAY(SELECT jsonb_object_keys(attrs)))
             ORDER BY id LIMIT $3
             FOR NO KEY UPDATE",
            &[&root_text, &types, &limit],
        )
        .await?;
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in &rows {
        let id: String = row.try_get(0)?;
        let attrs: Json = row.try_get(1)?;
        let names = attrs
            .as_object()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        missing.insert(id, names);
    }
    if missing.is_empty() {
        return Ok(0);
    }
    // The last Event of each Object holding each attribute, found by the
    // Object's `id` field (the Operation's Events name it `self`, Links'
    // `from` and `to`: only an Object's Event has `id`).
    let ids: Vec<Vec<u8>> = missing.keys().map(|id| id.as_bytes().to_vec()).collect();
    let events = tx
        .query(
            "SELECT DISTINCT ON (v.value, c.field)
                    convert_from(v.value, 'UTF8'), c.field, e.origin,
                    c.author_kinds, c.author_ids::text[], e.actor_kind, e.actor_id::text, e.seq
             FROM aprumo.event_values v
             JOIN aprumo.events e ON e.root = v.root AND e.seq = v.seq
             JOIN aprumo.event_commitments c ON c.root = v.root AND c.seq = v.seq AND c.field <> 'id'
             WHERE v.root = $1::text::uuid AND v.field = 'id' AND v.value = ANY($2)
             ORDER BY v.value, c.field, e.seq DESC",
            &[&root_text, &ids],
        )
        .await?;
    let mut found: BTreeMap<(String, String), Provenance> = BTreeMap::new();
    for row in &events {
        let id: String = row.try_get(0)?;
        let field: String = row.try_get(1)?;
        let origin: String = row.try_get(2)?;
        let kinds: Vec<String> = row.try_get(3)?;
        let author_ids: Vec<String> = row.try_get(4)?;
        let actor_kind: String = row.try_get(5)?;
        let actor_id: String = row.try_get(6)?;
        let seq: i64 = row.try_get(7)?;
        let entry = Provenance {
            origin: Origin::parse(&origin).ok_or(ExecError::StoredOrigin { seq })?,
            authors: authors(&kinds, &author_ids),
            by: principal(&actor_kind, &actor_id),
        };
        found.insert((id, field), entry);
    }
    for (id, names) in &missing {
        let mut meta = serde_json::Map::new();
        for name in names {
            let entry = found
                .get(&(id.clone(), name.clone()))
                .cloned()
                .unwrap_or_else(Provenance::unknown);
            meta.insert(name.clone(), entry.to_json());
        }
        // What a write since gave an attribute stays (`||` keeps the right).
        tx.execute(
            "UPDATE aprumo.objects SET attr_meta = $3 || coalesce(attr_meta, '{}'::jsonb)
             WHERE root = $1::text::uuid AND id = $2::text::uuid",
            &[&root_text, id, &Json::Object(meta)],
        )
        .await?;
    }
    Ok(missing.len())
}

/// One batch of the app's Links with no provenance.
async fn backfill_links(
    tx: &Transaction<'_>,
    root: RootId,
    links: &[&str],
) -> Result<usize, ExecError> {
    let root_text = uuid_text(root.raw());
    let limit = i64::try_from(BACKFILL_BATCH).unwrap_or(i64::MAX);
    let rows = tx
        .query(
            "SELECT id::text, type, from_id::text, to_id::text FROM aprumo.links
             WHERE root = $1::text::uuid AND type = ANY($2) AND provenance IS NULL
             ORDER BY id LIMIT $3
             FOR NO KEY UPDATE",
            &[&root_text, &links, &limit],
        )
        .await?;
    for row in &rows {
        let id: String = row.try_get(0)?;
        let kind: String = row.try_get(1)?;
        let from: String = row.try_get(2)?;
        let to: String = row.try_get(3)?;
        let entry = link_entry(tx, &root_text, &kind, &from, &to).await?;
        tx.execute(
            "UPDATE aprumo.links SET provenance = coalesce(provenance, $3)
             WHERE root = $1::text::uuid AND id = $2::text::uuid",
            &[&root_text, &id, &entry.to_json()],
        )
        .await?;
    }
    Ok(rows.len())
}

/// The provenance of one Link from the last Event that created it.
async fn link_entry(
    tx: &Transaction<'_>,
    root_text: &str,
    kind: &str,
    from: &str,
    to: &str,
) -> Result<Provenance, ExecError> {
    let created = format!("{kind}.created");
    // The `to` as the input of the Operation that caused it holds it: an
    // `Id` is 32 hex digits in JSON (alone or in a list).
    // A `to` that does not read never matches (an empty needle would
    // match every input).
    let Some(to_id) = parse_uuid(to) else {
        return Ok(Provenance::unknown());
    };
    let to_hex = format!("{to_id:032x}");
    let row = tx
        .query_opt(
            "SELECT e.origin, e.actor_kind, e.actor_id::text, e.seq,
                    EXISTS (SELECT 1 FROM aprumo.event_values i
                            WHERE i.root = e.root AND i.seq = e.cause_seq
                              AND position($5 in convert_from(i.value, 'UTF8')) > 0)
             FROM aprumo.events e
             JOIN aprumo.event_values f ON f.root = e.root AND f.seq = e.seq AND f.field = 'from'
             JOIN aprumo.event_values t ON t.root = e.root AND t.seq = e.seq AND t.field = 'to'
             WHERE e.root = $1::text::uuid AND e.kind = $2
               AND f.value = convert_to($3, 'UTF8') AND t.value = convert_to($4, 'UTF8')
             ORDER BY e.seq DESC LIMIT 1",
            &[&root_text, &created, &from, &to, &to_hex],
        )
        .await?;
    let Some(row) = row else {
        return Ok(Provenance::unknown());
    };
    let origin: String = row.try_get(0)?;
    let actor_kind: String = row.try_get(1)?;
    let actor_id: String = row.try_get(2)?;
    let seq: i64 = row.try_get(3)?;
    let from_input: bool = row.try_get(4)?;
    let by = principal(&actor_kind, &actor_id);
    let own = by.is_some_and(|p| p.id == to_id);
    let authors = match (by, from_input || own) {
        (Some(by), true) => Authors::one(by),
        _ => Authors::Many,
    };
    Ok(Provenance {
        origin: Origin::parse(&origin).ok_or(ExecError::StoredOrigin { seq })?,
        authors,
        by,
    })
}

/// The authors a commitment lists; none or one that does not read:
/// `"many"`.
fn authors(kinds: &[String], ids: &[String]) -> Authors {
    let mut set = BTreeSet::new();
    for (kind, id) in kinds.iter().zip(ids) {
        let Some(author) = principal(kind, id) else {
            return Authors::Many;
        };
        set.insert(author);
    }
    if set.is_empty() || set.len() > MAX_AUTHORS {
        return Authors::Many;
    }
    Authors::Listed(set)
}

fn principal(kind: &str, id: &str) -> Option<Principal> {
    Some(Principal {
        kind: PrincipalKind::parse(kind)?,
        id: parse_uuid(id)?,
    })
}
