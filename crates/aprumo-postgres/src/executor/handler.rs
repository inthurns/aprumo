//! What the executor does for handlers: the outbox rows an
//! Operation writes (step 10 of [`Executor::run`]), and, for the worker,
//! whose authority a handler runs with, what it reads again (`uses`) and
//! the Operations it asks for, in the worker's open transaction.
//!
//! The worker (`crate::worker`) reads top to bottom one outbox row at a
//! time; it calls what is here for the parts that need the executor's
//! authorization.
// Refs: plan 0.3; R1b.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::decl::same_name;
use aprumo::event::{Draft, DraftField, Origin as EventOrigin};
use aprumo::handler::{Authority as Acts, EventAt, HandlerRun, On, TargetTrust};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::provenance::{Authors, Provenance, system_author};
use aprumo::run::{InputValues, Loaded, Origin, PathStep, Runnable, Target};
use aprumo::schedule::{After, MAX_AFTER, MAX_BUSINESS_DAYS, TickMeta};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use tokio_postgres::{Client, Transaction};

use super::{
    Authority, Caller, ExecError, Executor, HandlerOrigin, Once, Outcome, Scope, Strength,
    ancestors_of, lock_order, resolve, snake,
};
use crate::worker::{
    MAX_HANDLER_DEPTH, MAX_PENDING_PER_ROOT, MAX_SNAPSHOT_GRANTS, MAX_WAITING_PER_ROOT,
};
use crate::{Error, begin_root, chain, new_id, parse_uuid, roles, schedule, uuid_text};

/// Version of the `authority_snapshot` format.
// Refs: plan 0.3; RV-17.
const SNAPSHOT_VERSION: i64 = 1;

/// Kind of the Event of a row that died.
// Refs: plan 0.3; D4.
pub(crate) const DEAD_EVENT: &str = "aprumo.handler.dead";
/// Kind of the Event of a row that ended with no effect.
// Refs: D6; RV-27.
pub(crate) const SKIPPED_EVENT: &str = "aprumo.handler.skipped";
/// Most `dead` rows [`Executor::dead_handler_rows`] returns at once.
pub const MAX_DEAD_ROWS: i64 = 100;

/// A `dead` outbox row, as an admin sees it: references and a reason code,
/// never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadRow {
    /// The row (what [`Executor::retry_handler`] takes).
    pub id: u128,
    /// The handler.
    pub handler: String,
    /// The seq of the Event that woke it (`None`: a `Tick` row, or a
    /// malformed one).
    pub event: Option<u64>,
    /// When the `Tick` that woke it was due, in µs since 1970 (`None`: an
    /// Event's row).
    pub tick: Option<i64>,
    /// Why it died: a code, never a value (`denied`, `do_timeout`,
    /// `deliver_by_agent`, `max_attempts:57014`, `storage_23505`, ...). The
    /// table of every code, by who sees it, is in the doc of
    /// [`crate::worker`].
    pub reason: String,
    /// Its attempts.
    pub attempts: i32,
    /// Born dead (its reason is one of [`BORN_DEAD`]): a retry is
    /// refused.
    pub born_dead: bool,
    /// When it died, in µs since 1970 (with `id`, where the next page
    /// starts: [`DeadRow::cursor`]).
    pub finished_at: i64,
}

impl DeadRow {
    /// Where the page after this row starts
    /// ([`Executor::dead_handler_rows_after`]).
    pub fn cursor(&self) -> DeadCursor {
        DeadCursor {
            finished_at: self.finished_at,
            id: self.id,
        }
    }
}

/// A place in the `dead` rows of a root, newest first: the rows after it
/// died before it (or at the same µs, with a greater id).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeadCursor {
    /// When the last row read died, in µs since 1970.
    pub finished_at: i64,
    /// Its id.
    pub id: u128,
}

/// The Event of [`Executor::retry_handler`].
pub(crate) const RETRY_EVENT: &str = "aprumo.handler.retry";
/// The reasons of a row born `dead` (written so by the Operation that
/// woke it, or by the lease for a row it cannot read): retrying it changes
/// nothing, so [`Executor::retry_handler`] refuses it
/// ([`DeadRow::born_dead`]). `too_deep`: past
/// `worker::MAX_HANDLER_DEPTH`; `system_causer`: an `as: causer` handler
/// woken by the base; `snapshot_too_large`: a causer's grants past
/// `worker::MAX_SNAPSHOT_GRANTS`; `snapshot_missing`: a causer's snapshot
/// that could not be taken (a guard that should never fire); `after_too_far`: an `after` past
/// `aprumo::schedule::MAX_AFTER_DAYS`; `malformed_row`: neither an Event
/// nor a `Tick`, or one of a handler of the other kind. The table of every
/// code is in the doc of [`crate::worker`].
pub const BORN_DEAD: [&str; 6] = [
    "too_deep",
    "system_causer",
    "snapshot_too_large",
    "snapshot_missing",
    "after_too_far",
    "malformed_row",
];

/// Whom a handler's targets are trusted by: the
/// principal that caused the Event, and the owner role of a `system`
/// handler (`None` for `causer`).
// Refs: plan 0.3; RV-7.
#[derive(Clone, Copy)]
pub(crate) struct TrustBy<'a> {
    pub(crate) causer: Principal,
    pub(crate) owner: Option<&'a str>,
}

/// Whose authority a handler runs with, established in the worker's
/// transaction.
#[derive(Clone, Debug)]
pub(crate) struct HandlerAs {
    pub(crate) caller: Caller,
    authority: Authority,
}

impl HandlerAs {
    /// Who the handler acts as: the causer, or the base.
    pub(crate) fn principal(&self) -> Principal {
        self.caller.actor.principal
    }
}

/// What reading a handler's `uses` again found.
#[derive(Debug)]
pub(crate) enum TargetsRead {
    /// Every target, in `uses` order.
    Loaded(Found),
    /// A target is missing, changed under the read, or the handler may
    /// not read it: `skipped`, with this reason.
    // Refs: plan 0.3; RV-3; RV-27.
    Skipped(&'static str),
    /// The `uses` is not one a handler may declare (a `HandlerRun` written
    /// by hand): `dead`, with this reason.
    Refused(&'static str),
    /// A structural Link to an Object of this target was written by an
    /// agent, imported, or by whom cannot be known: `skipped`, `untrusted`.
    Untrusted(&'static str),
    /// A structural Link to an Object of a target has no provenance yet
    /// (not backfilled): `dead`, `provenance_unknown`, to retry after the
    /// backfill.
    Unknown,
}

/// The targets of a handler run, as read again.
#[derive(Debug)]
pub(crate) struct Found {
    /// The Objects of each target, in `uses` order.
    pub(crate) targets: Vec<Vec<Loaded>>,
    /// The trust of each, from the Link that leads to it (none for `self`).
    pub(crate) trust: Vec<Vec<TargetTrust>>,
    /// `self` and the Objects along structural Links: what the `do` holds
    /// clean before clearing anything.
    pub(crate) clean: BTreeSet<u128>,
    /// The authors of everything the `do` reads (every attribute of every
    /// target it reads): with the acting principal, the authors of what its
    /// `op!` inputs carry.
    // Refs: plan 0.3; D12.
    pub(crate) read_authors: Authors,
    /// The authors of the Link each Object along a Link was reached by
    /// (`many` when not known): they go with its id into what an `op!`
    /// does with it.
    // Refs: review R4-1.
    pub(crate) link_authors: BTreeMap<u128, Authors>,
}

/// The causer, as the snapshot of its outbox row holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// Who caused the Event.
    pub(crate) actor: Actor,
    /// The groups of its roles then (`as: causer` rows only).
    groups: Option<BTreeSet<String>>,
    /// Its grant Links then, by id (`as: causer` rows only).
    grants: Option<BTreeSet<u128>>,
    /// An agent's delegated groups then.
    delegation: Option<BTreeSet<String>>,
    /// An agent set the Event off: it acted, or acted up the chain of
    /// handler runs that led to it (design §4.1).
    pub(crate) by_agent: bool,
}

impl Snapshot {
    /// Reads a stored `authority_snapshot` (v1). Anything else: `None`.
    pub(crate) fn parse(json: &Json) -> Option<Self> {
        if json.get("v").and_then(Json::as_i64) != Some(SNAPSHOT_VERSION) {
            return None;
        }
        let actor = actor_from(json.get("actor")?)?;
        let texts = |value: &Json| -> Option<BTreeSet<String>> {
            value
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let groups = match json.get("groups") {
            None => None,
            Some(value) => Some(texts(value)?),
        };
        let grants = match json.get("grants") {
            None => None,
            Some(value) => Some(
                value
                    .as_array()?
                    .iter()
                    .map(|v| v.as_str().and_then(parse_uuid))
                    .collect::<Option<BTreeSet<u128>>>()?,
            ),
        };
        let delegation = match json.get("delegation") {
            None | Some(Json::Null) => None,
            Some(value) => Some(texts(value)?),
        };
        // Written by `write_outbox`; a `Tick`'s snapshot has none (no
        // agent sets a `Tick` off).
        let by_agent = match json.get("by_agent") {
            None => false,
            Some(value) => value.as_bool()?,
        };
        Some(Self {
            actor,
            groups,
            grants,
            delegation,
            by_agent,
        })
    }
}

/// Whether `actor` is an agent: an `Agent` principal, or anything acting
/// for a person (design §4.1). The base's `System` acting for a role (a
/// handler `as: system`) is not one.
pub(crate) fn acts_as_agent(actor: Actor) -> bool {
    actor.principal.kind == PrincipalKind::Agent
        || matches!(actor.on_behalf_of, Some(Delegator::Person(_)))
}

fn principal_json(principal: Principal) -> Json {
    json!({ "kind": principal.kind.as_str(), "id": uuid_text(principal.id) })
}

fn actor_json(actor: Actor) -> Json {
    let behalf = match actor.on_behalf_of {
        None => Json::Null,
        Some(delegator) => {
            json!({ "kind": delegator.kind_str(), "id": uuid_text(delegator.id()) })
        }
    };
    json!({ "principal": principal_json(actor.principal), "on_behalf_of": behalf })
}

fn actor_from(json: &Json) -> Option<Actor> {
    let principal = json.get("principal")?;
    let kind = PrincipalKind::parse(principal.get("kind")?.as_str()?)?;
    let id = parse_uuid(principal.get("id")?.as_str()?)?;
    let on_behalf_of = match json.get("on_behalf_of")? {
        Json::Null => None,
        behalf => Some(Delegator::parse(
            behalf.get("kind")?.as_str()?,
            parse_uuid(behalf.get("id")?.as_str()?)?,
        )?),
    };
    Some(Actor {
        principal: Principal { kind, id },
        on_behalf_of,
    })
}

/// Whether an Event of `kind` wakes a handler listening to `on`
/// (case-sensitive, design §5). A `Tick` is woken by its schedule only.
fn wakes(kind: &str, on: &On) -> bool {
    let Some(on) = on.event() else {
        return false;
    };
    kind.split_once('.')
        .is_some_and(|(subject, change)| subject == on.subject && change == on.change)
}

/// An Event of the base about a handler run: its name, the Event it ran
/// for (`event`, its seq) or the `Tick` (`tick`, when it was due, in µs)
/// and a reason code, never a value.
// Refs: D4.
pub(crate) fn handler_draft(kind: &str, handler: &str, at: Option<EventAt>, code: &str) -> Draft {
    let actor = Actor {
        principal: roles::system_principal(),
        on_behalf_of: None,
    };
    let authors = BTreeSet::from([actor.principal]);
    let field = |value: Vec<u8>| DraftField {
        value,
        authors: authors.clone(),
    };
    let mut fields = BTreeMap::from([
        ("handler".to_owned(), field(handler.as_bytes().to_vec())),
        ("code".to_owned(), field(code.as_bytes().to_vec())),
    ]);
    match at {
        Some(EventAt::Seq(seq)) => {
            fields.insert("event".to_owned(), field(seq.to_string().into_bytes()));
        }
        Some(EventAt::Tick(micros)) => {
            fields.insert("tick".to_owned(), field(micros.to_string().into_bytes()));
        }
        None => {}
    }
    Draft {
        kind: kind.to_owned(),
        actor,
        origin: EventOrigin::System,
        cause: None,
        fields,
    }
}

/// The statement's time, in µs since 1970, read once per write.
async fn statement_micros(tx: &Transaction<'_>, base: &mut Option<i64>) -> Result<i64, Error> {
    if let Some(now) = *base {
        return Ok(now);
    }
    let row = tx
        .query_one(
            "SELECT (extract(epoch FROM statement_timestamp()) * 1000000)::bigint",
            &[],
        )
        .await?;
    let now: i64 = row.try_get(0)?;
    *base = Some(now);
    Ok(now)
}

/// When the row of a handler with `after` is due, in µs: the
/// statement's time plus the duration, or that many business days later
/// at the same local time. `None` past the ceilings (`MAX_AFTER`,
/// `MAX_BUSINESS_DAYS`, `MAX_AFTER_DAYS`): the row is born `dead`
/// (`after_too_far`). The macros refuse those values; a `HandlerMeta`
/// written by hand meets this.
// Refs: D5.
async fn after_due(
    tx: &Transaction<'_>,
    base: &mut Option<i64>,
    after: After,
) -> Result<Option<i64>, Error> {
    let now = statement_micros(tx, base).await?;
    match after {
        After::Duration { secs } => {
            if secs > MAX_AFTER.as_secs() {
                return Ok(None);
            }
            let micros = i64::try_from(secs)
                .ok()
                .and_then(|s| s.checked_mul(1_000_000))
                .and_then(|m| now.checked_add(m));
            Ok(micros)
        }
        After::BusinessDays { days, calendar } => {
            if days > MAX_BUSINESS_DAYS {
                return Ok(None);
            }
            schedule::business_days_due(tx, now, days, calendar).await
        }
    }
}

/// Where an Operation's Events sit in a chain of handler runs: how deep
/// their rows are, and whether an agent set the chain off.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chain {
    /// The depth of the rows the Operation writes.
    pub(crate) depth: i32,
    /// An agent acted up the chain.
    pub(crate) by_agent: bool,
}

/// The snapshot of a `Tick` row: the root's `System`, which no one is.
// Refs: RV-25.
pub(crate) fn system_snapshot() -> Json {
    let actor = Actor {
        principal: roles::system_principal(),
        on_behalf_of: None,
    };
    json!({ "v": SNAPSHOT_VERSION, "actor": actor_json(actor) })
}

/// The `Tick` handlers of `handlers`, with their schedules.
pub(crate) fn ticks(
    handlers: &'static [HandlerRun],
) -> impl Iterator<Item = (&'static str, &'static TickMeta)> {
    handlers.iter().filter_map(|h| match &h.meta.on {
        On::Tick(tick) => Some((h.meta.name, tick)),
        On::Event(_) => None,
    })
}

/// How far ahead of the database's clock a process may have started and
/// still be believed as a writer of schedules, in µs.
// Refs: D-0070.
const MAX_CLOCK_AHEAD_MICROS: i64 = crate::worker::MAX_CLOCK_AHEAD.as_micros() as i64;

/// Domain of a schedule's identity.
// Refs: D-0067.
const SPEC_DOMAIN: &[u8] = b"aprumo/tick-spec/v1";

/// The identity of a `Tick`'s schedule: SHA-256, in hex, of its
/// cron as written and the zone it is read in, each with its length. Two
/// binaries that read a schedule the same way give it the same identity.
// Refs: D-0067.
pub(crate) fn tick_spec(tick: &TickMeta) -> String {
    let mut hasher = Sha256::new();
    hasher.update(SPEC_DOMAIN);
    for part in [tick.text, tick.zone_name()] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// This binary's `Tick`s as the writer of schedules: each one's name,
/// identity and schedule, and when its process started (µs since 1970),
/// which orders binaries.
// Refs: D-0067.
pub(crate) struct TickSet {
    pub(crate) names: Vec<&'static str>,
    pub(crate) specs: Vec<String>,
    pub(crate) ticks: Vec<&'static TickMeta>,
    pub(crate) since: i64,
}

impl TickSet {
    /// The `Tick` named `name` whose schedule has identity `spec`: one this
    /// binary fires.
    pub(crate) fn find(&self, name: &str, spec: &str) -> Option<&'static TickMeta> {
        let index = self.names.iter().position(|n| *n == name)?;
        let same = self.specs.get(index).is_some_and(|s| s == spec);
        self.ticks.get(index).copied().filter(|_| same)
    }
}

/// Brings `root`'s schedules in line with `set` when `set`'s process
/// started after the one that last did: a missing schedule is
/// written, one of another identity is moved to its first firing after now
/// (for this binary's cron), and the root remembers `set.since`. A process
/// that started earlier (an old binary still running in a deploy) changes
/// nothing, so two binaries never rewrite each other back and forth; the
/// one started last wins. A cron with no firing left is scheduled at
/// `infinity`. A schedule of a handler `set` does not know is left alone.
/// Returns how many schedules it wrote.
// Refs: D-0067.
pub(crate) async fn sync_schedules(
    tx: &Transaction<'_>,
    root: RootId,
    set: &TickSet,
) -> Result<u64, Error> {
    let root_text = uuid_text(root.raw());
    tx.execute(
        "INSERT INTO aprumo.work_index (root, pending) VALUES ($1::text::uuid, 0)
         ON CONFLICT (root) DO NOTHING",
        &[&root_text],
    )
    .await?;
    let row = tx
        .query_one(
            "SELECT ticks_since FROM aprumo.work_index WHERE root = $1::text::uuid FOR UPDATE",
            &[&root_text],
        )
        .await?;
    let since: Option<i64> = row.try_get(0)?;
    let row = tx
        .query_one(
            "SELECT (extract(epoch FROM clock_timestamp()) * 1000000)::bigint",
            &[],
        )
        .await?;
    let now: i64 = row.try_get(0)?;
    // A start ahead of the database's clock by more than MAX_CLOCK_AHEAD
    // is not believed (D-0070): this process never aligns, and one written
    // by such a process does not stop the others.
    let ahead = |micros: i64| micros > now.saturating_add(MAX_CLOCK_AHEAD_MICROS);
    if ahead(set.since) {
        return Ok(0);
    }
    if since.is_some_and(|since| !ahead(since) && since >= set.since) {
        return Ok(0);
    }
    let mut written = 0;
    for ((name, spec), tick) in set.names.iter().zip(&set.specs).zip(&set.ticks) {
        let next = schedule::next_tick(tx, now, tick).await?;
        written += tx
            .execute(
                "INSERT INTO aprumo.schedules AS s (root, handler, spec, next_at)
                 VALUES ($1::text::uuid, $2, $3,
                         coalesce(timestamptz 'epoch' + $4::bigint * interval '1 microsecond',
                                  'infinity'))
                 ON CONFLICT (root, handler) DO UPDATE
                     SET spec = EXCLUDED.spec, next_at = EXCLUDED.next_at
                     WHERE s.spec <> EXCLUDED.spec",
                &[&root_text, name, spec, &next],
            )
            .await?;
    }
    tx.execute(
        "UPDATE aprumo.work_index SET ticks_since = $2 WHERE root = $1::text::uuid",
        &[&root_text, &set.since],
    )
    .await?;
    refresh_index_tick(tx, root, set).await?;
    Ok(written)
}

/// The index's next firing for `root`: the earliest `next_at` among the
/// schedules of the handlers this binary knows. One it reads differently
/// counts too, but never before `SKIPPED_TICK_BACKOFF` from now:
/// the root is still found, and the skip reported
/// (`Report::skipped_ticks`, `worker::skipped_ticks`), at the back
/// of the round, so such roots never starve the partition's rows. A
/// handler it does not know waits for a binary that knows it.
// Refs: D-0072; D-0070; D4.
pub(crate) async fn refresh_index_tick(
    tx: &Transaction<'_>,
    root: RootId,
    set: &TickSet,
) -> Result<(), Error> {
    tx.execute(
        "UPDATE aprumo.work_index
         SET next_tick = (
             SELECT min(CASE WHEN s.spec = ($3::text[])[array_position($2::text[], s.handler)]
                             THEN s.next_at
                             ELSE greatest(s.next_at, now() + make_interval(secs => $4)) END)
             FROM aprumo.schedules s
             WHERE s.root = $1::text::uuid AND s.handler = ANY($2::text[]))
         WHERE root = $1::text::uuid",
        &[
            &uuid_text(root.raw()),
            &set.names,
            &set.specs,
            &crate::worker::SKIPPED_TICK_BACKOFF.as_secs_f64(),
        ],
    )
    .await?;
    Ok(())
}

/// One outbox row about to be written.
struct NewRow<'a> {
    seq: u64,
    kind: &'a str,
    subject: u128,
    handler: &'static HandlerRun,
    snapshot: Json,
    /// When it is due, in µs since 1970 (`after:`); `None`: now.
    due: Option<i64>,
    dead: Option<&'static str>,
}

impl Executor {
    /// The listed handler named `name`.
    pub(crate) fn handler_run(&self, name: &str) -> Option<&'static HandlerRun> {
        self.declarations
            .handlers
            .iter()
            .find(|h| h.meta.name == name)
    }

    /// The listed Operation `(type path, short)`: what runs it.
    pub(crate) fn runnable(&self, op: (&str, &str)) -> Option<&'static Runnable> {
        let operations = self.declarations.operations;
        let index = operations
            .iter()
            .position(|o| same_name(o.on, op.0) && same_name(o.short, op.1))?;
        self.declarations.runnables.get(index).copied().flatten()
    }

    /// The catalog's calendars.
    pub(crate) fn calendars(&self) -> &'static [aprumo::schedule::CalendarMeta] {
        self.declarations.calendars
    }

    /// The catalog's `Tick`s as the writer of schedules.
    // Refs: D-0067.
    pub(crate) fn tick_set(&self) -> TickSet {
        let mut set = TickSet {
            names: Vec::new(),
            specs: Vec::new(),
            ticks: Vec::new(),
            since: self.started,
        };
        for (name, tick) in ticks(self.declarations.handlers) {
            set.names.push(name);
            set.specs.push(tick_spec(tick));
            set.ticks.push(tick);
        }
        set
    }

    /// Brings `root`'s schedules in line with the catalog's `Tick`s now,
    /// as the worker does when it visits a root: writes the root's
    /// row of the worker's index if it has none, each missing schedule
    /// starts at its first firing after now, one of another identity (a
    /// changed cron or zone) is moved to it. Nothing changes when a process
    /// started later already did it. `create_root` does this for a new
    /// root. **Call it once per root created before 0.3.0**:
    /// a root with no row in the worker's index (one that never
    /// woke a handler) is invisible to the worker, which cannot schedule
    /// its `Tick`s by itself. Returns how many schedules it wrote.
    // Refs: D-0067; D-0071.
    pub async fn schedule(&self, client: &mut Client, root: RootId) -> Result<u64, ExecError> {
        let set = self.tick_set();
        let tx = begin_root(client, root).await?;
        let written = sync_schedules(&tx, root, &set).await?;
        tx.commit().await?;
        Ok(written)
    }

    /// Whether some Operation handler `run` declares (its `calls`) gives or
    /// takes a membership: its transaction takes the membership lock
    /// exclusive.
    pub(crate) fn handler_gives_membership(&self, run: &HandlerRun) -> bool {
        run.meta
            .calls
            .iter()
            .filter_map(|op| self.runnable(*op))
            .any(super::gives_membership)
    }

    /// Step 10 of [`Executor::run`]: one outbox row per (Event, handler)
    /// whose `on` matches, `depth` deep, with the snapshot
    /// of the causer's authority. A row is born `dead`, with its
    /// Event, past [`MAX_HANDLER_DEPTH`], for a `causer` handler whose
    /// causer is the base itself (it has no authority of its own), or
    /// past [`MAX_SNAPSHOT_GRANTS`]. Past [`MAX_PENDING_PER_ROOT`] rows due
    /// in the root, the whole Operation is refused (`TooManyPending`); past
    /// [`MAX_WAITING_PER_ROOT`] rows of an `after` waiting, too
    /// (`TooManyWaiting`).
    // Refs: plan 0.3; RV-23; RV-26; S7; D-0068.
    pub(super) async fn write_outbox(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        actor: Actor,
        authority: &Authority,
        chain: Chain,
        events: &[(u64, String, u128)],
    ) -> Result<(), ExecError> {
        let Chain { depth, by_agent } = chain;
        // An agent acts, or acted up the chain (design §4.1): every row
        // says so, whatever authority its handler has.
        let by_agent = by_agent || acts_as_agent(actor);
        let mut rows: Vec<NewRow<'_>> = Vec::new();
        let system_snapshot = json!({
            "v": SNAPSHOT_VERSION,
            "actor": actor_json(actor),
            "by_agent": by_agent,
        });
        let mut causer_snapshot: Option<Result<Json, &'static str>> = None;
        // The statement's time, in µs, read once if some handler waits.
        let mut base: Option<i64> = None;
        for (seq, kind, subject) in events {
            for handler in self.declarations.handlers {
                if !wakes(kind, &handler.meta.on) {
                    continue;
                }
                let (snapshot, refused) = match handler.meta.authority {
                    Acts::System { .. } => (system_snapshot.clone(), None),
                    Acts::Causer => {
                        if causer_snapshot.is_none() {
                            let mut taken =
                                self.causer_snapshot(tx, root, actor, authority).await?;
                            if let Ok(Json::Object(map)) = &mut taken {
                                map.insert("by_agent".to_owned(), Json::Bool(by_agent));
                            }
                            causer_snapshot = Some(taken);
                        }
                        match &causer_snapshot {
                            Some(Ok(snapshot)) => (snapshot.clone(), None),
                            Some(Err(code)) => (system_snapshot.clone(), Some(*code)),
                            None => (system_snapshot.clone(), Some("snapshot_missing")),
                        }
                    }
                };
                // `after:` (D5): due later, or past MAX_AFTER_DAYS born dead.
                let (due, far) = match handler.meta.after {
                    None => (None, None),
                    Some(after) => match after_due(tx, &mut base, after).await? {
                        Some(due) => (Some(due), None),
                        None => (None, Some("after_too_far")),
                    },
                };
                let dead = match depth > MAX_HANDLER_DEPTH {
                    true => Some("too_deep"),
                    false => refused.or(far),
                };
                rows.push(NewRow {
                    seq: *seq,
                    kind,
                    subject: *subject,
                    handler,
                    snapshot,
                    due,
                    dead,
                });
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        let root_text = uuid_text(root.raw());
        // Rows due now are the queue (`pending`); rows of an `after` wait
        // apart (`waiting`, D-0068), each under its own ceiling.
        let live = |waits: bool| {
            rows.iter()
                .filter(move |r| r.dead.is_none() && r.due.is_some() == waits)
        };
        let pending = i64::try_from(live(false).count()).map_err(|_| ExecError::TooManyPending)?;
        let waiting = i64::try_from(live(true).count()).map_err(|_| ExecError::TooManyWaiting)?;
        if pending > MAX_PENDING_PER_ROOT {
            return Err(ExecError::TooManyPending);
        }
        if waiting > MAX_WAITING_PER_ROOT {
            return Err(ExecError::TooManyWaiting);
        }
        if pending + waiting > 0 {
            // The counters, not count(*) (RV-22): they go up here and down
            // where a row stops being pending.
            let counted = tx
                .query_opt(
                    "INSERT INTO aprumo.work_index AS w (root, pending, waiting, next_due)
                     VALUES ($1::text::uuid, $2, $3, statement_timestamp())
                     ON CONFLICT (root) DO UPDATE
                         SET pending = w.pending + EXCLUDED.pending,
                             waiting = w.waiting + EXCLUDED.waiting,
                             next_due = CASE WHEN w.pending + w.waiting = 0 THEN EXCLUDED.next_due
                                             ELSE least(w.next_due, EXCLUDED.next_due) END
                         WHERE w.pending + EXCLUDED.pending <= $4
                           AND w.waiting + EXCLUDED.waiting <= $5
                     RETURNING pending",
                    &[
                        &root_text,
                        &pending,
                        &waiting,
                        &MAX_PENDING_PER_ROOT,
                        &MAX_WAITING_PER_ROOT,
                    ],
                )
                .await?;
            if counted.is_none() {
                // Which ceiling: the queue's first, as it was checked first.
                let row = tx
                    .query_one(
                        "SELECT pending + $2 > $3 FROM aprumo.work_index WHERE root = $1::text::uuid",
                        &[&root_text, &pending, &MAX_PENDING_PER_ROOT],
                    )
                    .await?;
                let full: bool = row.try_get(0)?;
                return Err(match full {
                    true => ExecError::TooManyPending,
                    false => ExecError::TooManyWaiting,
                });
            }
        }
        let mut dead_events = Vec::new();
        for row in &rows {
            let seq = i64::try_from(row.seq).map_err(|_| ExecError::Conflict)?;
            let state = match row.dead {
                Some(_) => "dead",
                None => "pending",
            };
            tx.execute(
                "INSERT INTO aprumo.outbox
                     (root, id, event_seq, kind, subject, handler, state, due_at, depth,
                      authority_snapshot, reason, finished_at, waits)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5::text::uuid, $6, $7,
                         coalesce(timestamptz 'epoch' + $11::bigint * interval '1 microsecond',
                                  statement_timestamp()),
                         $8, $9, $10,
                         CASE WHEN $7 = 'pending' THEN NULL ELSE statement_timestamp() END,
                         $12)",
                &[
                    &root_text,
                    &uuid_text(new_id()?),
                    &seq,
                    &row.kind,
                    &uuid_text(row.subject),
                    &row.handler.meta.name,
                    &state,
                    &depth,
                    &row.snapshot,
                    &row.dead,
                    &row.due,
                    &(row.dead.is_none() && row.due.is_some()),
                ],
            )
            .await?;
            if let Some(code) = row.dead {
                dead_events.push(handler_draft(
                    DEAD_EVENT,
                    row.handler.meta.name,
                    Some(EventAt::Seq(row.seq)),
                    code,
                ));
            }
        }
        // Rows due later (`after`) move the index's next due time.
        if pending + waiting > 0 {
            crate::worker::next_due(tx, root).await?;
        }
        chain::append_all(tx, root, dead_events).await?;
        Ok(())
    }

    /// The v1 snapshot of whom an `as: causer` handler will act for: the
    /// groups of its roles, its delegation (an agent), the ids of its grant
    /// Links. Refused (the row is born `dead`) for the base itself, or past
    /// [`MAX_SNAPSHOT_GRANTS`].
    async fn causer_snapshot(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        actor: Actor,
        authority: &Authority,
    ) -> Result<Result<Json, &'static str>, ExecError> {
        if actor.principal.kind == PrincipalKind::System {
            return Ok(Err("system_causer"));
        }
        let groups: BTreeSet<&str> = authority
            .roles
            .iter()
            .flat_map(|r| self.catalog.groups_of_role(r))
            .collect();
        let grant_links: Vec<&str> = self
            .declarations
            .links
            .iter()
            .filter(|l| l.kind == aprumo::catalog::LinkKind::Grant)
            .map(|l| l.name)
            .collect();
        // One row past the ceiling tells it is passed.
        let ceiling = i64::try_from(MAX_SNAPSHOT_GRANTS + 1).unwrap_or(i64::MAX);
        let rows = tx
            .query(
                "SELECT l.id::text FROM aprumo.links l
                 JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
                 WHERE l.root = $1::text::uuid AND l.to_id = $2::text::uuid
                   AND l.type = ANY($3::text[]) AND p.type = $4 AND p.attrs ->> 'kind' = $5
                 ORDER BY l.id LIMIT $6",
                &[
                    &uuid_text(root.raw()),
                    &uuid_text(authority.holder.id),
                    &grant_links,
                    &roles::PRINCIPAL_TYPE,
                    &authority.holder.kind.as_str(),
                    &ceiling,
                ],
            )
            .await?;
        if rows.len() > MAX_SNAPSHOT_GRANTS {
            return Ok(Err("snapshot_too_large"));
        }
        let mut grants = Vec::with_capacity(rows.len());
        for row in &rows {
            let text: String = row.try_get(0)?;
            let Some(id) = parse_uuid(&text) else {
                continue;
            };
            // A causer that is itself a handler run counts only the grants
            // its own snapshot let through: never wider than that.
            if authority
                .grants
                .as_ref()
                .is_some_and(|only| !only.contains(&id))
            {
                continue;
            }
            grants.push(uuid_text(id));
        }
        let delegation = authority
            .delegated
            .as_ref()
            .map(|groups| groups.iter().cloned().collect::<Vec<String>>());
        Ok(Ok(json!({
            "v": SNAPSHOT_VERSION,
            "actor": actor_json(actor),
            "groups": groups.into_iter().collect::<Vec<&str>>(),
            "grants": grants,
            "delegation": delegation,
        })))
    }

    /// `as: causer`: the causer's authority now,
    /// within its snapshot. A role counts only if all its groups were the
    /// causer's then; a grant only if it is one of the snapshot's. Refused
    /// (`dead`, with the reason): the base itself as causer, a causer
    /// who no longer authenticates (`causer_unauthenticated`: no identity
    /// linked, or an agent whose person has none or whose delegation
    /// ended), a delegation that changed.
    // Refs: plan 0.3; D7; RV-26; S7.
    pub(crate) async fn causer_as(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        snapshot: &Snapshot,
    ) -> Result<Result<HandlerAs, &'static str>, ExecError> {
        if snapshot.actor.principal.kind == PrincipalKind::System {
            return Ok(Err("system_causer"));
        }
        let (Some(groups), Some(grants)) = (&snapshot.groups, &snapshot.grants) else {
            return Ok(Err("snapshot_illegible"));
        };
        let caller = Caller {
            root,
            actor: snapshot.actor,
            // Never a step-up (D7).
            step_up_at: None,
        };
        let mut authority = match self.authority(tx, root, caller).await {
            Ok(authority) => authority,
            Err(ExecError::Unauthenticated) => return Ok(Err("causer_unauthenticated")),
            Err(error) => return Err(error),
        };
        // Who has no identity linked any more is not authenticated (design
        // §12.1): the handler acts for nobody (an agent's person is checked
        // by `authority`; here, the causer itself).
        if !roles::has_identity(tx, root, snapshot.actor.principal).await? {
            return Ok(Err("causer_unauthenticated"));
        }
        if authority.delegated != snapshot.delegation {
            return Ok(Err("delegation_changed"));
        }
        let catalog = &self.catalog;
        authority.roles.retain(|role| {
            catalog
                .groups_of_role(role)
                .iter()
                .all(|g| groups.contains(*g))
        });
        authority.grants = Some(grants.clone());
        Ok(Ok(HandlerAs { caller, authority }))
    }

    /// `as: system(owner: ...)`: the root's
    /// `System` principal with the groups of `owner`, no grant. The ceiling
    /// `ops` is the worker's to check, call by call.
    // Refs: plan 0.3; D7; RV-25.
    pub(crate) async fn system_as(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        owner: &str,
    ) -> Result<Result<HandlerAs, &'static str>, ExecError> {
        let Some(role) = self.catalog.roles.iter().find(|r| r.name == owner) else {
            return Ok(Err("unknown_owner"));
        };
        roles::ensure_system(tx, root).await?;
        let system = roles::system_principal();
        let caller = Caller {
            root,
            actor: Actor {
                principal: system,
                on_behalf_of: Some(Delegator::Role(roles::role_id(role.name))),
            },
            step_up_at: None,
        };
        let authority = Authority {
            holder: system,
            roles: vec![role.name.to_owned()],
            delegated: None,
            agent: None,
            grants: Some(BTreeSet::new()),
        };
        Ok(Ok(HandlerAs { caller, authority }))
    }

    /// Reads a handler's `uses` again, as it runs: `self`
    /// (the Event's Object) and the Objects of the Links from it, each
    /// locked in canonical order and authorized for its mode (`read` or
    /// `reference`) with the handler's authority. `self` must at least be
    /// referenced, and every other Object a path goes through must be read
    /// (design §12). Missing or unreadable: [`TargetsRead::Skipped`]; a
    /// shape or type the base does not run: [`TargetsRead::Refused`].
    ///
    /// Each Object along a Link gets its trust from the Link's provenance:
    /// `by_causer` when the causer alone wrote it,
    /// `trusted` by the handler's authority (the owner role, for `system`). A
    /// structural Link an agent wrote, one imported, or one whose
    /// provenance is not known (written before 0.3.0 and not backfilled)
    /// is not clean: [`TargetsRead::Skipped`], `untrusted`.
    // Refs: plan 0.3; D6; RV-7; RV-29; RV-16.
    pub(crate) async fn handler_targets(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        acting: &HandlerAs,
        targets: &'static [Target],
        subject: u128,
        trust: TrustBy<'_>,
    ) -> Result<TargetsRead, ExecError> {
        let TrustBy { causer, owner } = trust;
        for target in targets {
            if !matches!(target.origin, Origin::SelfObject) {
                return Ok(TargetsRead::Refused("target_shape"));
            }
            let along_links = target.steps.iter().all(|step| match step {
                PathStep::Links(_) | PathStep::To => true,
                PathStep::Parent | PathStep::Children(_) => false,
            });
            if !along_links {
                return Ok(TargetsRead::Refused("target_shape"));
            }
        }
        let Some(row) = self.read_row(tx, root, subject, None).await? else {
            return Ok(TargetsRead::Skipped("target_missing"));
        };
        let Some(self_type) = self.type_meta(&row.type_name) else {
            return Ok(TargetsRead::Refused("target_type"));
        };
        let this = Loaded {
            id: subject,
            attrs: row.attrs,
            provenance: row.provenance,
        };
        let holder = acting.authority.holder;
        let no_input = InputValues::new();
        let mut found = Vec::with_capacity(targets.len());
        for target in targets {
            if target.type_name.is_some_and(|t| t != self_type.name) && target.steps.is_empty() {
                return Ok(TargetsRead::Refused("target_type"));
            }
            found.push(resolve(tx, root, target, &this, false, holder, &no_input).await?);
        }
        // Lock in canonical order (reads share), then resolve again: a
        // path that changed in between counts as missing.
        let mut requests = vec![(subject, Strength::Share)];
        for resolved in &found {
            requests.extend(resolved.ids.iter().map(|id| (*id, Strength::Share)));
            requests.extend(resolved.through.iter().map(|id| (*id, Strength::Share)));
        }
        let authorized: BTreeSet<u128> = requests.iter().map(|(id, _)| *id).collect();
        let chains = ancestors_of(tx, root, &authorized).await?;
        for chain in chains.values() {
            requests.extend(chain.iter().skip(1).map(|a| (*a, Strength::Share)));
        }
        let order = lock_order(&requests);
        if order.len() > super::MAX_READS {
            return Ok(TargetsRead::Refused("too_many_reads"));
        }
        let mut rows = BTreeMap::new();
        for (id, strength) in order {
            let Some(row) = self.read_row(tx, root, id, Some(strength)).await? else {
                return Ok(TargetsRead::Skipped("target_missing"));
            };
            rows.insert(id, row);
        }
        for (target, resolved) in targets.iter().zip(&found) {
            let again = resolve(tx, root, target, &this, false, holder, &no_input).await?;
            if again != *resolved {
                return Ok(TargetsRead::Skipped("target_changed"));
            }
        }
        let only = acting.authority.grants.clone();
        let mut scope = Scope {
            tx,
            root,
            caller: aprumo::authz::Caller {
                principal: match acting.authority.agent {
                    Some(_) => holder,
                    None => acting.caller.actor.principal,
                },
                root,
                roles: acting.authority.roles.clone(),
                delegated: acting.authority.delegated.clone(),
            },
            agent: acting.authority.agent,
            policies: self.policies(tx, root).await?,
            held: BTreeMap::new(),
            cedar_links: BTreeMap::new(),
            entry: aprumo::authz::Entry::Handler,
        };
        let everyone: Vec<u128> = chains
            .values()
            .flatten()
            .copied()
            .collect::<BTreeSet<u128>>()
            .into_iter()
            .collect();
        let all_held = self
            .grants_on(tx, root, holder, only.as_ref(), &everyone)
            .await?;
        for (id, chain) in &chains {
            let held = all_held
                .iter()
                .filter(|h| chain.contains(&h.at))
                .copied()
                .collect();
            scope.held.insert(*id, held);
        }
        // `self`: referenced at least, whatever `uses` declares.
        let reference = format!("{}.reference", snake(self_type.name));
        let read = format!("{}.read", snake(self_type.name));
        let this_seen = self
            .allows(&scope, &reference, self_type, &this, &[], BTreeMap::new())
            .await?
            || self
                .allows(&scope, &read, self_type, &this, &[], BTreeMap::new())
                .await?;
        if !this_seen {
            return Ok(TargetsRead::Skipped("target_unreadable"));
        }
        let through: BTreeSet<u128> = found
            .iter()
            .flat_map(|r| r.through.iter().copied())
            .filter(|id| *id != subject)
            .collect();
        for id in through {
            let Some(row) = rows.get(&id) else {
                return Ok(TargetsRead::Skipped("target_missing"));
            };
            let Some(meta) = self.type_meta(&row.type_name) else {
                return Ok(TargetsRead::Refused("target_type"));
            };
            let object = Loaded::new(id, row.attrs.clone());
            let read = format!("{}.read", snake(&row.type_name));
            if !self
                .allows(&scope, &read, meta, &object, &[], BTreeMap::new())
                .await?
            {
                return Ok(TargetsRead::Skipped("target_unreadable"));
            }
        }
        let mut loaded = Vec::with_capacity(targets.len());
        let mut trust = Vec::with_capacity(targets.len());
        let mut clean = BTreeSet::from([subject]);
        let mut read_authors = Authors::Listed(BTreeSet::new());
        let mut link_authors: BTreeMap<u128, Authors> = BTreeMap::new();
        for (target, resolved) in targets.iter().zip(&found) {
            let mut objects = Vec::with_capacity(resolved.ids.len());
            let mut trusts = Vec::with_capacity(resolved.ids.len());
            let link = target.steps.iter().rev().find_map(|step| match step {
                PathStep::Links(link) => Some(*link),
                _ => None,
            });
            for id in &resolved.ids {
                let Some(row) = rows.get(id) else {
                    return Ok(TargetsRead::Skipped("target_missing"));
                };
                let object = Loaded {
                    id: *id,
                    attrs: row.attrs.clone(),
                    provenance: row.provenance.clone(),
                };
                if let Some(link) = link {
                    let written = link_provenance(tx, root, link.name, subject, *id).await?;
                    // No provenance stored yet (not backfilled): not judged.
                    // A structural Link waits for the backfill (`dead`,
                    // retried after it); a reference one is neither trusted
                    // nor known, and its id carries `many` authors.
                    let known = written.is_some();
                    let written = match written {
                        Some(written) => written,
                        None if link.structural => {
                            return Ok(TargetsRead::Unknown);
                        }
                        None => Provenance {
                            origin: EventOrigin::Imported,
                            authors: Authors::Many,
                            by: None,
                        },
                    };
                    // Clean only when a person or the base wrote it, and who
                    // is known (the backfill stores `by: null` when the
                    // Event that made it is gone).
                    let clean_origin = human_or_base(written.origin) && written.by.is_some();
                    if link.structural {
                        if !clean_origin {
                            return Ok(TargetsRead::Untrusted(target.name));
                        }
                        clean.insert(*id);
                    }
                    // For `system`, what the causer alone wrote is no reason
                    // to act (RV-7): `define_handler!` refuses asking it.
                    let by_causer =
                        owner.is_none() && clean_origin && written.authors.is_only(causer);
                    let trusted = match owner {
                        None => by_causer,
                        Some(owner) => {
                            clean_origin && owner_wrote(tx, root, owner, &written.authors).await?
                        }
                    };
                    trusts.push(TargetTrust {
                        by_causer,
                        trusted,
                        known,
                    });
                    link_authors
                        .entry(*id)
                        .or_insert_with(|| Authors::Listed(BTreeSet::new()))
                        .extend(&written.authors);
                }
                if target.has_read() {
                    for name in object.attrs.keys() {
                        read_authors.extend(&object.authors_of(name));
                    }
                }
                if !self
                    .modes_allowed(&scope, target, row, &object, &this, self_type)
                    .await?
                {
                    return Ok(TargetsRead::Skipped("target_unreadable"));
                }
                // A target the handler only references reaches the `do`
                // with no attribute: `reference` never shows values.
                let object = if target.has_read() {
                    object
                } else {
                    Loaded::new(object.id, BTreeMap::new())
                };
                objects.push(object);
            }
            loaded.push(objects);
            trust.push(trusts);
        }
        drop(scope);
        Ok(TargetsRead::Loaded(Found {
            targets: loaded,
            trust,
            clean,
            link_authors,
            read_authors,
        }))
    }

    /// Runs one Operation a handler asked for, in the worker's transaction
    /// (bound to `root`, membership lock taken), with the handler's
    /// authority. Its key is the base's own (`aprumo/handler/v1:...`):
    /// a second run of the same call answers the first outcome.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_handler_call(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        acting: &HandlerAs,
        origin: HandlerOrigin,
        this: u128,
        run: &'static Runnable,
        input: InputValues,
        once: Once<'_>,
    ) -> Result<Outcome, ExecError> {
        self.run_in(
            tx,
            root,
            acting.caller,
            acting.authority.clone(),
            Some(origin),
            Some(this),
            run,
            input,
            Some(once),
        )
        .await
    }

    /// `aprumo.handler.retry`: puts one `dead` outbox row back to `pending`
    /// (attempts from zero, due now), for the worker to run it again with
    /// the authority of then. A structural step: a person in the catalog's
    /// `role_admin` group, stepped up. A row born `dead` (too deep, caused
    /// by the base, a snapshot too large) is refused (`Conflict`): retrying
    /// it changes nothing. Not a `dead` row of the root: `NotFound`. Past
    /// [`MAX_PENDING_PER_ROOT`]: `TooManyPending`. Returns the seq of its
    /// Event.
    pub async fn retry_handler(
        &self,
        client: &mut tokio_postgres::Client,
        root: RootId,
        caller: Caller,
        row: u128,
    ) -> Result<u64, ExecError> {
        super::same_root(root, caller)?;
        let tx = self.structural(client, root, caller).await?;
        let root_text = uuid_text(root.raw());
        let found = tx
            .query_opt(
                "SELECT handler, coalesce(reason, '') FROM aprumo.outbox
                 WHERE root = $1::text::uuid AND id = $2::text::uuid AND state = 'dead'
                 FOR UPDATE",
                &[&root_text, &uuid_text(row)],
            )
            .await?;
        let Some(found) = found else {
            return Err(ExecError::NotFound);
        };
        let handler: String = found.try_get(0)?;
        let reason: String = found.try_get(1)?;
        if BORN_DEAD.contains(&reason.as_str()) {
            return Err(ExecError::Conflict);
        }
        let counted = tx
            .query_opt(
                "INSERT INTO aprumo.work_index AS w (root, pending, next_due)
                 VALUES ($1::text::uuid, 1, statement_timestamp())
                 ON CONFLICT (root) DO UPDATE
                     SET pending = w.pending + 1,
                         next_due = CASE WHEN w.pending + w.waiting = 0 THEN EXCLUDED.next_due
                                         ELSE least(w.next_due, EXCLUDED.next_due) END
                     WHERE w.pending + 1 <= $2
                 RETURNING pending",
                &[&root_text, &MAX_PENDING_PER_ROOT],
            )
            .await?;
        if counted.is_none() {
            return Err(ExecError::TooManyPending);
        }
        tx.execute(
            "UPDATE aprumo.outbox
             SET state = 'pending', attempts = 0, due_at = statement_timestamp(),
                 leased_until = NULL, lease_id = NULL, reason = NULL, finished_at = NULL,
                 waits = false
             WHERE root = $1::text::uuid AND id = $2::text::uuid",
            &[&root_text, &uuid_text(row)],
        )
        .await?;
        let fields = BTreeMap::from([
            ("handler".to_owned(), handler.into_bytes()),
            ("row".to_owned(), uuid_text(row).into_bytes()),
        ]);
        let event = chain::append(
            &tx,
            root,
            roles::structural_draft(RETRY_EVENT, caller.actor, None, fields),
        )
        .await?;
        tx.commit().await?;
        Ok(event.header.seq)
    }

    /// The `dead` rows of `root`, newest first, up to [`MAX_DEAD_ROWS`]:
    /// what an admin reads to decide a [`Executor::retry_handler`]. The
    /// same gate as the retry (a person in `role_admin`, stepped up): the
    /// rows tell which handlers of whom failed. Only reads: the membership
    /// lock is taken shared, as an Operation takes it, so reading never
    /// holds up the root. The next page: [`Executor::dead_handler_rows_after`].
    pub async fn dead_handler_rows(
        &self,
        client: &mut tokio_postgres::Client,
        root: RootId,
        caller: Caller,
    ) -> Result<Vec<DeadRow>, ExecError> {
        self.dead_page(client, root, caller, None).await
    }

    /// The `dead` rows of `root` after `after` (a row of the page before,
    /// [`DeadRow::cursor`]), newest first, up to [`MAX_DEAD_ROWS`]: rows
    /// born dead, however many, never hide older ones that a retry could
    /// run. The same gate as [`Executor::dead_handler_rows`].
    pub async fn dead_handler_rows_after(
        &self,
        client: &mut tokio_postgres::Client,
        root: RootId,
        caller: Caller,
        after: DeadCursor,
    ) -> Result<Vec<DeadRow>, ExecError> {
        self.dead_page(client, root, caller, Some(after)).await
    }

    async fn dead_page(
        &self,
        client: &mut tokio_postgres::Client,
        root: RootId,
        caller: Caller,
        after: Option<DeadCursor>,
    ) -> Result<Vec<DeadRow>, ExecError> {
        super::same_root(root, caller)?;
        let tx = self.admin_read(client, root, caller).await?;
        // The cursor carries `finished_at` in µs, exactly as stored.
        let (before_at, before_id) = match after {
            Some(cursor) => (Some(cursor.finished_at), Some(uuid_text(cursor.id))),
            None => (None, None),
        };
        let rows = tx
            .query(
                "SELECT id::text, handler, event_seq, coalesce(reason, ''), attempts,
                        (extract(epoch FROM tick_at) * 1000000)::bigint,
                        (extract(epoch FROM finished_at) * 1000000)::bigint
                 FROM aprumo.outbox
                 WHERE root = $1::text::uuid AND state = 'dead'
                   AND ($3::bigint IS NULL
                        OR finished_at < 'epoch'::timestamptz + $3::bigint * interval '1 microsecond'
                        OR (finished_at = 'epoch'::timestamptz + $3::bigint * interval '1 microsecond'
                            AND id > $4::text::uuid))
                 ORDER BY finished_at DESC, id LIMIT $2",
                &[&uuid_text(root.raw()), &MAX_DEAD_ROWS, &before_at, &before_id],
            )
            .await?;
        tx.commit().await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id: String = row.try_get(0)?;
            let event: Option<i64> = row.try_get(2)?;
            let reason: String = row.try_get(3)?;
            out.push(DeadRow {
                id: parse_uuid(&id).ok_or(ExecError::Conflict)?,
                handler: row.try_get(1)?,
                event: event.and_then(|e| u64::try_from(e).ok()),
                tick: row.try_get(5)?,
                born_dead: BORN_DEAD.contains(&reason.as_str()),
                reason,
                attempts: row.try_get(4)?,
                finished_at: row.try_get(6)?,
            });
        }
        Ok(out)
    }
}

/// The provenance of Link `link` from `from` to `to`, when kept (written
/// since 0.3.0, or backfilled).
async fn link_provenance(
    tx: &Transaction<'_>,
    root: RootId,
    link: &str,
    from: u128,
    to: u128,
) -> Result<Option<Provenance>, ExecError> {
    let row = tx
        .query_opt(
            "SELECT provenance FROM aprumo.links
             WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid AND to_id = $4::text::uuid",
            &[&uuid_text(root.raw()), &link, &uuid_text(from), &uuid_text(to)],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let json: Option<Json> = row.try_get(0)?;
    let Some(json) = json else {
        return Ok(None);
    };
    // Stored but unreadable: an error naming the Link, never `unknown`.
    match Provenance::from_json(&json) {
        Some(provenance) => Ok(Some(provenance)),
        None => Err(ExecError::StoredProvenance {
            object: to,
            attr: format!("link {link}"),
        }),
    }
}

/// Whether a write of this origin can be clean: never one by an agent
/// nor one imported.
// Refs: RV-16.
fn human_or_base(origin: EventOrigin) -> bool {
    matches!(origin, EventOrigin::Direct | EventOrigin::System)
}

/// Whether every author is a person who holds role `owner` now, or the
/// base writing for `owner`; never with authors not
/// known. The base writing for another owner, or the base before authors
/// were kept per owner, is not `owner`.
// Refs: RV-7; review R4-1.
async fn owner_wrote(
    tx: &Transaction<'_>,
    root: RootId,
    owner: &str,
    authors: &Authors,
) -> Result<bool, ExecError> {
    let Authors::Listed(authors) = authors else {
        return Ok(false);
    };
    if authors.is_empty() {
        return Ok(false);
    }
    let system = system_author(owner);
    for author in authors {
        if *author == system {
            continue;
        }
        if author.kind != PrincipalKind::Person {
            return Ok(false);
        }
        let held = roles::load(tx, root, *author).await?;
        if !held.iter().any(|role| role == owner) {
            return Ok(false);
        }
    }
    Ok(true)
}
