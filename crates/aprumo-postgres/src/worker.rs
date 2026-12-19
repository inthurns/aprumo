//! The worker: runs the handlers the outbox holds.
//!
//! A library, not a binary: the `do` of a handler is the app's code, so
//! the app runs the worker with its own [`Executor`], one process per
//! partition, on a Tokio runtime with timers enabled (`rt` and `time`:
//! [`run`] sleeps between idle rounds and keeps each row to its deadline).
//! Read [`run_pending`] top to bottom; for each outbox row, in order:
//!
//! 1. **Lease** the row, in a commit of its own: the oldest due `pending`
//!    row nobody holds (`FOR UPDATE SKIP LOCKED`) gets one more attempt, a
//!    lease (`leased_until`, a new `lease_id`) and its next due time
//!    already backed off (`RETRY_BASE · 2^(attempts − 1)`). A row past its
//!    attempts dies here instead, with its Event. Two workers never count
//!    the same attempt; a process that dies holding a lease only delays the
//!    row until the lease ends.
//! 2. **Work**, in one transaction of at most [`ROW_DEADLINE`]: the row
//!    again, only with our `lease_id` and an unexpired lease; whose
//!    authority the handler has (`causer`: snapshot ∩ now; `system`: the
//!    `owner`'s groups); its `uses` read again (missing or unreadable:
//!    `skipped`); its `do`, on a thread of its own, under [`DO_TIME_LIMIT`]
//!    (too slow or panicking: `dead`); every call checked against the
//!    handler's declaration; then every Operation, all or none, the
//!    deliveries, and the row `done`. An Operation a handler calls runs in
//!    this transaction: it has the row's [`ROW_DEADLINE`] (3 s), not the
//!    5 s of a direct call.
//! 3. A failure: transient (one of [`TRANSIENT_SQLSTATES`]) puts the row
//!    back to wait for its due time, keeping the SQLSTATE; anything else
//!    rolls everything back and marks the row `dead`, with its Event, in a
//!    transaction of its own.
//!
//! Before its rows, [`run_pending`] fires the root's due `Tick`s: one
//! outbox row per firing, in the transaction that moves the schedule to its
//! next firing after now, so firings missed while no worker ran are one
//! firing. A row of a handler with `after` is due when its `after` says;
//! the lease waits for it.
//!
//! Workers are partitioned by root: `aprumo_worker_<n>` logs in for
//! partition `n`, reads only its roots and, even with `app.root` of another
//! root, sees and writes nothing there.
//!
//! # Why a row ended so
//!
//! Each row that does not end `done` keeps a code (never a value) in the
//! outbox and in its Event (`aprumo.handler.skipped` or
//! `aprumo.handler.dead`, fields `handler`, `code`, and `event` or
//! `tick`). In 0.3 only a person of `role_admin`, stepped up, reads them
//! (`Executor::dead_handler_rows`, `Executor::dead_handler_rows_after`);
//! no route reads the Events, and the feed of 0.7 will show others only
//! that a run failed, never its code.
//!
//! | State | Code | Why | Comes back |
//! |---|---|---|---|
//! | `skipped` | `guard` | a `guard!` did not hold | no (not an error) |
//! | `skipped` | `target_missing` | `self` or a target no longer exists | no |
//! | `skipped` | `target_unreadable` | the handler's authority cannot read or reference a target now | no |
//! | `skipped` | `target_changed` | a target resolved again to another Object | no |
//! | `skipped` | `untrusted` | a target is not trusted (`if_trusted()?`, `if_authored_by_causer()?`, a structural Link written by an agent, imported or by an unknown writer); the Event names the target | no |
//! | `dead` | `causer_unauthenticated` | the causer (`as: causer`) has no identity left | `retry_handler` |
//! | `dead` | `delegation_changed` | the causer's delegation (an agent's) changed since the Event | `retry_handler` |
//! | `dead` | `system_causer` | an `as: causer` row whose causer is the base | `retry_handler` (also born so: see below) |
//! | `dead` | `unknown_owner`, `snapshot_illegible` | the `owner` role is not in the catalog; the stored snapshot does not read | `retry_handler` |
//! | `dead` | `provenance_unknown` | a Link the handler judged has no provenance stored yet | by itself, once, when `Executor::backfill_provenance` ends the root; else `retry_handler` |
//! | `dead` | `target_shape`, `target_type`, `too_many_reads` | a target not of the shape or type declared, or too many to read | `retry_handler` |
//! | `dead` | `do_timeout`, `do_panicked` | the `do` ran past [`DO_TIME_LIMIT`], or panicked | `retry_handler` |
//! | `dead` | `do_input`, `do_wrong_target`, `do_not_an_operation`, `too_many_effects` | the `do` built a bad input, used a target of another type, named no Operation, or asked past `MAX_CALLS_PER_RUN` | `retry_handler` |
//! | `dead` | `call_outside_calls`, `call_swapped`, `call_unlisted`, `call_outside_ops`, `call_sensitive`, `call_structural`, `call_creates`, `call_target`, `call_input` | a call that breaks the handler's declaration (a hand-written `HandlerRun`) | `retry_handler` |
//! | `dead` | `call_untrusted`, `trust_undeclared` | a call with a target or key field not clean nor trusted at that `op!`; a `.trust` the handler does not declare | `retry_handler` |
//! | `dead` | `deliver_by_agent` | a run an agent set off asked for a `deliver` (refused until the confirmations of 0.4) | `retry_handler` (dies again) |
//! | `dead` | `deliver_undeclared`, `deliver_untrusted`, `deliver_not_a_person`, `deliver_without_self` | a `deliver` the handler does not declare, to a person not clean, to someone not a person, or without `self` | `retry_handler` |
//! | `dead` | `tick_causer`, `tick_targets` | a `Tick` row with a causer or targets (a hand-written `HandlerRun`) | `retry_handler` |
//! | `dead` | `max_attempts`, `max_attempts:<SQLSTATE>` | the lease found it past its attempts; with the SQLSTATE of the last transient failure (`57014`: a statement cancelled at [`ROW_DEADLINE`]; `55P03`: a lock not had in time) | `retry_handler` |
//! | `dead` | `denied`, `not_found`, `unauthenticated`, `conflict`, `invariant`, `check_failed`, `step_up`, `input`, `apply`, `too_many_writes`, `too_deep_object`, `undeclared_effect`, `check_wrote`, `no_such_role`, `too_many_pending`, `too_many_waiting`, ... | an Operation the `do` called refused (the `ExecError`'s name in snake case) | `retry_handler` |
//! | `dead` | `storage_<SQLSTATE>`, `unknown_zone`, `storage` | a database error that is not transient (`storage_23505`), a calendar's zone unknown, another storage error | `retry_handler` |
//! | `dead`, born so | one of [`BORN_DEAD`]: `too_deep`, `system_causer`, `snapshot_too_large`, `snapshot_missing`, `after_too_far`, `malformed_row` | written dead by the Operation that woke it, or by the lease (`malformed_row`) | never (`retry_handler` answers `Conflict`) |
//!
//! A row of a handler this binary does not know (a deploy under way) is
//! given back, not marked: it spends an attempt each time, and dies
//! `max_attempts` if the deploy never ends.

use core::convert::Infallible;
use core::fmt;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use core::task::Poll;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use aprumo::decl::same_name;
use aprumo::event::DraftField;
use aprumo::handler::{
    Authority as Acts, Call, Calls, Delivery, EventAt, HandlerContext, HandlerEvent, HandlerRun,
    HandlerStop, On, TargetTrust, TrustAt, TrustCall,
};
use aprumo::id::RootId;
use aprumo::provenance::{Authors, system_author};
use aprumo::run::{InputValue, InputValues, Loaded, Origin, Runnable, check_field};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;
use tokio_postgres::tls::{MakeTlsConnect, TlsConnect};
use tokio_postgres::{CancelToken, Client, Socket, Transaction};

use std::collections::BTreeMap;

pub use crate::executor::BORN_DEAD;
use crate::executor::handler::{
    DEAD_EVENT, Found, SKIPPED_EVENT, Snapshot, TargetsRead, TrustBy, acts_as_agent, handler_draft,
    refresh_index_tick, sync_schedules, system_snapshot,
};
use crate::executor::inbox::{Delivered, MessageDraft, Recipient};
use crate::executor::{ExecError, Executor, HandlerOrigin, Once};
use crate::schedule::{self, ZoneError};
use crate::{Error, TRANSACTION_LIMIT_MS, begin_root, chain, new_id, parse_uuid, roles, uuid_text};

/// How many partitions the roots are spread over: the worker
/// roles are `aprumo_worker_0` to `aprumo_worker_3`. Migration 0012 writes
/// the same number in `aprumo.partition_of`; both change together, in a new
/// migration.
// Refs: B1; RV-21.
pub const PARTITION_COUNT: u32 = 4;
/// Most rows of one root a worker runs per round: the
/// fairness between roots.
// Refs: plan 0.3; D4.
pub const MAX_BATCH_PER_ROOT: u32 = 50;
/// Most attempts of a row: the lease that would pass it marks the row
/// `dead`.
// Refs: D4.
pub const MAX_ATTEMPTS: u32 = 10;
/// The wait after the first attempt; it doubles with each.
// Refs: D4.
pub const RETRY_BASE: Duration = Duration::from_secs(10);
/// The shortest lease: twice the 5 s a transaction may last, so a
/// lease never ends while its work may still commit.
// Refs: RV-19.
pub const MIN_LEASE: Duration = Duration::from_millis(2 * TRANSACTION_LIMIT_MS as u64);
/// The longest lease a worker may ask for.
pub const MAX_LEASE: Duration = Duration::from_secs(10 * 60);
/// How far ahead of the database's clock a process's start may be and
/// still order it among the writers of schedules. A start further
/// ahead aligns nothing, and a `ticks_since` written that far ahead stops
/// no one.
// Refs: D-0070.
pub const MAX_CLOCK_AHEAD: Duration = Duration::from_secs(60);
/// How far back a round puts a root for a schedule this binary reads
/// differently: its index's next firing is never before this
/// long from now, so such roots come after every root with work due and
/// never starve them; each visit still reports the skip.
// Refs: D-0072; D4.
pub const SKIPPED_TICK_BACKOFF: Duration = Duration::from_secs(10 * 60);
/// The longest pause between rounds with nothing to do.
pub const MAX_INTERVAL: Duration = Duration::from_secs(60);
/// Deepest chain of handler runs: a row deeper than this is born
/// `dead`. The `catalog!` refuses cycles; this contains what escapes it.
// Refs: RV-22.
pub const MAX_HANDLER_DEPTH: i32 = 8;
/// Most Operations one run asks for: the `do` stops at the next
/// `op!` ([`aprumo::handler::MAX_CALLS_PER_RUN`]) and the row is `dead`.
// Refs: RV-22.
pub const MAX_EFFECTS_PER_RUN: usize = aprumo::handler::MAX_CALLS_PER_RUN;
/// Most rows a root may have in its queue: every row that can be
/// leased counts, a row of an `after` too once it enters the queue (when
/// it is due and there is room). An Operation that would add more
/// is refused with a fixed 429 (`too_many_pending`).
// Refs: RV-22.
pub const MAX_PENDING_PER_ROOT: i64 = 10_000;
/// Most rows of a handler with `after` a root may have outside the queue,
/// not yet in it: an Operation that would add more is refused
/// with a fixed 429 (`too_many_waiting`). Due, such a row enters the queue
/// only while [`MAX_PENDING_PER_ROOT`] leaves room; otherwise it waits.
/// Each one waits up to `aprumo::schedule::MAX_AFTER`: a root writing one
/// a minute for 30 days holds about 43 000.
// Refs: D-0068.
pub const MAX_WAITING_PER_ROOT: i64 = 100_000;
/// Most grant Links an `as: causer` snapshot holds: past it, the
/// row is born `dead`.
// Refs: RV-26.
pub const MAX_SNAPSHOT_GRANTS: usize = 1_000;
/// How long `done` and `skipped` rows are kept ([`sweep_outbox`]).
/// The base's idempotency keys of a handler live as long.
// Refs: RV-20; RV-28.
pub const OUTBOX_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The longest a handler's `do` may run (it only records calls; the
/// Operations run after it). Past it the row is `dead`.
// Refs: S4.
pub const DO_TIME_LIMIT: Duration = Duration::from_secs(1);
/// Most `do` runs left behind past [`DO_TIME_LIMIT`] (a thread cannot be
/// stopped from outside): at it the worker leases nothing more and stops
/// with [`WorkerError::TooManyStuck`], for its process to be restarted. No
/// row is marked for it: the rows wait for a healthy worker. The count is
/// per process, on purpose (the stuck threads are the process's: two
/// workers in one process share them): run one worker process per
/// partition, so the stuck runs of one partition never stop another.
pub const MAX_STUCK_RUNS: usize = 4;
/// Most roots one round visits.
pub const MAX_ROOTS_PER_ROUND: i64 = 1_000;
/// The longest the worker's short transactions (the lease, the `Tick`
/// firings, marking a row `dead`) wait for a root's row of the index
/// (`lock_timeout`): past it the root is passed over for this round
/// ([`Report::failed_roots`]) and the round goes on to the next root, so
/// a root whose row its own Operations (or anything else) hold never
/// stops its partition.
pub const WORK_INDEX_LOCK_TIMEOUT: Duration = Duration::from_millis(500);
/// The longest the work transaction of a row waits for one lock (the
/// memberships, an Object's row, the index; `lock_timeout`): past it, the
/// row is given back (`55P03`, transient) and the root's batch ends for
/// this round. It bounds each wait; the waits of a row together are
/// bounded by [`ROW_DEADLINE`].
pub const ROW_LOCK_TIMEOUT: Duration = Duration::from_millis(1_000);
/// The longest the work transaction of a row runs, counted from its
/// start, whatever it waits for (many locks one after another, each under
/// [`ROW_LOCK_TIMEOUT`]) or does (a long statement): past it, the worker
/// cancels the statement running ([`QueryCancel`]; `57014`, transient),
/// so the row is given back and the root's batch ends for this round.
/// Well under [`TRANSACTION_LIMIT_MS`], whose end closes the session
/// (FATAL in Postgres 17): a root never closes the worker's session by
/// what its row waits for or runs. Its
/// `do` (at most [`DO_TIME_LIMIT`]) runs no statement: the cancel is sent
/// again every [`ROW_CANCEL_EVERY`] until the work ends.
// Refs: round 2 of the review of PR #35.
pub const ROW_DEADLINE: Duration = Duration::from_millis(3_000);
/// How often, past [`ROW_DEADLINE`], the worker cancels again the
/// statement a row runs (the first cancel may land between statements).
pub const ROW_CANCEL_EVERY: Duration = Duration::from_millis(250);
/// The longest the worker waits for one cancel request to end (its own
/// connection to the server, the request written) once the row it was
/// sent for ended. A cancel is never dropped on its way before that: one
/// dropped half sent could still reach the session later.
pub const CANCEL_SEND_LIMIT: Duration = Duration::from_millis(2_000);
/// How long each statement that absorbs a late cancel waits (`pg_sleep`):
/// after a row the worker cancelled, a cancel whose signal reaches the
/// session late lands in one of these statements, of no root, rather
/// than in the next row's (see [`MAX_SETTLES`] for what it bounds).
pub const CANCEL_SETTLE: Duration = Duration::from_millis(50);
/// Most statements the worker runs to absorb late cancels after a row it
/// cancelled, each of [`CANCEL_SETTLE`]: it runs them while they are
/// cancelled (`57014`), and fails the root if the last one still is.
///
/// What it bounds, not rules out: a signal later than
/// [`CANCEL_SEND_LIMIT`] and these statements can still cancel a
/// statement of the next row, possibly of another root; that row fails
/// transiently and comes back, never a change made by half. When the
/// last one is still cancelled, the row's outcome is recorded first (its
/// `dead` mark or its return to `pending`; a row that ended is already
/// committed), then the root fails with the `57014`; a recording that is
/// itself cancelled leaves the row leased until its lease ends, and it
/// comes back then. A row that ended before such a failure is not
/// counted in that round's [`Report`].
pub const MAX_SETTLES: u32 = 8;
/// How long the statement [`run`] cancels when it starts may run (a
/// `pg_sleep`): the cancel it sends must stop it before this, or the
/// worker refuses to start ([`WorkerError::CancelNotTaken`]).
pub const CANCEL_PROBE: Duration = Duration::from_millis(2_000);
/// When, after that statement starts, [`run`] sends its first cancel
/// (then one every [`ROW_CANCEL_EVERY`]).
pub const CANCEL_PROBE_FIRST: Duration = Duration::from_millis(50);
/// The SQLSTATEs of a transient failure: serialization, deadlock,
/// cancel, `transaction_timeout`, a lock not
/// had in time (`lock_timeout`). Everything else is definitive.
// Refs: RV-20.
pub const TRANSIENT_SQLSTATES: [&str; 5] = ["40001", "40P01", "57014", "25P04", "55P03"];

/// Domain of the hash of a handler call's input.
// Refs: RV-28.
const INPUT_DOMAIN: &[u8] = b"aprumo/handler-input/v1";
/// Prefix of the idempotency key of a handler call, and of a
/// delivery (the same scheme, in the domain [`DELIVER_DOMAIN`]).
// Refs: RV-4; D3.
const KEY_PREFIX: &str = "aprumo/handler/v1:";
/// Domain of the key and body hash of a delivery.
// Refs: plan 0.3; R3.
const DELIVER_DOMAIN: &[u8] = b"aprumo/deliver/v1";

/// The reason of a run skipped because an Object it needed is not trusted.
const UNTRUSTED: &str = "untrusted";

/// The reason of a run that died because a Link it judged has no stored
/// provenance yet: retriable once `Executor::backfill_provenance` ran.
pub(crate) const PROVENANCE_UNKNOWN: &str = "provenance_unknown";

/// `do` runs past [`DO_TIME_LIMIT`] still running in this process.
static STUCK: AtomicUsize = AtomicUsize::new(0);
/// A `do` run's state, shared by its thread and the worker: whoever moves
/// it off `RUNNING` first decides who keeps the count of [`STUCK`] right.
const RUNNING: u8 = 0;
const FINISHED: u8 = 1;
const ABANDONED: u8 = 2;

/// The partition of `root`: the first 8 bytes of SHA-256 of its 16 bytes,
/// as an unsigned big-endian integer, mod [`PARTITION_COUNT`]. The same as
/// `aprumo.partition_of` in the database.
pub fn partition_of(root: RootId) -> u32 {
    let digest = Sha256::digest(root.raw().to_be_bytes());
    let mut first = [0u8; 8];
    first.copy_from_slice(&digest[..8]);
    let modulus = u64::from(PARTITION_COUNT);
    // The remainder is below PARTITION_COUNT, so it fits.
    u32::try_from(u64::from_be_bytes(first) % modulus).unwrap_or(0)
}

/// The login of the worker of `partition`.
pub fn worker_role(partition: u32) -> String {
    format!("aprumo_worker_{partition}")
}

/// A cancel request in flight to the server.
type CancelSent = Pin<Box<dyn Future<Output = Result<(), tokio_postgres::Error>> + Send>>;

/// How the worker cancels the statement of a row past [`ROW_DEADLINE`]:
/// a cancel request on a connection of its own to the server, with the
/// TLS the worker's connection was made with (the same connector the app
/// passed to `tokio_postgres::connect`, `NoTls` included).
#[derive(Clone)]
pub struct QueryCancel {
    send: Arc<dyn Fn(CancelToken) -> CancelSent + Send + Sync>,
}

impl QueryCancel {
    /// Cancels with `tls`, the worker connection's TLS connector.
    pub fn new<T>(tls: T) -> Self
    where
        T: MakeTlsConnect<Socket> + Clone + Send + Sync + 'static,
        T::Stream: Send,
        T::TlsConnect: Send,
        <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
    {
        let send = move |token: CancelToken| -> CancelSent {
            let tls = tls.clone();
            Box::pin(async move { token.cancel_query(tls).await })
        };
        Self {
            send: Arc::new(send),
        }
    }
}

impl fmt::Debug for QueryCancel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("QueryCancel")
    }
}

/// How a worker runs: every value written by the app (no `Default`).
// Refs: R18.
#[derive(Clone, Debug)]
pub struct WorkerSettings {
    batch: u32,
    interval: Duration,
    lease: Duration,
    max_attempts: u32,
    partition: u32,
    cancel: QueryCancel,
}

/// Why [`WorkerSettings::new`] refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SettingsError {
    /// The batch is 0 or above [`MAX_BATCH_PER_ROOT`].
    #[error("batch must be 1 to {MAX_BATCH_PER_ROOT}, not {0}")]
    Batch(u32),
    /// The attempts are 0 or above [`MAX_ATTEMPTS`].
    #[error("attempts must be 1 to {MAX_ATTEMPTS}, not {0}")]
    Attempts(u32),
    /// The lease is below [`MIN_LEASE`] or above [`MAX_LEASE`].
    #[error("the lease must be between {MIN_LEASE:?} and {MAX_LEASE:?}, not {0:?}")]
    Lease(Duration),
    /// The interval is zero or above [`MAX_INTERVAL`].
    #[error("the interval must be above zero and at most {MAX_INTERVAL:?}, not {0:?}")]
    Interval(Duration),
    /// The partition is not below [`PARTITION_COUNT`].
    #[error("the partition must be below {PARTITION_COUNT}, not {0}")]
    Partition(u32),
}

impl WorkerSettings {
    /// Checks every value against its ceiling: `batch` rows per root per
    /// round, `interval` between idle rounds, the `lease` of a row,
    /// `max_attempts` per row, the `partition` this worker serves (its
    /// login must be `aprumo_worker_<partition>`, checked when it starts),
    /// and how it `cancel`s a row's statement past [`ROW_DEADLINE`].
    pub fn new(
        batch: u32,
        interval: Duration,
        lease: Duration,
        max_attempts: u32,
        partition: u32,
        cancel: QueryCancel,
    ) -> Result<Self, SettingsError> {
        if batch == 0 || batch > MAX_BATCH_PER_ROOT {
            return Err(SettingsError::Batch(batch));
        }
        if max_attempts == 0 || max_attempts > MAX_ATTEMPTS {
            return Err(SettingsError::Attempts(max_attempts));
        }
        if lease < MIN_LEASE || lease > MAX_LEASE {
            return Err(SettingsError::Lease(lease));
        }
        if interval.is_zero() || interval > MAX_INTERVAL {
            return Err(SettingsError::Interval(interval));
        }
        if partition >= PARTITION_COUNT {
            return Err(SettingsError::Partition(partition));
        }
        Ok(Self {
            batch,
            interval,
            lease,
            max_attempts,
            partition,
            cancel,
        })
    }

    /// The partition it serves.
    pub fn partition(&self) -> u32 {
        self.partition
    }
}

/// Why the worker stopped.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorkerError {
    /// The login is not `aprumo_worker_<partition>` of the settings.
    #[error(
        "the worker of partition {partition} must log in as aprumo_worker_{partition}, not {login}"
    )]
    WrongLogin {
        /// The settings' partition.
        partition: u32,
        /// The login it has.
        login: String,
    },
    /// The root is not in the worker's partition.
    #[error("root {root:032x} is not in partition {partition}")]
    WrongPartition {
        /// The root, raw.
        root: u128,
        /// The worker's partition.
        partition: u32,
    },
    /// [`MAX_STUCK_RUNS`] `do` runs are still running past their limit:
    /// restart the process.
    #[error("too many handler runs stuck past their time limit")]
    TooManyStuck,
    /// A calendar of the catalog names a time zone the database does not
    /// know: its `after` and `Tick`s could not be computed.
    #[error("calendar `{calendar}`: the database does not know the time zone `{zone}`")]
    UnknownZone {
        /// The calendar.
        calendar: String,
        /// Its zone, as written.
        zone: String,
    },
    /// The process started more than [`MAX_CLOCK_AHEAD`] ahead of the
    /// database's clock: it would align no schedule. Fix the
    /// clock.
    // Refs: D-0072.
    #[error("the process clock is {micros} µs ahead of the database's")]
    ClockAhead {
        /// How far ahead, in µs.
        micros: i64,
    },
    /// [`run`] could not send the cancel it tries when it starts: the
    /// settings' [`QueryCancel`] cannot reach the server (build it with the
    /// TLS connector the worker's connection was made with). Without it, a
    /// row past [`ROW_DEADLINE`] would run to the transaction's limit,
    /// which closes the session.
    #[error(
        "QueryCancel could not send a cancel to the server (build it with the TLS connector of the worker's connection): {0}"
    )]
    CancelNotSent(#[source] tokio_postgres::Error),
    /// The cancel [`run`] tries when it starts was sent but did not stop
    /// the worker's statement within [`CANCEL_PROBE`]: the cancel reaches
    /// another server or session (a pooler or proxy that does not pass
    /// cancels on), so the settings' [`QueryCancel`] cannot cancel a row.
    #[error(
        "a cancel sent with QueryCancel did not stop the worker's statement: does the connection go through a pooler or proxy that does not pass cancels on?"
    )]
    CancelNotTaken,
    /// Storage failed outside a row (the connection, the lease).
    #[error(transparent)]
    Storage(#[from] Error),
}

impl From<ZoneError> for WorkerError {
    fn from(error: ZoneError) -> Self {
        match error {
            ZoneError::Unknown { calendar, zone } => Self::UnknownZone { calendar, zone },
            ZoneError::Storage(error) => Self::Storage(error),
        }
    }
}

impl From<tokio_postgres::Error> for WorkerError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Storage(error.into())
    }
}

/// What a call of [`run_pending`] or [`run_round`] did, row by row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Rows run to `done`.
    pub done: u32,
    /// Rows ended `skipped`.
    pub skipped: u32,
    /// Rows marked `dead`.
    pub dead: u32,
    /// Rows put back after a transient failure.
    pub retried: u32,
    /// Rows whose lease ended before their work did (another worker may
    /// have them).
    pub lost: u32,
    /// `Tick` firings written to the outbox (their rows count above when
    /// they run).
    pub ticks: u32,
    /// Due schedules of a `Tick` this binary knows but reads differently
    /// (another cron or zone, aligned by a process that started later):
    /// not fired, not rewritten. Not counted in [`Report::rows`]:
    /// it is a signal to restart this process, not work done.
    // Refs: D-0070.
    pub skipped_ticks: u32,
    /// Roots of the round passed over after a failure of their own (a
    /// lock not had in [`WORK_INDEX_LOCK_TIMEOUT`], any other error the
    /// database gave about that root alone): the round went on to the next
    /// root, and the root comes back in a later round. A failure of the
    /// worker itself (its session, login, privileges, catalog, clock, a
    /// lost connection) is never counted here: it ends the round with the
    /// error. Not counted in [`Report::rows`]. Only [`run_round`] counts
    /// them; [`Report::failed`] says which and why.
    pub failed_roots: u32,
    /// Each root of [`Report::failed_roots`] with the code of its failure:
    /// the SQLSTATE the database gave (`55P03`: a lock not had in time),
    /// or the name of the error's variant in snake case (`local_time`,
    /// `wrong_partition`, `client`, ...): a code, never a value. [`run`] hands every
    /// round's report to its caller, so an operator sees them.
    pub failed: Vec<(RootId, String)>,
}

impl Report {
    /// Rows visited.
    pub fn rows(&self) -> u32 {
        self.done + self.skipped + self.dead + self.retried + self.lost + self.ticks
    }

    fn add(&mut self, other: Report) {
        self.done += other.done;
        self.skipped += other.skipped;
        self.dead += other.dead;
        self.retried += other.retried;
        self.lost += other.lost;
        self.ticks += other.ticks;
        self.skipped_ticks += other.skipped_ticks;
        self.failed_roots += other.failed_roots;
        self.failed.extend(other.failed);
    }
}

/// Runs the worker of `settings.partition()` until it fails: a round over
/// the due roots of its partition ([`run_round`]), then, when it had
/// nothing to do, a pause of the settings' interval. The login must be
/// `aprumo_worker_<partition>`, the database must know the zone of each
/// calendar of the catalog (else [`WorkerError::UnknownZone`], before any
/// row), and the process clock may not be more than [`MAX_CLOCK_AHEAD`]
/// ahead of the database's ([`WorkerError::ClockAhead`]). Schedules it
/// skips do not stop it: poll [`skipped_ticks`]. A lost connection ends
/// it: restart it (the leases it held end by themselves, and the root it
/// was working on comes last in the next round, see [`run_round`]). A
/// row's work transaction past [`ROW_DEADLINE`] is cancelled with the
/// settings' [`QueryCancel`] and given back. Each round's
/// [`Report`] goes to `report` (to log or count; [`Report::failed`] names
/// the roots that failed on their own, with a code): a failure of the
/// worker itself ends `run` with the error instead.
pub async fn run(
    client: &mut Client,
    executor: &Executor,
    settings: &WorkerSettings,
    mut report: impl FnMut(&Report),
) -> Result<Infallible, WorkerError> {
    check_login(client, settings).await?;
    schedule::check_zones(&*client, executor.calendars()).await?;
    // A start further ahead of the database's clock than MAX_CLOCK_AHEAD
    // would align no schedule, in silence: refuse to start (D-0072).
    let row = client
        .query_one(
            "SELECT (extract(epoch FROM clock_timestamp()) * 1000000)::bigint",
            &[],
        )
        .await?;
    let now: i64 = row.try_get(0)?;
    let ahead = executor.tick_set().since.saturating_sub(now);
    let limit = i64::try_from(MAX_CLOCK_AHEAD.as_micros()).unwrap_or(i64::MAX);
    if ahead > limit {
        return Err(WorkerError::ClockAhead { micros: ahead });
    }
    check_cancel(client, settings).await?;
    loop {
        let round = run_round(client, executor, settings).await?;
        report(&round);
        if round.rows() == 0 {
            tokio::time::sleep(settings.interval).await;
        }
    }
}

/// Tries the settings' [`QueryCancel`] once, when [`run`] starts: cancels
/// a statement of the worker's own session that waits up to
/// [`CANCEL_PROBE`] (first after [`CANCEL_PROBE_FIRST`], then every
/// [`ROW_CANCEL_EVERY`]). The statement must end cancelled (`57014`);
/// else the worker refuses to start, naming why: a cancel it could not
/// send ([`WorkerError::CancelNotSent`]) or one that did not stop it
/// ([`WorkerError::CancelNotTaken`]). Late cancels are absorbed after it
/// ([`settle`]).
async fn check_cancel(client: &mut Client, settings: &WorkerSettings) -> Result<(), WorkerError> {
    let token = client.cancel_token();
    let failed: std::sync::Mutex<Option<tokio_postgres::Error>> = std::sync::Mutex::new(None);
    let cancel = || {
        let send = (settings.cancel.send)(token.clone());
        let failed = &failed;
        async move {
            let Err(error) = send.await else {
                return;
            };
            if let Ok(mut first) = failed.lock() {
                first.get_or_insert(error);
            }
        }
    };
    let wait = CANCEL_PROBE.as_secs_f64();
    let params: [&(dyn tokio_postgres::types::ToSql + Sync); 1] = [&wait];
    let statement = client.query("SELECT pg_sleep($1::float8)", &params);
    let (ended, _sent) = within_deadline(
        statement,
        CANCEL_PROBE_FIRST,
        ROW_CANCEL_EVERY,
        CANCEL_SEND_LIMIT,
        cancel,
    )
    .await;
    settle(client).await?;
    match ended {
        Err(error) if error.code() == Some(&SqlState::QUERY_CANCELED) => Ok(()),
        Err(error) => Err(error.into()),
        Ok(_) => {
            let first = failed.into_inner().ok().flatten();
            match first {
                Some(error) => Err(WorkerError::CancelNotSent(error)),
                None => Err(WorkerError::CancelNotTaken),
            }
        }
    }
}

/// One round: the roots of the partition with rows or `Tick`s due (oldest
/// first, up to [`MAX_ROOTS_PER_ROUND`]), and those whose schedules a
/// process started before this one wrote, each for one batch
/// ([`run_pending`]). A root that still has a row in work under a lease
/// (the connection was lost during its row) comes after the others, until
/// that lease ends: a restarted worker serves the rest of the partition
/// first. So does a root whose row was given back (a transient failure,
/// or the row's deadline): `busy_until` is cleared only when a row ends
/// (`done`, `skipped`, `dead`), so such a root waits behind the others
/// until the lease would have ended, a residue of ordering, never of
/// correctness: its rows run in a later round as due. A root with many
/// rows waits for the next round after its batch, so it
/// never delays the others by more than a round. A root that fails
/// on its own (a lock it waited for past [`WORK_INDEX_LOCK_TIMEOUT`], any
/// error the database gives about it alone) is counted in
/// [`Report::failed_roots`] and [`Report::failed`], and the round goes on.
/// The worker's own failures end the round with the error, before any
/// root when they can be seen first: the session ([`crate::begin_root`]'s
/// checks, once at the start), the login, a privilege (`42501`) or an
/// authentication (class `28`) refused, a calendar's zone, the clock,
/// [`WorkerError::TooManyStuck`], a lost connection.
// Refs: final review of 0.3, isolation 1; rounds 1 and 2 of the review of PR #35; D4.
pub async fn run_round(
    client: &mut Client,
    executor: &Executor,
    settings: &WorkerSettings,
) -> Result<Report, WorkerError> {
    check_login(client, settings).await?;
    check_session(client).await?;
    // Without app.root: the worker sees only its partition's rows of the
    // index, and nothing else (RV-21).
    let set = executor.tick_set();
    // Also, if this binary has a `Tick`, the roots whose schedules a
    // process started before this one wrote (D-0067), or one whose start
    // is not believed (ahead of the database's clock, D-0070): once each,
    // to schedule a new `Tick` or reschedule a changed one; then the root
    // remembers this process.
    let rows = client
        .query(
            "SELECT root::text FROM aprumo.work_index
             WHERE partition = $1
               AND (((pending > 0 OR waiting > 0) AND next_due <= now())
                    OR next_tick <= now()
                    OR ($4 AND (ticks_since IS NULL OR ticks_since < $3
                                OR ticks_since > (extract(epoch FROM now()) * 1000000)::bigint
                                                 + $5)))
             ORDER BY coalesce(busy_until > now(), false),
                      least(CASE WHEN pending > 0 OR waiting > 0 THEN next_due END, next_tick)
                      NULLS LAST, root
             LIMIT $2",
            &[
                &i32::try_from(settings.partition).unwrap_or(-1),
                &MAX_ROOTS_PER_ROUND,
                &set.since,
                &!set.names.is_empty(),
                &i64::try_from(MAX_CLOCK_AHEAD.as_micros()).unwrap_or(i64::MAX),
            ],
        )
        .await?;
    let mut report = Report::default();
    for row in &rows {
        let text: String = row.try_get(0)?;
        let Some(raw) = parse_uuid(&text) else {
            continue;
        };
        let root = RootId::from_raw(raw);
        match run_pending(client, executor, settings, root).await {
            Ok(done) => report.add(done),
            Err(error) if ends_the_round(&error, client.is_closed()) => return Err(error),
            // This root's failure: the others of the partition go on.
            Err(error) => {
                report.failed_roots += 1;
                report.failed.push((root, failure_code(&error)));
            }
        }
    }
    Ok(report)
}

/// Whether a failure of [`run_pending`] is the worker's, not one root's:
/// a connection really lost (`closed`, never only the kind of the error),
/// the session, the login, a privilege or an authentication refused, the
/// catalog's zones, the process's stuck runs, its clock.
fn ends_the_round(error: &WorkerError, closed: bool) -> bool {
    if closed {
        return true;
    }
    match error {
        WorkerError::Storage(error) => the_workers(error),
        WorkerError::TooManyStuck
        | WorkerError::WrongLogin { .. }
        | WorkerError::ClockAhead { .. }
        | WorkerError::CancelNotSent(_)
        | WorkerError::CancelNotTaken
        | WorkerError::UnknownZone { .. } => true,
        WorkerError::WrongPartition { .. } => false,
    }
}

/// A storage error that is the worker's whatever the root: its session
/// refused, a privilege (`42501`) or an authentication (class `28`).
fn the_workers(error: &Error) -> bool {
    match error {
        Error::UnsafeSession { .. } | Error::RootNotApplied => true,
        Error::Database { code, .. } => code == "42501" || code.starts_with("28"),
        _ => false,
    }
}

/// The code of a root's failure in [`Report::failed`]: the SQLSTATE, or
/// the name of the error's variant (never a value).
fn failure_code(error: &WorkerError) -> String {
    let code = match error {
        WorkerError::Storage(error) => storage_code(error),
        WorkerError::WrongLogin { .. } => "wrong_login",
        WorkerError::WrongPartition { .. } => "wrong_partition",
        WorkerError::TooManyStuck => "too_many_stuck",
        WorkerError::UnknownZone { .. } => "unknown_zone",
        WorkerError::ClockAhead { .. } => "clock_ahead",
        WorkerError::CancelNotSent(_) => "cancel_not_sent",
        WorkerError::CancelNotTaken => "cancel_not_taken",
    };
    code.to_owned()
}

/// The SQLSTATE of a storage error, or the name of its variant.
fn storage_code(error: &Error) -> &str {
    match error {
        Error::Database { code, .. } => code,
        Error::RootChanged => "root_changed",
        Error::RootNotApplied => "root_not_applied",
        Error::UnsafeSession { .. } => "unsafe_session",
        Error::AppendOnly { .. } => "append_only",
        Error::ErasureNotListed => "erasure_not_listed",
        Error::ValueErased => "value_erased",
        Error::UnsupportedIsolation => "unsupported_isolation",
        Error::Chain(_) => "chain",
        Error::PrincipalKind => "principal_kind",
        Error::NoSuchRole => "no_such_role",
        Error::NoSuchField => "no_such_field",
        Error::Malformed { .. } => "malformed",
        Error::UnknownZone { .. } => "unknown_zone",
        Error::LocalTime { .. } => "local_time",
        Error::Randomness => "randomness",
        Error::Client(_) => "client",
        Error::IndexNotBuilt { .. } => "index_not_built",
        Error::CheckNotValidated { .. } => "check_not_validated",
    }
}

/// The session would be refused by [`crate::begin_root`] (a login that
/// can get around row-level security, a worker login that can switch to
/// another base role, triggers off, no time limits): checked once, on no
/// root's rows, so the round ends with the culprit instead of counting
/// every root as failed.
async fn check_session(client: &mut Client) -> Result<(), WorkerError> {
    let tx = begin_root(client, RootId::from_raw(0)).await?;
    tx.rollback().await?;
    Ok(())
}

/// Opens the work transaction of a row on `root`: it waits for a lock at
/// most [`ROW_LOCK_TIMEOUT`], then fails (`55P03`, transient) instead of
/// reaching the transaction's limit, which would close the session.
async fn begin_row(client: &mut Client, root: RootId) -> Result<Transaction<'_>, Error> {
    let tx = begin_root(client, root).await?;
    let millis = ROW_LOCK_TIMEOUT.as_millis();
    tx.batch_execute(&format!("SET LOCAL lock_timeout = {millis}"))
        .await?;
    Ok(tx)
}

/// Opens one of the worker's short transactions on `root`: it waits for
/// a lock (the root's row of the index) at most
/// [`WORK_INDEX_LOCK_TIMEOUT`], then fails (`55P03`) instead of holding
/// the round (isolation 1).
async fn begin_short(client: &mut Client, root: RootId) -> Result<Transaction<'_>, Error> {
    let tx = begin_root(client, root).await?;
    let millis = WORK_INDEX_LOCK_TIMEOUT.as_millis();
    tx.batch_execute(&format!("SET LOCAL lock_timeout = {millis}"))
        .await?;
    Ok(tx)
}

/// Runs up to the settings' batch of the due rows of `root`, one at a time
/// (see the module). No loop beyond the batch, no sleep: for tests and
/// tools, and for [`run_round`].
// Refs: R23.
pub async fn run_pending(
    client: &mut Client,
    executor: &Executor,
    settings: &WorkerSettings,
    root: RootId,
) -> Result<Report, WorkerError> {
    check_login(client, settings).await?;
    if partition_of(root) != settings.partition {
        return Err(WorkerError::WrongPartition {
            root: root.raw(),
            partition: settings.partition,
        });
    }
    let (ticks, skipped_ticks) = fire_ticks(client, executor, root).await?;
    let mut report = Report {
        ticks,
        skipped_ticks,
        ..Report::default()
    };
    for _ in 0..settings.batch {
        // Too many `do` left running: lease nothing, so no row pays for
        // them (they wait for a restarted worker).
        if STUCK.load(Ordering::SeqCst) >= MAX_STUCK_RUNS {
            return Err(WorkerError::TooManyStuck);
        }
        let Some(leased) = lease(client, settings, root).await? else {
            break;
        };
        let ended = match leased.state {
            Leased::Dead => Ended::Dead,
            Leased::Work => work(client, executor, settings, root, &leased).await?,
        };
        match ended {
            Ended::Done => report.done += 1,
            Ended::Skipped => report.skipped += 1,
            Ended::Dead => report.dead += 1,
            Ended::Lost => report.lost += 1,
            // A lock not had in time, a statement too long, a conflict:
            // the root is busy, and the rest of its batch waits for the
            // next round instead of waiting again on every row.
            Ended::Retried => {
                report.retried += 1;
                break;
            }
        }
    }
    Ok(report)
}

/// How long the oldest due `pending` row of `root` has waited (for a
/// metric); `None` when nothing is pending.
// Refs: D4.
pub async fn lag(client: &mut Client, root: RootId) -> Result<Option<Duration>, Error> {
    let tx = begin_root(client, root).await?;
    let row = tx
        .query_opt(
            "SELECT greatest(0, extract(epoch FROM now() - next_due))::float8
             FROM aprumo.work_index
             WHERE root = $1::text::uuid AND pending + waiting > 0",
            &[&uuid_text(root.raw())],
        )
        .await?;
    tx.commit().await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let seconds: Option<f64> = row.try_get(0)?;
    Ok(seconds.map(|s| Duration::from_secs_f64(s.max(0.0))))
}

/// The due schedules of `root` this binary does not fire because it reads
/// them differently (another cron or zone, aligned by a process that
/// started later): the names of their handlers. For the operator
/// to poll, as [`lag`]: a non-empty answer means this process should be
/// restarted after the last process of the other version exits. `run`
/// keeps running either way (a process that stopped would be restarted
/// old, and win again).
pub async fn skipped_ticks(
    client: &mut Client,
    executor: &Executor,
    root: RootId,
) -> Result<Vec<String>, Error> {
    let set = executor.tick_set();
    let tx = begin_root(client, root).await?;
    let rows = tx
        .query(
            "SELECT handler FROM aprumo.schedules
             WHERE root = $1::text::uuid AND handler = ANY($2::text[]) AND next_at <= now()
               AND spec IS DISTINCT FROM ($3::text[])[array_position($2::text[], handler)]
             ORDER BY handler",
            &[&uuid_text(root.raw()), &set.names, &set.specs],
        )
        .await?;
    tx.commit().await?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.try_get(0)?);
    }
    Ok(out)
}

/// Deletes the `done` and `skipped` rows of `root` finished more than
/// [`OUTBOX_RETENTION`] ago. Runs as `aprumo_shredder`. Returns how many.
pub async fn sweep_outbox(shredder: &mut Client, root: RootId) -> Result<u64, Error> {
    let retention = f64::from(u32::try_from(OUTBOX_RETENTION.as_secs()).unwrap_or(u32::MAX));
    let tx = begin_root(shredder, root).await?;
    let deleted = tx
        .execute(
            "DELETE FROM aprumo.outbox
             WHERE root = $1::text::uuid AND state IN ('done', 'skipped')
               AND finished_at < now() - make_interval(secs => $2)",
            &[&uuid_text(root.raw()), &retention],
        )
        .await?;
    tx.commit().await?;
    Ok(deleted)
}

/// Fires the due `Tick`s of `root` this binary fires,
/// in one transaction. First the root's schedules are brought in line
/// with this binary's `Tick`s, if its process started after the one that
/// last did ([`sync_schedules`]): a new `Tick` is scheduled, a
/// changed cron or zone rescheduled from now. Then, for each due schedule
/// of one of its handlers, read the same way (the same identity): an
/// outbox row for the firing it was due at (`tick_at`), due now, as the
/// root's `System`; and its `next_at` moved to its first firing after now.
/// Firings missed while no worker ran are one firing. Past
/// [`MAX_PENDING_PER_ROOT`] a firing waits (its `next_at` stays). The
/// schedule row is locked (`SKIP LOCKED`) and the outbox takes one row per
/// (handler, `tick_at`): two workers never fire one firing twice. A
/// schedule of a handler this binary does not know, or reads differently,
/// waits for a worker that fires it (a deploy rolling out). Returns how
/// many it fired.
// Refs: plan 0.3; D5; RV-4; D-0067.
async fn fire_ticks(
    client: &mut Client,
    executor: &Executor,
    root: RootId,
) -> Result<(u32, u32), WorkerError> {
    let set = executor.tick_set();
    // No `Tick`: nothing to align or fire, and no transaction (its rounds
    // do not look for roots to align either).
    if set.names.is_empty() {
        return Ok((0, 0));
    }
    let root_text = uuid_text(root.raw());
    let tx = begin_short(client, root).await?;
    sync_schedules(&tx, root, &set).await?;
    let due = tx
        .query(
            "SELECT handler, spec, (extract(epoch FROM next_at) * 1000000)::bigint,
                    (extract(epoch FROM now()) * 1000000)::bigint
             FROM aprumo.schedules
             WHERE root = $1::text::uuid AND handler = ANY($2::text[]) AND next_at <= now()
             ORDER BY next_at, handler
             FOR UPDATE SKIP LOCKED",
            &[&root_text, &set.names],
        )
        .await?;
    // A schedule read differently is skipped, and said (D-0070).
    let mut skipped = 0u32;
    let mut mine = Vec::new();
    for row in &due {
        let handler: String = row.try_get(0)?;
        let spec: String = row.try_get(1)?;
        match set.find(&handler, &spec) {
            Some(tick) => mine.push((
                handler,
                tick,
                row.try_get::<_, i64>(2)?,
                row.try_get::<_, i64>(3)?,
            )),
            None => skipped += 1,
        }
    }
    if mine.is_empty() {
        refresh_index_tick(&tx, root, &set).await?;
        tx.commit().await?;
        return Ok((0, skipped));
    }
    // The counter (RV-22), locked: firings go up to the ceiling.
    let row = tx
        .query_one(
            "SELECT pending FROM aprumo.work_index WHERE root = $1::text::uuid FOR UPDATE",
            &[&root_text],
        )
        .await?;
    let mut pending: i64 = row.try_get(0)?;
    let snapshot = system_snapshot();
    let mut fired = 0u32;
    for (handler, tick, tick_at, now) in &mine {
        if pending >= MAX_PENDING_PER_ROOT {
            break;
        }
        let inserted = tx
            .execute(
                "INSERT INTO aprumo.outbox
                     (root, id, tick_at, kind, handler, state, due_at, depth, authority_snapshot,
                      waits)
                 VALUES ($1::text::uuid, $2::text::uuid,
                         timestamptz 'epoch' + $3::bigint * interval '1 microsecond',
                         'Tick', $4, 'pending', now(), 1, $5, false)
                 ON CONFLICT (root, handler, tick_at) WHERE tick_at IS NOT NULL DO NOTHING",
                &[
                    &root_text,
                    &uuid_text(new_id()?),
                    tick_at,
                    handler,
                    &snapshot,
                ],
            )
            .await?;
        pending += i64::try_from(inserted).unwrap_or(0);
        fired += u32::try_from(inserted).unwrap_or(0);
        // A cron with no firing left stops (`infinity`).
        let next = schedule::next_tick(&tx, *now, tick).await?;
        tx.execute(
            "UPDATE aprumo.schedules
             SET next_at = coalesce(timestamptz 'epoch' + $3::bigint * interval '1 microsecond',
                                    'infinity')
             WHERE root = $1::text::uuid AND handler = $2",
            &[&root_text, handler, &next],
        )
        .await?;
    }
    tx.execute(
        "UPDATE aprumo.work_index SET pending = $2 WHERE root = $1::text::uuid",
        &[&root_text, &pending],
    )
    .await?;
    next_due(&tx, root).await?;
    refresh_index_tick(&tx, root, &set).await?;
    tx.commit().await?;
    Ok((fired, skipped))
}

/// The login is the worker of the settings' partition.
async fn check_login(client: &Client, settings: &WorkerSettings) -> Result<(), WorkerError> {
    let row = client.query_one("SELECT current_user::text", &[]).await?;
    let login: String = row.try_get(0)?;
    if login != worker_role(settings.partition) {
        return Err(WorkerError::WrongLogin {
            partition: settings.partition,
            login,
        });
    }
    Ok(())
}

/// What the lease found.
enum Leased {
    /// The row is ours to run.
    Work,
    /// It passed its attempts and died in the lease.
    Dead,
}

/// A row leased for one attempt.
struct Lease {
    state: Leased,
    id: u128,
    lease_id: u128,
    handler: String,
    /// What woke it: the Event's seq, or when the `Tick` was due.
    at: EventAt,
    subject: Option<u128>,
    depth: i32,
    snapshot: Option<Json>,
}

/// How a row's attempt ended.
enum Ended {
    Done,
    Skipped,
    Dead,
    Retried,
    Lost,
}

/// Step 1: leases the next due row of `root`, in a commit of its own.
async fn lease(
    client: &mut Client,
    settings: &WorkerSettings,
    root: RootId,
) -> Result<Option<Lease>, WorkerError> {
    let root_text = uuid_text(root.raw());
    let lease_id = new_id()?;
    let lease_secs = settings.lease.as_secs_f64();
    let base_secs = RETRY_BASE.as_secs_f64();
    let max_attempts = i32::try_from(settings.max_attempts).unwrap_or(1);
    let tx = begin_short(client, root).await?;
    // The counters, locked (D-0068): a row of an `after` enters the queue
    // (`waiting` → `pending`) only while the queue has room, so it never
    // holds more than MAX_PENDING_PER_ROOT rows; without room it waits.
    let counters = tx
        .query_opt(
            "SELECT pending < $2 FROM aprumo.work_index WHERE root = $1::text::uuid FOR UPDATE",
            &[&root_text, &MAX_PENDING_PER_ROOT],
        )
        .await?;
    let room = match counters {
        Some(row) => row.try_get::<_, bool>(0)?,
        None => false,
    };
    let row = tx
        .query_opt(
            "WITH next AS (
                 SELECT id, waits FROM aprumo.outbox
                 WHERE root = $1::text::uuid AND state = 'pending' AND due_at <= now()
                   AND (leased_until IS NULL OR leased_until < now())
                   AND (NOT waits OR $6)
                 ORDER BY due_at, id LIMIT 1
                 FOR UPDATE SKIP LOCKED)
             UPDATE aprumo.outbox o
             SET waits = false,
                 attempts = CASE WHEN o.attempts >= $5 THEN o.attempts ELSE o.attempts + 1 END,
                 leased_until = CASE WHEN o.attempts >= $5 THEN NULL
                                     ELSE now() + make_interval(secs => $2) END,
                 lease_id = $3::text::uuid,
                 due_at = now() + make_interval(secs => $4 * power(2, least(o.attempts, 30))),
                 state = CASE WHEN o.attempts >= $5 THEN 'dead' ELSE 'pending' END,
                 reason = CASE WHEN o.attempts >= $5
                               THEN 'max_attempts' || coalesce(':' || o.reason, '')
                               ELSE o.reason END,
                 finished_at = CASE WHEN o.attempts >= $5 THEN now() ELSE NULL END
             FROM next
             WHERE o.root = $1::text::uuid AND o.id = next.id
             RETURNING o.id::text, o.state, o.handler, o.event_seq, o.subject::text, o.depth,
                       o.authority_snapshot,
                       (extract(epoch FROM o.tick_at) * 1000000)::bigint, next.waits,
                       coalesce(o.reason, '')",
            &[
                &root_text,
                &lease_secs,
                &uuid_text(lease_id),
                &base_secs,
                &max_attempts,
                &room,
            ],
        )
        .await?;
    let Some(row) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let entered: bool = row.try_get(8)?;
    if entered {
        tx.execute(
            "UPDATE aprumo.work_index SET pending = pending + 1, waiting = waiting - 1
             WHERE root = $1::text::uuid",
            &[&root_text],
        )
        .await?;
    }
    let id: String = row.try_get(0)?;
    let state: String = row.try_get(1)?;
    let handler: String = row.try_get(2)?;
    let event_seq: Option<i64> = row.try_get(3)?;
    let subject: Option<String> = row.try_get(4)?;
    let depth: i32 = row.try_get(5)?;
    let snapshot: Option<Json> = row.try_get(6)?;
    let tick_at: Option<i64> = row.try_get(7)?;
    // Past its attempts: `max_attempts`, with the SQLSTATE of the last
    // transient failure when there was one (`max_attempts:57014`).
    let reason: String = row.try_get(9)?;
    let id = parse_uuid(&id).ok_or(Error::Malformed { seq: 0 })?;
    let at = match (event_seq.and_then(|s| u64::try_from(s).ok()), tick_at) {
        (Some(seq), None) => Some(EventAt::Seq(seq)),
        (None, Some(micros)) => Some(EventAt::Tick(micros)),
        _ => None,
    };
    let Some(at) = at else {
        // A row this worker cannot read (neither an Event nor a `Tick`,
        // which the table's CHECK forbids) dies alone, with a precise
        // reason; the others go on.
        tx.execute(
            "UPDATE aprumo.outbox
             SET state = 'dead', reason = 'malformed_row', finished_at = now(),
                 leased_until = NULL
             WHERE root = $1::text::uuid AND id = $2::text::uuid AND state = 'pending'",
            &[&root_text, &uuid_text(id)],
        )
        .await?;
        // Past its attempts, the lease already marked it.
        let code = if state == "dead" {
            reason.as_str()
        } else {
            "malformed_row"
        };
        chain::append(&tx, root, handler_draft(DEAD_EVENT, &handler, None, code)).await?;
        one_less_pending(&tx, root, id).await?;
        tx.commit().await?;
        return Ok(Some(Lease {
            state: Leased::Dead,
            id,
            lease_id,
            handler,
            at: EventAt::Seq(0),
            subject: None,
            depth,
            snapshot: None,
        }));
    };
    let leased = if state == "dead" {
        Leased::Dead
    } else {
        Leased::Work
    };
    if matches!(leased, Leased::Dead) {
        // Dies here, with its Event, in the same transaction (RV-20).
        chain::append(
            &tx,
            root,
            handler_draft(DEAD_EVENT, &handler, Some(at), &reason),
        )
        .await?;
        one_less_pending(&tx, root, id).await?;
    } else {
        next_due(&tx, root).await?;
        // The root has a row in work until the row ends or its lease does:
        // if the connection is lost meanwhile, the next round serves the
        // partition's other roots before this one (run_round).
        tx.execute(
            "UPDATE aprumo.work_index SET busy_until = now() + make_interval(secs => $2)
             WHERE root = $1::text::uuid",
            &[&root_text, &lease_secs],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Some(Lease {
        state: leased,
        id,
        lease_id,
        handler,
        at,
        subject: subject.as_deref().and_then(parse_uuid),
        depth,
        snapshot,
    }))
}

/// The index's next due time for `root`, after its pending rows changed.
pub(crate) async fn next_due(tx: &Transaction<'_>, root: RootId) -> Result<(), Error> {
    tx.execute(
        "UPDATE aprumo.work_index
         SET next_due = (SELECT min(due_at) FROM aprumo.outbox
                         WHERE root = $1::text::uuid AND state = 'pending')
         WHERE root = $1::text::uuid",
        &[&uuid_text(root.raw())],
    )
    .await?;
    Ok(())
}

/// Row `id` of `root` stopped being `pending` (its counter goes
/// down in the transaction that marks it): `pending` for a row in the
/// queue, `waiting` for a row of an `after` that never entered it,
/// as the row says. The root has no row in work any more (`busy_until`).
// Refs: D-0068.
async fn one_less_pending(tx: &Transaction<'_>, root: RootId, id: u128) -> Result<(), Error> {
    tx.execute(
        "UPDATE aprumo.work_index w
         SET pending = w.pending - (NOT o.waits)::int,
             waiting = w.waiting - o.waits::int,
             busy_until = NULL
         FROM aprumo.outbox o
         WHERE w.root = $1::text::uuid AND o.root = $1::text::uuid AND o.id = $2::text::uuid",
        &[&uuid_text(root.raw()), &uuid_text(id)],
    )
    .await?;
    next_due(tx, root).await
}

/// What an attempt decided, when nothing failed in storage.
enum Verdict {
    Done,
    Skipped(&'static str),
    /// Skipped, `untrusted`: an Object of this target is not trusted. Its
    /// Event names the target.
    // Refs: review R4-4.
    Untrusted(&'static str),
    Dead(&'static str),
    /// Not this row's fault (an unknown handler during a rolling deploy, no
    /// thread for the `do`, too many stuck runs): it waits its due time.
    Release,
}

/// How the work transaction of a row ended, when nothing failed.
enum Step {
    Ended(Ended),
    Dead(&'static str),
    Release,
}

/// Step 2: the work of a leased row, and what a failure makes of it.
async fn work(
    client: &mut Client,
    executor: &Executor,
    settings: &WorkerSettings,
    root: RootId,
    leased: &Lease,
) -> Result<Ended, WorkerError> {
    let token = client.cancel_token();
    let row = run_row(client, executor, root, leased);
    let cancel = || (settings.cancel.send)(token.clone());
    let (step, sent) = within_deadline(
        row,
        ROW_DEADLINE,
        ROW_CANCEL_EVERY,
        CANCEL_SEND_LIMIT,
        cancel,
    )
    .await;
    // A cancel that reaches the server after the row's last statement
    // should not cancel a statement of the next one (here or in another
    // root): it lands now, on statements of no root. If it keeps landing
    // past MAX_SETTLES, the row's outcome is still recorded before the
    // root fails with it.
    let settled = if sent > 0 {
        settle(client).await
    } else {
        Ok(())
    };
    let ended = record(client, root, leased, step).await?;
    settled?;
    Ok(ended)
}

/// Records how a row's work ended: `Ended` as it is (committed), `dead`
/// marked, or the row given back (with the SQLSTATE of a transient
/// failure).
async fn record(
    client: &mut Client,
    root: RootId,
    leased: &Lease,
    step: Result<Step, ExecError>,
) -> Result<Ended, WorkerError> {
    match step {
        Ok(Step::Ended(ended)) => Ok(ended),
        // All or nothing: what ran was rolled back with the transaction.
        Ok(Step::Dead(code)) => mark_dead(client, root, leased, code).await,
        Ok(Step::Release) => {
            release(client, root, leased, None).await?;
            Ok(Ended::Retried)
        }
        // Whatever failed, the row's transaction, its finish or its commit
        // included, counts the same way (RV-20).
        Err(error) => match classify(error) {
            Failure::Transient(code) => {
                release(client, root, leased, Some(&code)).await?;
                Ok(Ended::Retried)
            }
            Failure::Connection(error) => Err(WorkerError::Storage(error)),
            Failure::Definitive(code) => mark_dead(client, root, leased, &code).await,
        },
    }
}

/// Runs a row's work transaction (`row`) under `deadline` ([`ROW_DEADLINE`]),
/// counted from its start: past it, `cancel`s the statement running
/// (`57014`, transient), again `every` ([`ROW_CANCEL_EVERY`]) until the
/// work ends, and returns what the work gave with how many cancels it
/// sent. The work always ends: at the latest, the server ends the
/// transaction at its limit.
///
/// A cancel is never dropped on its way: the cancels run beside the work
/// (one may still be on its way when the next is due), and every one is
/// waited for to its end, up to `send_limit` ([`CANCEL_SEND_LIMIT`]),
/// before this returns. Its result says nothing of the statement: the
/// server does not answer whether it cancelled, and its signal may still
/// reach the session after the cancel request ended. So a cancel that
/// lands between statements (during the `do`) is followed by the next
/// one, and one that lands after the work ended is absorbed by the
/// caller ([`settle`]) before the session runs anything else.
async fn within_deadline<F, C, S>(
    row: F,
    deadline: Duration,
    every: Duration,
    send_limit: Duration,
    cancel: C,
) -> (F::Output, usize)
where
    F: Future,
    C: Fn() -> S,
    S: Future,
{
    let mut row = core::pin::pin!(row);
    let mut sending: Vec<Pin<Box<S>>> = Vec::new();
    let mut sent = 0;
    let mut next = tokio::time::Instant::now() + deadline;
    let output = loop {
        let tick = tokio::time::sleep_until(next);
        let mut tick = core::pin::pin!(tick);
        let woke = core::future::poll_fn(|cx| {
            sending.retain_mut(|s| s.as_mut().poll(cx).is_pending());
            if let Poll::Ready(output) = row.as_mut().poll(cx) {
                return Poll::Ready(Some(output));
            }
            match tick.as_mut().poll(cx) {
                Poll::Ready(()) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            }
        })
        .await;
        if let Some(output) = woke {
            break output;
        }
        sending.push(Box::pin(cancel()));
        sent += 1;
        next += every;
    };
    // Every cancel sent ends before the session is used again; one past
    // `send_limit` (a server that does not answer) is let go, and the
    // caller's settle absorbs it if it still lands.
    let _ended = tokio::time::timeout(
        send_limit,
        core::future::poll_fn(|cx| {
            sending.retain_mut(|s| s.as_mut().poll(cx).is_pending());
            if sending.is_empty() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }),
    )
    .await;
    (output, sent)
}

/// Absorbs a cancel that reaches the session after the work it was sent
/// for ended: runs a statement of no root that waits [`CANCEL_SETTLE`],
/// again while it is cancelled (`57014`), at most [`MAX_SETTLES`] times.
/// A cancel still on its way lands in one of them, never in a statement
/// of the next row or of another root (preparation of 0.3.0).
async fn settle(client: &Client) -> Result<(), WorkerError> {
    let wait = CANCEL_SETTLE.as_secs_f64();
    let mut last = None;
    for _ in 0..MAX_SETTLES {
        match client.query("SELECT pg_sleep($1::float8)", &[&wait]).await {
            Ok(_) => return Ok(()),
            Err(error) if error.code() == Some(&SqlState::QUERY_CANCELED) => last = Some(error),
            Err(error) => return Err(error.into()),
        }
    }
    match last {
        Some(error) => Err(error.into()),
        None => Ok(()),
    }
}

/// The work transaction of a leased row: the lock, the lease checked
/// again, the attempt and, when it ends the row, its finish and commit.
async fn run_row(
    client: &mut Client,
    executor: &Executor,
    root: RootId,
    leased: &Lease,
) -> Result<Step, ExecError> {
    let handler = executor.handler_run(&leased.handler);
    let exclusive = handler.is_some_and(|h| executor.handler_gives_membership(h));
    let tx = begin_row(client, root).await?;
    // The membership lock is the first command that reads (B1); the
    // limits of begin_row only set this transaction's timeouts.
    roles::lock_memberships(&tx, root, exclusive).await?;
    // Still ours: our lease, not ended.
    let ours = tx
        .query_opt(
            "SELECT 1 FROM aprumo.outbox
             WHERE root = $1::text::uuid AND id = $2::text::uuid AND lease_id = $3::text::uuid
               AND leased_until > now() AND state = 'pending'
             FOR UPDATE",
            &[
                &uuid_text(root.raw()),
                &uuid_text(leased.id),
                &uuid_text(leased.lease_id),
            ],
        )
        .await?;
    if ours.is_none() {
        tx.rollback().await?;
        return Ok(Step::Ended(Ended::Lost));
    }
    match attempt(&tx, executor, root, leased, handler).await? {
        Verdict::Done => {
            finish(&tx, root, leased, "done", None).await?;
            tx.commit().await?;
            Ok(Step::Ended(Ended::Done))
        }
        Verdict::Skipped(code) => {
            // Nothing ran yet: the row ends here, with its Event.
            finish(&tx, root, leased, "skipped", Some(code)).await?;
            chain::append(
                &tx,
                root,
                handler_draft(SKIPPED_EVENT, &leased.handler, Some(leased.at), code),
            )
            .await?;
            tx.commit().await?;
            Ok(Step::Ended(Ended::Skipped))
        }
        Verdict::Untrusted(target) => {
            finish(&tx, root, leased, "skipped", Some(UNTRUSTED)).await?;
            let mut draft =
                handler_draft(SKIPPED_EVENT, &leased.handler, Some(leased.at), UNTRUSTED);
            let authors = BTreeSet::from([draft.actor.principal]);
            draft.fields.insert(
                "target".to_owned(),
                DraftField {
                    value: target.as_bytes().to_vec(),
                    authors,
                },
            );
            chain::append(&tx, root, draft).await?;
            tx.commit().await?;
            Ok(Step::Ended(Ended::Skipped))
        }
        Verdict::Dead(code) => {
            tx.rollback().await?;
            Ok(Step::Dead(code))
        }
        Verdict::Release => {
            tx.rollback().await?;
            Ok(Step::Release)
        }
    }
}

/// The handler's run, up to its Operations (step 2).
async fn attempt(
    tx: &Transaction<'_>,
    executor: &Executor,
    root: RootId,
    leased: &Lease,
    handler: Option<&'static HandlerRun>,
) -> Result<Verdict, ExecError> {
    // A handler this binary does not know (a deploy rolling out): another
    // worker may; the row waits, and dies only at its last attempt.
    let Some(handler) = handler else {
        return Ok(Verdict::Release);
    };
    // An Event's row for an Event's handler, a `Tick`'s row for a `Tick`'s
    // (D5): anything else was not written by the base.
    let tick = match (&handler.meta.on, leased.at) {
        (On::Event(_), EventAt::Seq(_)) => false,
        (On::Tick(_), EventAt::Tick(_)) => true,
        _ => return Ok(Verdict::Dead("malformed_row")),
    };
    // A `Tick` has no causer and no `self` (RV-25): a `HandlerRun` written
    // by hand with either dies, with its reason.
    if tick && matches!(handler.meta.authority, Acts::Causer) {
        return Ok(Verdict::Dead("tick_causer"));
    }
    if tick && !handler.targets.is_empty() {
        return Ok(Verdict::Dead("tick_targets"));
    }
    let Some(snapshot) = leased.snapshot.as_ref().and_then(Snapshot::parse) else {
        return Ok(Verdict::Dead("snapshot_illegible"));
    };
    let acting = match handler.meta.authority {
        Acts::Causer => executor.causer_as(tx, root, &snapshot).await?,
        Acts::System { owner, .. } => executor.system_as(tx, root, owner).await?,
    };
    let acting = match acting {
        Ok(acting) => acting,
        Err(code) => return Ok(Verdict::Dead(code)),
    };
    let owner = match handler.meta.authority {
        Acts::Causer => None,
        Acts::System { owner, .. } => Some(owner),
    };
    let found = if tick {
        Found {
            targets: Vec::new(),
            trust: Vec::new(),
            clean: BTreeSet::new(),
            read_authors: Authors::Listed(BTreeSet::new()),
            link_authors: BTreeMap::new(),
        }
    } else {
        let Some(subject) = leased.subject else {
            return Ok(Verdict::Skipped("target_missing"));
        };
        let causer = snapshot.actor.principal;
        match executor
            .handler_targets(
                tx,
                root,
                &acting,
                handler.targets,
                subject,
                TrustBy { causer, owner },
            )
            .await?
        {
            TargetsRead::Loaded(found) => found,
            TargetsRead::Skipped(code) => return Ok(Verdict::Skipped(code)),
            TargetsRead::Refused(code) => return Ok(Verdict::Dead(code)),
            TargetsRead::Untrusted(target) => return Ok(Verdict::Untrusted(target)),
            // Not judged before the backfill: retried after it.
            TargetsRead::Unknown => return Ok(Verdict::Dead(PROVENANCE_UNKNOWN)),
        }
    };
    let Found {
        targets,
        trust,
        clean,
        read_authors,
        link_authors,
    } = found;
    let loaded: BTreeSet<u128> = targets.iter().flatten().map(|o| o.id).collect();
    // What the `do` reads (every Object of a target with `read`): a
    // recipient of a `deliver` must read it all (plan 0.3, RV-33).
    let read: BTreeSet<u128> = handler
        .targets
        .iter()
        .zip(&targets)
        .filter(|(target, _)| target.has_read())
        .flat_map(|(_, objects)| objects.iter().map(|o| o.id))
        .collect();
    let event = HandlerEvent {
        root,
        at: leased.at,
        kind: handler.meta.on,
        causer: snapshot.actor.principal,
    };
    let Done {
        calls,
        cleared,
        trusted,
        deliveries,
    } = match run_do(handler, event, targets, trust).await {
        DoEnd::Calls(done) => done,
        DoEnd::Stopped(HandlerStop::Guard) => return Ok(Verdict::Skipped("guard")),
        // A tainted target not cleared: no effect (plan 0.3, RV-29).
        DoEnd::Stopped(HandlerStop::Untrusted { target }) => {
            return Ok(Verdict::Untrusted(target));
        }
        // Not judged: `dead`, retried after the backfill (review R4-4).
        DoEnd::Stopped(HandlerStop::ProvenanceUnknown { .. }) => {
            return Ok(Verdict::Dead(PROVENANCE_UNKNOWN));
        }
        DoEnd::Stopped(HandlerStop::MissingTarget { .. }) => {
            return Ok(Verdict::Skipped("target_missing"));
        }
        DoEnd::Stopped(HandlerStop::TooManyCalls) => {
            return Ok(Verdict::Dead("too_many_effects"));
        }
        DoEnd::Stopped(HandlerStop::WrongTarget { .. }) => {
            return Ok(Verdict::Dead("do_wrong_target"));
        }
        DoEnd::Stopped(HandlerStop::NotAnOperation { .. }) => {
            return Ok(Verdict::Dead("do_not_an_operation"));
        }
        DoEnd::Stopped(HandlerStop::Input { .. }) => return Ok(Verdict::Dead("do_input")),
        DoEnd::TimedOut => return Ok(Verdict::Dead("do_timeout")),
        DoEnd::Panicked => return Ok(Verdict::Dead("do_panicked")),
        // Not the row's fault: it waits for a worker that can run it.
        DoEnd::Stuck | DoEnd::NoThread => return Ok(Verdict::Release),
    };
    // The `do` already stops at the ceiling; checked again here, where
    // the calls are run: `op!`s and `deliver`s together (RV-22).
    if calls.len() + deliveries.len() > MAX_EFFECTS_PER_RUN {
        return Ok(Verdict::Dead("too_many_effects"));
    }
    // A `.trust` only where the handler declares one (its `trusts`, which
    // `trust.lock` is checked against): a `HandlerRun` written by hand
    // cannot trust where nothing was reviewed (review R4-2).
    if !trusted
        .iter()
        .all(|at| handler.meta.trusts.iter().any(|site| site.at == *at))
    {
        return Ok(Verdict::Dead("trust_undeclared"));
    }
    // Every call checked before any runs (S1).
    let mut checked = Vec::with_capacity(calls.len());
    // What an `op!` may act on or pass as an id: `self`, the Objects along
    // structural Links, and the tainted ones the `do` cleared.
    let held_clean: BTreeSet<u128> = clean.union(&cleared).copied().collect();
    // Each `.trust` covers one call: a loop trusts again at each turn
    // (the macro puts the `.trust` in the `op!`'s argument), so one turn's
    // `.trust` never covers another's.
    let mut trusts_left: BTreeMap<(TrustCall, &'static str), usize> = BTreeMap::new();
    for at in &trusted {
        *trusts_left.entry((at.call, at.argument)).or_default() += 1;
    }
    for call in calls {
        let run = match check_call(executor, handler, &call, &loaded) {
            Ok(run) => run,
            Err(code) => return Ok(Verdict::Dead(code)),
        };
        if !clean_call(&call, &held_clean) || !keys_trusted(&call, run, &mut trusts_left) {
            return Ok(Verdict::Dead("call_untrusted"));
        }
        checked.push((call, run));
    }
    // Every delivery checked before anything runs, too: declared, to a
    // person the run holds clean (else the row dies and nothing is
    // written). Then each person on their own (plan 0.3, RV-33; review
    // R3-1): one who may read what the handler read, and reference all
    // else it took (final review, M2), gets the message; one
    // who may not is passed over, with no Event and no reason on the row.
    // Nothing else depends on it: not the `op!`s, not the others'
    // messages, not the row's state, so nobody learns from a run what a
    // third party may read, and nobody holds back a handler by naming
    // someone who cannot read.
    // An agent set this run off (it acts, or it is up the chain of
    // triggers): a `deliver` needs a person's confirmation (design §4.1),
    // which comes in 0.4. Until then, refused before any effect (R1).
    let by_agent = acts_as_agent(snapshot.actor) || snapshot.by_agent;
    if by_agent && !deliveries.is_empty() {
        return Ok(Verdict::Dead("deliver_by_agent"));
    }
    let subject = match (deliveries.is_empty(), leased.subject) {
        (true, _) => None,
        (false, Some(subject)) if !tick => Some(subject),
        (false, _) => return Ok(Verdict::Dead("deliver_without_self")),
    };
    let mut to_deliver = Vec::with_capacity(deliveries.len());
    for delivery in &deliveries {
        let Some(spec) = handler.meta.delivers.get(delivery.index) else {
            return Ok(Verdict::Dead("deliver_undeclared"));
        };
        if !loaded.contains(&delivery.to) || !held_clean.contains(&delivery.to) {
            return Ok(Verdict::Dead("deliver_untrusted"));
        }
        let Some(subject) = subject else {
            return Ok(Verdict::Dead("deliver_without_self"));
        };
        match executor
            .recipient_reads(tx, root, delivery.to, subject, &read, &loaded)
            .await?
        {
            Recipient::Reads => to_deliver.push((*delivery, spec.fields, subject)),
            Recipient::Unreadable => {}
            Recipient::NotAPerson => return Ok(Verdict::Dead("deliver_not_a_person")),
        }
    }
    // The input of every call carries who acts (the causer, or the base
    // writing for the handler's owner), the authors of everything the
    // `do` read (plan 0.3, D12), and the authors of the Links its ids came
    // through (review R4-1).
    let acting_author = match owner {
        None => acting.principal(),
        Some(owner) => system_author(owner),
    };
    let mut base_authors = Authors::one(acting_author);
    base_authors.extend(&read_authors);
    let mut seen: Vec<usize> = Vec::with_capacity(checked.len());
    for (call, run) in checked {
        // The iteration of this `op!` (S4): how many calls of the same
        // index came before it in this run.
        let iteration = seen.iter().filter(|i| **i == call.index).count();
        seen.push(call.index);
        let key = call_key(root, leased.at, handler.meta.name, &call, iteration);
        let once = Once {
            key: &key,
            body_hash: input_hash(&call.input),
        };
        let origin = HandlerOrigin {
            input_authors: call_authors(&call, &base_authors, &link_authors),
            by_agent,
            depth: leased.depth,
            handler: handler.meta.name,
            event: leased.at,
        };
        executor
            .run_handler_call(
                tx,
                root,
                &acting,
                origin,
                call.object.0,
                run,
                call.input,
                once,
            )
            .await?;
    }
    // The messages, after the calls, in the same transaction (RV-20).
    let actor = acting.caller.actor;
    let mut delivered: Vec<usize> = Vec::with_capacity(to_deliver.len());
    let mut written: Vec<(String, [u8; 32], u128, u128)> = Vec::with_capacity(to_deliver.len());
    for (delivery, fields, subject) in to_deliver {
        let iteration = delivered.iter().filter(|i| **i == delivery.index).count();
        delivered.push(delivery.index);
        let (key, body_hash) = deliver_key(
            root,
            leased.at,
            handler.meta.name,
            &delivery,
            iteration,
            fields,
        );
        let to_authors = link_authors
            .get(&delivery.to)
            .cloned()
            .unwrap_or(Authors::Many);
        let message = executor
            .write_message(
                tx,
                root,
                MessageDraft {
                    handler: handler.meta.name,
                    fields,
                    to: delivery.to,
                    subject,
                    actor,
                    authors: &base_authors,
                    to_authors,
                    once: Once {
                        key: &key,
                        body_hash,
                    },
                },
            )
            .await?;
        if let Some(id) = message {
            written.push((key, body_hash, id, delivery.to));
        }
    }
    // One Event for the run's deliveries, whoever got a message (final
    // review of 0.3, B1): how many Events a run writes depends on what
    // its `do` asked for, never on who may read, so the `seq` of the
    // root (in every answer) tells nothing of a third party.
    if let Some(subject) = subject {
        let written: Vec<(u128, u128, Once<'_>)> = written
            .iter()
            .map(|(key, body_hash, id, to)| {
                (
                    *id,
                    *to,
                    Once {
                        key,
                        body_hash: *body_hash,
                    },
                )
            })
            .collect();
        let (run_key, run_hash) = delivered_key(root, leased.at, handler.meta.name);
        executor
            .deliveries_event(
                tx,
                root,
                Delivered {
                    handler: handler.meta.name,
                    at: leased.at,
                    subject,
                    actor,
                    written: &written,
                    once: Once {
                        key: &run_key,
                        body_hash: run_hash,
                    },
                },
            )
            .await?;
    }
    Ok(Verdict::Done)
}

/// The base's idempotency key of a delivery (as a call's, in its own
/// domain), and the hash of what it shows: the root, the Event, the
/// handler, the `deliver`'s index, its iteration and the person.
/// The key of a run's one `aprumo.message.delivered`: the run (root, what woke it, handler), nothing of
/// its recipients.
fn delivered_key(root: RootId, at: EventAt, handler: &str) -> (String, [u8; 32]) {
    let mut hasher = Sha256::new();
    part(&mut hasher, DELIVER_DOMAIN);
    part(&mut hasher, b"delivered");
    part(&mut hasher, &root.raw().to_be_bytes());
    match at {
        EventAt::Seq(seq) => {
            part(&mut hasher, b"seq");
            part(&mut hasher, &seq.to_be_bytes());
        }
        EventAt::Tick(micros) => {
            part(&mut hasher, b"tick");
            part(&mut hasher, &micros.to_be_bytes());
        }
    }
    part(&mut hasher, handler.as_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(KEY_PREFIX.len() + 64);
    key.push_str(KEY_PREFIX);
    for byte in digest {
        key.push_str(&format!("{byte:02x}"));
    }
    let mut body = Sha256::new();
    part(&mut body, DELIVER_DOMAIN);
    part(&mut body, b"delivered");
    (key, body.finalize().into())
}

fn deliver_key(
    root: RootId,
    at: EventAt,
    handler: &str,
    delivery: &Delivery,
    iteration: usize,
    fields: &[&str],
) -> (String, [u8; 32]) {
    let mut hasher = Sha256::new();
    part(&mut hasher, DELIVER_DOMAIN);
    part(&mut hasher, &root.raw().to_be_bytes());
    match at {
        EventAt::Seq(seq) => {
            part(&mut hasher, b"seq");
            part(&mut hasher, &seq.to_be_bytes());
        }
        EventAt::Tick(micros) => {
            part(&mut hasher, b"tick");
            part(&mut hasher, &micros.to_be_bytes());
        }
    }
    part(&mut hasher, handler.as_bytes());
    part(&mut hasher, &(delivery.index as u64).to_be_bytes());
    part(&mut hasher, &(iteration as u64).to_be_bytes());
    part(&mut hasher, &delivery.to.to_be_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(KEY_PREFIX.len() + 64);
    key.push_str(KEY_PREFIX);
    for byte in digest {
        key.push_str(&format!("{byte:02x}"));
    }
    let mut body = Sha256::new();
    part(&mut body, DELIVER_DOMAIN);
    for field in fields {
        part(&mut body, field.as_bytes());
    }
    (key, body.finalize().into())
}

/// Checks a call the `do` recorded against the handler's declaration, as
/// the worker is what runs: the `op!` at its index names this very
/// Operation (`calls[index]`), it is listed, a `system` handler has it in
/// `ops`, it is not `sensitive` (nor structural, for `system`), it does
/// not create, it acts on a target the handler read, and its input is
/// exactly its declared fields, with only ids of those targets. Returns
/// the catalog's Runnable (never the call's own).
// Refs: S1.
fn check_call(
    executor: &Executor,
    handler: &HandlerRun,
    call: &Call,
    loaded: &BTreeSet<u128>,
) -> Result<&'static Runnable, &'static str> {
    let Some(&(ty, short)) = handler.meta.calls.get(call.index) else {
        return Err("call_outside_calls");
    };
    if !same_name(call.run.meta.on, ty) || !same_name(call.run.meta.short, short) {
        return Err("call_swapped");
    }
    let Some(run) = executor.runnable((ty, short)) else {
        return Err("call_unlisted");
    };
    if let Acts::System { ops, .. } = handler.meta.authority {
        let in_ops = ops
            .iter()
            .any(|(t, s)| same_name(t, ty) && same_name(s, short));
        if !in_ops {
            return Err("call_outside_ops");
        }
        // Declaring `writes_access` is structural too, whatever a
        // hand-written `structural` says (plan 0.4, RV4-1).
        if run.meta.structural.is_some() || !run.meta.writes_access.is_empty() {
            return Err("call_structural");
        }
    }
    if run.meta.sensitive {
        return Err("call_sensitive");
    }
    if run.creates {
        return Err("call_creates");
    }
    if !loaded.contains(&call.object.0) {
        return Err("call_target");
    }
    if !input_fits(run, &call.input, loaded) {
        return Err("call_input");
    }
    Ok(run)
}

/// Whether a call acts only on clean Objects: its `self` and every id of
/// its input are in `held_clean` (again where the calls are run).
// Refs: S1.
fn clean_call(call: &Call, held_clean: &BTreeSet<u128>) -> bool {
    let ids_clean = call.input.values().all(|value| match value {
        InputValue::Id(id) => held_clean.contains(id),
        InputValue::Ids(ids) => ids.iter().all(|id| held_clean.contains(id)),
        _ => true,
    });
    held_clean.contains(&call.object.0) && ids_clean
}

/// Whether every key field of the call (the input a `Lookup` target finds
/// its Object by) that holds a value, not an id, was trusted by name at
/// this `op!` (`.trust`): the `do` cannot find an Object by a value it
/// read from an Object it was not told to trust. Each key
/// takes one of the `.trust`s left at its place, so a `.trust` covers one
/// call only.
// Refs: review R4-2; 0.3 R5.
fn keys_trusted(
    call: &Call,
    run: &Runnable,
    trusts_left: &mut BTreeMap<(TrustCall, &'static str), usize>,
) -> bool {
    // Each key field once, however many targets find their Object by it.
    let keys: BTreeSet<&'static str> = run
        .targets
        .iter()
        .filter_map(|target| match target.origin {
            Origin::Lookup { input: field, .. } => Some(field),
            _ => None,
        })
        .filter(|field| {
            !matches!(
                call.input.get(field),
                None | Some(InputValue::Id(_) | InputValue::Ids(_) | InputValue::Absent)
            )
        })
        .collect();
    keys.into_iter().all(|field| {
        let Some(left) = trusts_left.get_mut(&(TrustCall::Op(call.index), field)) else {
            return false;
        };
        let Some(after) = left.checked_sub(1) else {
            return false;
        };
        *left = after;
        true
    })
}

/// The authors of a call's input: `base`, and the authors of the Link its
/// target and each of its ids came through (`many` when not known).
fn call_authors(call: &Call, base: &Authors, links: &BTreeMap<u128, Authors>) -> Authors {
    let mut authors = base.clone();
    let mut ids = vec![call.object.0];
    for value in call.input.values() {
        match value {
            InputValue::Id(id) => ids.push(*id),
            InputValue::Ids(list) => ids.extend(list.iter().copied()),
            _ => {}
        }
    }
    for id in ids {
        if let Some(link) = links.get(&id) {
            authors.extend(link);
        }
    }
    authors
}

/// The input has exactly the Operation's fields, each fitting its
/// declaration, and its ids are of Objects the handler read.
fn input_fits(run: &Runnable, input: &InputValues, loaded: &BTreeSet<u128>) -> bool {
    if input.len() != run.input.len() {
        return false;
    }
    run.input.iter().all(|field| {
        let Some(value) = input.get(field.name) else {
            return false;
        };
        let ids_read = match value {
            InputValue::Id(id) => loaded.contains(id),
            InputValue::Ids(ids) => ids.iter().all(|id| loaded.contains(id)),
            _ => true,
        };
        ids_read && check_field(field, value).is_ok()
    })
}

/// A length-prefixed part of a hash.
fn part(hasher: &mut Sha256, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    hasher.update(len.to_be_bytes());
    hasher.update(bytes);
}

/// The idempotency key of a call: `aprumo/handler/v1:` and the
/// hex SHA-256 of the root, the Event (`seq`) or the `Tick` (`tick`, when
/// it was due), the handler, the `op!`'s static index, its iteration in
/// this run and its target, each length-prefixed. 82 characters.
// Refs: RV-4; S4.
fn call_key(root: RootId, at: EventAt, handler: &str, call: &Call, iteration: usize) -> String {
    let mut hasher = Sha256::new();
    part(&mut hasher, &root.raw().to_be_bytes());
    match at {
        EventAt::Seq(seq) => {
            part(&mut hasher, b"seq");
            part(&mut hasher, &seq.to_be_bytes());
        }
        EventAt::Tick(micros) => {
            part(&mut hasher, b"tick");
            part(&mut hasher, &micros.to_be_bytes());
        }
    }
    part(&mut hasher, handler.as_bytes());
    part(&mut hasher, &(call.index as u64).to_be_bytes());
    part(&mut hasher, &(iteration as u64).to_be_bytes());
    part(&mut hasher, &call.object.0.to_be_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(KEY_PREFIX.len() + 64);
    key.push_str(KEY_PREFIX);
    for byte in digest {
        key.push_str(&format!("{byte:02x}"));
    }
    key
}

/// SHA-256 of the canonical input, in the domain `aprumo/handler-input/v1`:
/// each field, in name order, length-prefixed name and value.
// Refs: RV-28.
fn input_hash(input: &InputValues) -> [u8; 32] {
    let mut hasher = Sha256::new();
    part(&mut hasher, INPUT_DOMAIN);
    for (name, value) in input {
        part(&mut hasher, name.as_bytes());
        part(&mut hasher, &value.to_bytes());
    }
    hasher.finalize().into()
}

/// What a `do` that ended well asked for.
struct Done {
    calls: Vec<Call>,
    /// The tainted Objects it cleared.
    cleared: BTreeSet<u128>,
    /// Where it trusted a value.
    trusted: Vec<TrustAt>,
    /// The messages it asked for.
    deliveries: Vec<Delivery>,
}

/// How a `do` ended.
enum DoEnd {
    /// The calls, the tainted Objects the `do` cleared, and where it
    /// trusted a value.
    Calls(Done),
    Stopped(HandlerStop),
    TimedOut,
    Panicked,
    /// [`MAX_STUCK_RUNS`] runs are still going: not started.
    Stuck,
    /// No thread could be started.
    NoThread,
}

/// Runs the `do` on a thread of its own, under [`DO_TIME_LIMIT`]. A panic
/// ends the thread and is the row's failure; a `do` past the limit is left
/// running (nothing stops a thread from outside) and counted in [`STUCK`]
/// until it ends, up to [`MAX_STUCK_RUNS`].
async fn run_do(
    handler: &'static HandlerRun,
    event: HandlerEvent,
    targets: Vec<Vec<Loaded>>,
    trust: Vec<Vec<TargetTrust>>,
) -> DoEnd {
    if STUCK.load(Ordering::SeqCst) >= MAX_STUCK_RUNS {
        return DoEnd::Stuck;
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let state = Arc::new(AtomicU8::new(RUNNING));
    let shared = Arc::clone(&state);
    let spawned = std::thread::Builder::new()
        .name("aprumo-handler-do".to_owned())
        .spawn(move || {
            let calls = Calls::new();
            let cx = HandlerContext::with_trust(event, &targets, &trust);
            let result = (handler.run)(&cx, &calls).map(|()| {
                let cleared = calls.cleared();
                let trusted = calls.trusted();
                let deliveries = calls.deliveries();
                Done {
                    calls: calls.finish(),
                    cleared,
                    trusted,
                    deliveries,
                }
            });
            // Ended in time: nothing to count. Ended after the worker gave
            // up on it: it counted this run in STUCK, which ends now.
            let ended_in_time = shared
                .compare_exchange(RUNNING, FINISHED, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok();
            if !ended_in_time {
                STUCK.fetch_sub(1, Ordering::SeqCst);
            }
            // The worker may have stopped waiting: nothing to tell then.
            let _ = sender.send(result);
        });
    if spawned.is_err() {
        return DoEnd::NoThread;
    }
    match tokio::time::timeout(DO_TIME_LIMIT, receiver).await {
        Ok(Ok(Ok(done))) => DoEnd::Calls(done),
        Ok(Ok(Err(stop))) => DoEnd::Stopped(stop),
        // The thread ended without sending: it panicked.
        Ok(Err(_)) => DoEnd::Panicked,
        Err(_) => {
            // Counted first, then given up on: if the thread ended in
            // between, it moved the state first and the count is undone
            // here; if not, the thread undoes it when it ends.
            STUCK.fetch_add(1, Ordering::SeqCst);
            let abandoned = state
                .compare_exchange(RUNNING, ABANDONED, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok();
            if !abandoned {
                STUCK.fetch_sub(1, Ordering::SeqCst);
            }
            DoEnd::TimedOut
        }
    }
}

/// How a failure of storage or of an Operation counts.
enum Failure {
    /// A SQLSTATE of [`TRANSIENT_SQLSTATES`] (this one): the row waits its
    /// due time.
    Transient(String),
    /// The connection itself failed: the lease will end by itself.
    Connection(Error),
    /// Anything else: `dead`, with this reason (a code, never a value).
    Definitive(String),
}

fn classify(error: ExecError) -> Failure {
    let code = match error {
        ExecError::Storage(Error::Database { code, .. })
            if TRANSIENT_SQLSTATES.contains(&code.as_str()) =>
        {
            return Failure::Transient(code);
        }
        ExecError::Storage(error @ Error::Client(_)) => return Failure::Connection(error),
        // The SQLSTATE says what failed (five characters, never a value).
        ExecError::Storage(Error::Database { code, .. }) => {
            return Failure::Definitive(format!("storage_{code}"));
        }
        ExecError::Storage(Error::UnknownZone { .. }) => "unknown_zone",
        ExecError::Storage(_) => "storage",
        ExecError::Denied => "denied",
        ExecError::NotFound => "not_found",
        ExecError::Unauthenticated => "unauthenticated",
        ExecError::Conflict => "conflict",
        ExecError::InvariantViolated { .. } => "invariant",
        ExecError::CheckFailed => "check_failed",
        ExecError::StepUpRequired => "step_up",
        // 429 inside a handler is definitive (RV-22).
        ExecError::TooManyPending => "too_many_pending",
        ExecError::TooManyWaiting => "too_many_waiting",
        ExecError::RateLimited => "rate_limited",
        ExecError::IdempotencyMismatch => "idempotency_mismatch",
        ExecError::BadIdempotencyKey => "idempotency_key",
        ExecError::Input(_) => "input",
        ExecError::Apply(_) => "apply",
        ExecError::TooManyWrites => "too_many_writes",
        ExecError::TooDeep => "too_deep_object",
        ExecError::TooManyReads => "too_many_reads",
        ExecError::UndeclaredEffect => "undeclared_effect",
        ExecError::CheckWrote => "check_wrote",
        ExecError::NoSuchRole => "no_such_role",
        ExecError::StoredValue { .. } => "stored_value",
        ExecError::StoredProvenance { .. } => "stored_provenance",
        ExecError::StoredOrigin { .. } => "stored_origin",
        ExecError::StoredPolicies { .. } => "stored_policies",
        ExecError::BadFilter => "bad_filter",
        ExecError::BadCursor => "bad_cursor",
        ExecError::AggregateTooLarge => "aggregate_too_large",
    };
    Failure::Definitive(code.to_owned())
}

/// Ends a row in the work transaction: `done` or `skipped`.
async fn finish(
    tx: &Transaction<'_>,
    root: RootId,
    leased: &Lease,
    state: &str,
    reason: Option<&str>,
) -> Result<(), Error> {
    tx.execute(
        "UPDATE aprumo.outbox
         SET state = $3, reason = $4, finished_at = now(), leased_until = NULL
         WHERE root = $1::text::uuid AND id = $2::text::uuid",
        &[
            &uuid_text(root.raw()),
            &uuid_text(leased.id),
            &state,
            &reason,
        ],
    )
    .await?;
    one_less_pending(tx, root, leased.id).await?;
    Ok(())
}

/// Marks a row `dead`, with its Event, in a transaction of its own (after
/// the work was rolled back), if the lease is still ours.
async fn mark_dead(
    client: &mut Client,
    root: RootId,
    leased: &Lease,
    code: &str,
) -> Result<Ended, WorkerError> {
    let tx = begin_short(client, root).await?;
    let marked = tx
        .execute(
            "UPDATE aprumo.outbox
             SET state = 'dead', reason = $4, finished_at = now(), leased_until = NULL
             WHERE root = $1::text::uuid AND id = $2::text::uuid AND lease_id = $3::text::uuid
               AND state = 'pending'",
            &[
                &uuid_text(root.raw()),
                &uuid_text(leased.id),
                &uuid_text(leased.lease_id),
                &code,
            ],
        )
        .await?;
    if marked == 0 {
        tx.rollback().await?;
        return Ok(Ended::Lost);
    }
    chain::append(
        &tx,
        root,
        handler_draft(DEAD_EVENT, &leased.handler, Some(leased.at), code),
    )
    .await?;
    one_less_pending(&tx, root, leased.id).await?;
    tx.commit().await?;
    Ok(Ended::Dead)
}

/// Gives a row back after a transient failure: it waits for the due time
/// its lease already set. The row keeps the failure's SQLSTATE (`code`;
/// none for a row given back for no fault of its own) as its reason while
/// it waits: if its next lease finds it past its attempts, it dies
/// `max_attempts:<code>`.
async fn release(
    client: &mut Client,
    root: RootId,
    leased: &Lease,
    code: Option<&str>,
) -> Result<(), WorkerError> {
    let tx = begin_short(client, root).await?;
    tx.execute(
        "UPDATE aprumo.outbox SET leased_until = NULL, reason = $4
         WHERE root = $1::text::uuid AND id = $2::text::uuid AND lease_id = $3::text::uuid
           AND state = 'pending'",
        &[
            &uuid_text(root.raw()),
            &uuid_text(leased.id),
            &uuid_text(leased.lease_id),
            &code,
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixed vector of migration 0012 (`aprumo.partition_of`).
    #[test]
    fn partition_of_matches_the_vector() {
        let cases = [(0u128, 1u32), (0xa, 3), (0xb, 0), (0xe, 2), (u128::MAX, 1)];
        for (raw, partition) in cases {
            assert_eq!(partition_of(RootId::from_raw(raw)), partition, "{raw:x}");
        }
    }

    #[test]
    fn settings_have_ceilings() {
        let cancel = QueryCancel::new(tokio_postgres::NoTls);
        let ok = |batch, interval, lease, attempts, partition| {
            WorkerSettings::new(batch, interval, lease, attempts, partition, cancel.clone()).err()
        };
        let second = Duration::from_secs(1);
        assert_eq!(ok(50, second, MIN_LEASE, 10, 3), None);
        assert_eq!(
            ok(0, second, MIN_LEASE, 10, 0),
            Some(SettingsError::Batch(0))
        );
        assert_eq!(
            ok(51, second, MIN_LEASE, 10, 0),
            Some(SettingsError::Batch(51))
        );
        assert_eq!(
            ok(1, second, MIN_LEASE, 11, 0),
            Some(SettingsError::Attempts(11))
        );
        assert_eq!(
            ok(1, second, MIN_LEASE, 0, 0),
            Some(SettingsError::Attempts(0))
        );
        assert_eq!(
            ok(1, second, MIN_LEASE - Duration::from_millis(1), 1, 0),
            Some(SettingsError::Lease(MIN_LEASE - Duration::from_millis(1)))
        );
        assert_eq!(
            ok(1, second, MIN_LEASE, 1, 4),
            Some(SettingsError::Partition(4))
        );
        assert_eq!(
            ok(1, Duration::ZERO, MIN_LEASE, 1, 0),
            Some(SettingsError::Interval(Duration::ZERO))
        );
    }

    /// A row's work transaction gives up (on a lock, then on all it
    /// waits for or runs) well before the transaction's limit, whose end
    /// closes the session: the ceilings in their order.
    #[test]
    fn a_row_gives_up_before_the_transaction_limit() {
        let limit = Duration::from_millis(TRANSACTION_LIMIT_MS as u64);
        assert!(WORK_INDEX_LOCK_TIMEOUT < ROW_LOCK_TIMEOUT);
        assert!(ROW_LOCK_TIMEOUT < ROW_DEADLINE);
        // Past the deadline, a `do` (no statement to cancel) may still
        // run, then a cancel may wait and miss once before one lands.
        let last_cancel = ROW_DEADLINE + DO_TIME_LIMIT + ROW_CANCEL_EVERY * 2;
        assert!(last_cancel + Duration::from_millis(500) <= limit);
        assert!(ROW_CANCEL_EVERY < ROW_LOCK_TIMEOUT);
    }

    /// Past its deadline, a row's statement is cancelled, and again until
    /// the work ends (a cancel may land between statements, during the
    /// `do`); before it, never.
    #[tokio::test]
    async fn past_its_deadline_a_row_is_cancelled_until_it_ends() {
        let ms = Duration::from_millis;
        let sent = AtomicUsize::new(0);
        let cancel = || {
            sent.fetch_add(1, Ordering::SeqCst);
            async {}
        };
        let slow = async {
            tokio::time::sleep(ms(150)).await;
            7
        };
        let (ended, counted) = within_deadline(slow, ms(20), ms(25), ms(100), cancel).await;
        assert_eq!(ended, 7);
        assert!(sent.load(Ordering::SeqCst) >= 3, "{sent:?}");
        assert_eq!(counted, sent.load(Ordering::SeqCst));
        sent.store(0, Ordering::SeqCst);
        assert_eq!(
            within_deadline(async { 8 }, ms(20), ms(25), ms(100), cancel).await,
            (8, 0)
        );
        assert_eq!(sent.load(Ordering::SeqCst), 0);
    }

    /// A cancel slower than [`ROW_CANCEL_EVERY`] is waited for to its end,
    /// never dropped half sent (preparation of 0.3.0): a cancel dropped
    /// in flight may still reach the server later, on another statement.
    #[tokio::test]
    async fn a_cancel_on_its_way_is_never_dropped() {
        let ms = Duration::from_millis;
        let started = AtomicUsize::new(0);
        let ended = AtomicUsize::new(0);
        let cancel = || {
            started.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(ms(60)).await;
                ended.fetch_add(1, Ordering::SeqCst);
            }
        };
        let slow = async {
            tokio::time::sleep(ms(100)).await;
            9
        };
        let (output, _sent) = within_deadline(slow, ms(20), ms(25), ms(500), cancel).await;
        assert_eq!(output, 9);
        let started = started.load(Ordering::SeqCst);
        assert!(started >= 1, "no cancel was sent");
        assert_eq!(ended.load(Ordering::SeqCst), started);
    }

    /// A root's failure is named by a code, never by a value.
    #[test]
    fn a_failure_code_names_the_variant() {
        let code = |error| failure_code(&WorkerError::Storage(error));
        let local = Error::LocalTime {
            calendar: "c".to_owned(),
            zone: "z".to_owned(),
            micros: 7,
            local: "secret".to_owned(),
        };
        assert_eq!(code(local), "local_time");
        let db = Error::Database {
            code: "55P03".to_owned(),
            table: Some("t".to_owned()),
            constraint: None,
        };
        assert_eq!(code(db), "55P03");
        assert_eq!(code(Error::Malformed { seq: 3 }), "malformed");
        let wrong = WorkerError::WrongPartition {
            root: 1,
            partition: 2,
        };
        assert_eq!(failure_code(&wrong), "wrong_partition");
    }

    #[test]
    fn transient_is_a_closed_list() {
        let db = |code: &str| {
            ExecError::Storage(Error::Database {
                code: code.to_owned(),
                table: None,
                constraint: None,
            })
        };
        for code in TRANSIENT_SQLSTATES {
            assert!(matches!(classify(db(code)), Failure::Transient(c) if c == code));
        }
        for code in ["23505", "42501", "AP001", "53300"] {
            assert!(matches!(classify(db(code)), Failure::Definitive(_)));
        }
        assert!(matches!(
            classify(ExecError::TooManyPending),
            Failure::Definitive(_)
        ));
    }
}
