//! The executor: runs one Operation, in a fixed order, in one transaction.
//!
//! Read `Executor::run` top to bottom; each numbered step is one of these:
//!
//! 1. Open the root's transaction (the membership lock first), establish
//!    whose authority the caller uses (an agent: its delegation), and claim
//!    the call's `Idempotency-Key`.
//! 2. Refuse what depends on no Object (outside `callers`, the group held
//!    nowhere); authorize the Operation on an existing `self`, with the
//!    roles read from `member_of` and the grants on its ancestors.
//! 3. Resolve the `uses` paths.
//! 4. Lock everything read or written, and the ancestors of each (whose
//!    grants count), in canonical `(root, id)` order.
//! 5. Authorize the Operation again on the locked `self` (or, creating, on
//!    the new Object under its parent), and each mode of each target.
//! 6. Run `check`.
//! 7. Run `apply` (and the Operations written through) to get the effects
//!    (6 and 7 are pure and synchronous: `check_and_apply`).
//! 8. Apply the effects; check invariants, uniqueness, the write ceiling
//!    and, for a new Object, `<type>.create` on it.
//! 9. Write state and Events, then commit.
//!
//! What the caller learns depends only on what it already knows (design
//! §12): a refused or missing `self` is [`ExecError::NotFound`]; a failure
//! on a target (missing, of another type, not authorized, breaking an
//! invariant the actor cannot read) is [`ExecError::Conflict`];
//! [`ExecError::Denied`] only when no Object is involved.
// Refs: M4b.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime};

use aprumo::authz::{self, Authorizer, Decision, Gift, Request, RootPolicies};
use aprumo::catalog::{Agents, Catalog, CatalogError, CedarAttr, LinkEnd, LinkKind, LinkSide};
use aprumo::decl::{
    CalendarRefused, Declarations, Direction, Init, LinkMeta, ListOrder, ReadModelMeta, ReadScope,
    ShadowedLink, TypeMeta, ValueType, holds,
};
use aprumo::event::{Draft, DraftField};
use aprumo::id::RootId;
use aprumo::money::{Currency, Money, MoneyError, Qty};
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::provenance::{Authors, Claim, Provenance, Source};
use aprumo::run::{
    ApplyContext, ApplyError, Delta, Effect, Input, InputError, InputValue, InputValues, Loaded,
    Mode, Operation, Origin, PathStep, Recorder, Runnable, Target, Value,
};
use serde_json::Value as Json;
use tokio_postgres::{Client, Transaction};

use crate::roles::Identity;

mod aggregate;
mod backfill;
mod confirmation;
pub(crate) mod handler;
pub(crate) mod inbox;
pub use backfill::{BACKFILL_BATCH, Backfill};
pub use confirmation::{
    CONFIRM_TTL, CONFIRMATION_RETENTION, CONFIRMATION_SWEEP_BATCH, ConfirmationSweep,
    sweep_confirmations,
};
pub use handler::{BORN_DEAD, DeadCursor, DeadRow, MAX_DEAD_ROWS};
pub use inbox::{
    ARCHIVE_EVENT, DELIVERED_EVENT, INBOX, INBOX_MAX_PAGE, InboxPage, MESSAGE_ABOUT, MESSAGE_TO,
    MESSAGE_TYPE, Message, MessageSubject, READ_EVENT,
};

use crate::{Error, begin_root, begin_root_read_only, chain, new_id, parse_uuid, roles, uuid_text};
pub use aggregate::{
    AGGREGATE_EVENT, AggGroup, AggScope, Aggregated, DimValue, Measured, ScopeBlock, canonical,
};

/// Most Objects and Links one execution may write (design §4).
pub const MAX_WRITES: usize = 500;

/// Most Objects one execution may reach and lock through its `uses`
/// paths (targets and the Objects the paths go through).
pub const MAX_READS: usize = 1_000;

/// Most Objects on a chain of `parent`, the Object included. Creating a
/// child deeper than this is refused; grants are read along the chain.
pub const MAX_DEPTH: usize = 16;

/// How long a successful call is remembered under its `Idempotency-Key`.
pub const IDEMPOTENCY_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

/// Longest `Idempotency-Key`, in characters (printable ASCII).
pub const IDEMPOTENCY_KEY_MAX: usize = 255;

/// Keys that start with this are the base's own (a handler's `op!`):
/// a call from outside never uses one (`BadIdempotencyKey`).
pub const RESERVED_KEY_PREFIX: &str = "aprumo/";

/// Longest validity of a delegation to an agent. Renewing is delegating
/// again (with step-up); an app may ask for less.
pub const MAX_DELEGATION: Duration = Duration::from_secs(90 * 24 * 60 * 60);

/// How recent a step-up must be for a `sensitive` Operation.
pub const STEP_UP_WINDOW: Duration = Duration::from_secs(5 * 60);

/// `unique` checks are serialized by a one-integer advisory lock (a key
/// space apart from the two-integer locks): the root's internal `lock_id`
/// in the high 32 bits and `hashtext(type/attrs/values)` masked to the low
/// 32. Two roots never share it; a hash collision only serializes two
/// values of the same root. It could meet the migration lock (also one
/// integer) only at a `lock_id` of about 1.6e9.
const UNIQUE_LOCK_LOW_BITS: i64 = 0xffff_ffff;

/// Who calls, as the authentication layer established it.
///
/// Build it only from a verified token (`aprumo-axum` does, for its
/// routes): the actor from the identity table, `step_up_at` from the
/// token's `auth_time` when its `acr` is the step-up one. A `Caller` made by
/// hand with `step_up_at: Some(now)` skips the step-up: tests only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The root the actor signed in to. Every call checks it is the root
    /// it acts on: a `Caller` from one root never acts in another.
    pub root: RootId,
    /// The actor (and on whose behalf).
    pub actor: Actor,
    /// When the human behind the actor last stepped up, if ever (from a
    /// verified token, never set by hand outside tests).
    pub step_up_at: Option<SystemTime>,
}

/// What a successful execution did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Sequence of the Operation's Event.
    pub event: u64,
    /// Id of the Object created (with `creates: true`).
    pub created: Option<u128>,
}

/// Why an execution did nothing.
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    /// A refusal that does not depend on any Object: the caller is outside
    /// the Operation's callers or holds its group nowhere, a creation
    /// without a parent is refused, or a gift would escalate.
    #[error("not allowed")]
    Denied,
    /// `self` does not exist, is of another type, or the caller may not run
    /// the Operation on it: the same answer for all three.
    #[error("not found")]
    NotFound,
    /// The caller is not who it claims: an agent without a valid
    /// delegation from the person it acts for, or not a member of the role
    /// it acts for.
    #[error("not authenticated")]
    Unauthenticated,
    /// The `Idempotency-Key` is empty, too long or not printable ASCII.
    #[error("bad idempotency key")]
    BadIdempotencyKey,
    /// A list's filter is not declared by the read model, repeated, or not
    /// a value of its attribute's type.
    #[error("bad filter")]
    BadFilter,
    /// A list's cursor was refused (tampered, expired or of another
    /// context): checked after the `view` and the filters.
    #[error("bad cursor")]
    BadCursor,
    /// An aggregate query past a ceiling: a scope with
    /// more than `max_rows` rows, more than `MAX_AGG_SCOPES_PER_QUERY`
    /// scopes, more than `MAX_AGG_ROWS_CEILING` rows or
    /// `MAX_AGG_FORBID_EVALUATIONS` Cedar evaluations in all, or a shown
    /// group's sum past what `i128` holds: a fixed 422.
    // Refs: plan-leitura L4.
    #[error("aggregate too large")]
    AggregateTooLarge,
    /// Past `MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR` in the hour.
    #[error("rate limited")]
    RateLimited,
    /// The root already has [`crate::worker::MAX_PENDING_PER_ROOT`]
    /// handler runs waiting: the Operation that would add more is refused
    /// whole. A fixed 429.
    // Refs: plan 0.3; RV-22.
    #[error("too many pending handler runs")]
    TooManyPending,
    /// The root already has [`crate::worker::MAX_WAITING_PER_ROOT`]
    /// handler runs of an `after` waiting for their time: the Operation
    /// that would add more is refused whole. A fixed 429, apart
    /// from [`ExecError::TooManyPending`].
    // Refs: D-0068.
    #[error("too many handler runs waiting for their time")]
    TooManyWaiting,
    /// A stored value an aggregate sums or groups by does not read as the
    /// attribute's type (a sum within `aprumo::money::REACHABLE`, an `Int`
    /// dimension within `MAX_JSON_INT`): never a zero nor a `null`.
    #[error("stored value of `{attr}` does not read")]
    StoredValue {
        /// The summed attribute.
        attr: &'static str,
    },
    /// A stored provenance does not read (`objects.attr_meta` of this
    /// Object, entry of this attribute): never read as `many` in silence.
    #[error("stored provenance of `{attr}` of Object {object:032x} does not read")]
    StoredProvenance {
        /// The Object, raw.
        object: u128,
        /// The attribute.
        attr: String,
    },
    /// An Event the provenance backfill reads has an origin that does not
    /// read (the column's `CHECK` keeps this from happening).
    #[error("stored Event {seq} has an origin that does not read")]
    StoredOrigin {
        /// The Event's `seq`.
        seq: i64,
    },
    /// The root's stored policies no longer pass `root_policies` (a rule
    /// added after they were written): nothing in the root is allowed until
    /// they are rewritten. A 500, so the operator sees the root and why.
    #[error("the stored policies of root {root:032x} are refused: {error}")]
    StoredPolicies {
        /// The root, raw.
        root: u128,
        /// Why `root_policies` refuses them.
        error: authz::PolicyError,
    },
    /// The `Idempotency-Key` was used for another call (another body).
    #[error("idempotency key reused")]
    IdempotencyMismatch,
    /// A `sensitive` step without a recent step-up.
    #[error("step-up required")]
    StepUpRequired,
    /// The generic conflict (design §12): a target missing, not readable by
    /// the actor, a repeated `unique` value, or a failure the actor may not
    /// learn more about.
    #[error("conflict")]
    Conflict,
    /// An invariant of an Object the actor can read would break.
    #[error("invariant `{attr}` of `{type_name}` would break")]
    InvariantViolated {
        /// Type.
        type_name: &'static str,
        /// Attribute.
        attr: &'static str,
    },
    /// `check` refused.
    #[error("check failed")]
    CheckFailed,
    /// More than [`MAX_WRITES`] Objects and Links.
    #[error("too many writes")]
    TooManyWrites,
    /// The new Object would sit deeper than [`MAX_DEPTH`].
    #[error("too deep")]
    TooDeep,
    /// The paths reach more than [`MAX_READS`] Objects.
    #[error("too many reads")]
    TooManyReads,
    /// `apply` recorded an effect its declarations do not allow.
    #[error("undeclared effect")]
    UndeclaredEffect,
    /// `check` tried to write (it only decides).
    #[error("check wrote")]
    CheckWrote,
    /// The role is not one of the catalog's roles.
    #[error("no such role")]
    NoSuchRole,
    /// The input breaks its declaration.
    #[error(transparent)]
    Input(#[from] InputError),
    /// `apply` asked for something it may not.
    #[error(transparent)]
    Apply(#[from] ApplyError),
    /// Storage failed.
    #[error(transparent)]
    Storage(#[from] Error),
}

impl From<tokio_postgres::Error> for ExecError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Storage(error.into())
    }
}

/// Why the executor would not start, or a root could not be created.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    /// An Operation resolves a Link other than the listed one.
    #[error(transparent)]
    Shadowed(#[from] ShadowedLink),
    /// The catalog is inconsistent.
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    /// The root policies are invalid.
    #[error(transparent)]
    Policy(#[from] authz::PolicyError),
    /// A calendar written by hand that `define_calendar!` would refuse,
    /// or one a handler uses that is not the listed one.
    // Refs: D-0069.
    #[error(transparent)]
    Calendar(#[from] CalendarRefused),
    /// Storage failed.
    #[error(transparent)]
    Storage(#[from] Error),
}

/// Lock strength, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    /// `FOR KEY SHARE`: referenced (a parent, a Link end).
    KeyShare,
    /// `FOR SHARE`: read.
    Share,
    /// `FOR NO KEY UPDATE`: written.
    Update,
}

/// The canonical lock order: by id (one root per transaction), each Object
/// once, at the strongest strength asked for. Two executions locking the
/// same Objects always take them in the same order, so they cannot
/// deadlock on them.
pub fn lock_order(requests: &[(u128, Strength)]) -> Vec<(u128, Strength)> {
    let mut by_id: BTreeMap<u128, Strength> = BTreeMap::new();
    for (id, strength) in requests {
        let slot = by_id.entry(*id).or_insert(*strength);
        *slot = (*slot).max(*strength);
    }
    by_id.into_iter().collect()
}

/// Whether running `run` gives or takes a membership: its transaction
/// takes the membership lock exclusive (first command after binding).
fn gives_membership(run: &Runnable) -> bool {
    run.targets
        .iter()
        .flat_map(|t| t.modes)
        .any(|m| matches!(m, Mode::Link(l) | Mode::Unlink(l) if l.kind == LinkKind::MemberOf))
}

/// The handler run that asked for an Operation (the worker sets it).
#[derive(Clone, Debug)]
pub(crate) struct HandlerOrigin {
    /// The authors of the Operation's input: the acting principal and the
    /// authors of everything the `do` read.
    // Refs: plan 0.3; D12.
    pub(crate) input_authors: Authors,
    /// An agent set the run off (its row says so): the rows the Operation
    /// writes say so too (design §4.1).
    pub(crate) by_agent: bool,
    /// The depth of its outbox row: the rows the Operation writes are one
    /// deeper.
    pub(crate) depth: i32,
    /// The handler.
    pub(crate) handler: &'static str,
    /// What woke it: an Event's seq, or when a `Tick` was due.
    pub(crate) event: aprumo::handler::EventAt,
}

/// Field of a handler-run Operation's Event naming the handler (a dot: no
/// input field can be named so).
pub const HANDLER_FIELD: &str = "aprumo.handler";
/// Field of a handler-run Operation's Event with the seq of the Event that
/// woke the handler (its cause).
// Refs: plan 0.3; R1b.
pub const CAUSE_FIELD: &str = "aprumo.cause";

/// Runs Operations of one app.
pub struct Executor {
    declarations: Declarations,
    catalog: Catalog,
    authorizer: Authorizer,
    /// When it was made, in µs since 1970: the start of its process, which
    /// orders binaries as writers of schedules.
    // Refs: D-0067.
    started: i64,
}

/// An Object as read: type and attributes.
struct Row {
    type_name: String,
    attrs: BTreeMap<String, Value>,
    /// The provenance kept of each attribute (`objects.attr_meta`); an
    /// attribute missing here is untrusted.
    provenance: BTreeMap<String, Provenance>,
}

/// Whom an identity signs in as: a new principal (its id made by the
/// server) or an existing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityOf {
    /// A new principal of this kind.
    New(PrincipalKind),
    /// A principal already in the root.
    Existing(Principal),
}

/// Principal kinds an identity may sign in as. The system and external
/// authors never sign in.
const SIGN_IN_KINDS: [PrincipalKind; 4] = [
    PrincipalKind::Person,
    PrincipalKind::Contact,
    PrincipalKind::Agent,
    PrincipalKind::Integration,
];

/// A call to run at most once: its `Idempotency-Key` and the hash of its
/// body (as the transport received it).
#[derive(Clone, Copy, Debug)]
pub struct Once<'a> {
    /// The key.
    pub key: &'a str,
    /// SHA-256 of the body.
    pub body_hash: [u8; 32],
}

/// One call of an Operation, as a transport hands it over.
#[derive(Debug)]
pub struct Call<'a> {
    /// The root (from the path, checked against the token).
    pub root: RootId,
    /// Who calls.
    pub caller: Caller,
    /// The existing `self` (from the path), or none when creating.
    pub this: Option<u128>,
    /// What runs.
    pub run: &'static Runnable,
    /// The decoded input.
    pub input: InputValues,
    /// The `Idempotency-Key`, if the transport requires it.
    pub once: Option<Once<'a>>,
}

/// Whose authority an execution uses.
#[derive(Clone, Debug)]
struct Authority {
    /// Whose roles and grants count: the caller, or the person an agent
    /// acts for.
    holder: Principal,
    /// The holder's roles (or the role an agent acts for).
    roles: Vec<String>,
    /// For an agent acting for a person: its delegation's groups.
    delegated: Option<BTreeSet<String>>,
    /// For an agent acting for a person: the agent, checked as itself
    /// against every forbid but the base owner one (the person is the
    /// principal of the policies).
    agent: Option<Principal>,
    /// The grant Links that count, by id: `None`, every grant the holder
    /// has now; `Some`, only these (a `causer` handler: the grants of the
    /// snapshot that still exist).
    grants: Option<BTreeSet<u128>>,
}

/// What authorization needs inside one execution.
struct Scope<'a, 't> {
    tx: &'a Transaction<'t>,
    root: RootId,
    caller: authz::Caller,
    /// An agent acting for the caller's person (see [`Authority`]).
    agent: Option<Principal>,
    policies: RootPolicies,
    /// Grants the caller holds on each Object (from it or its ancestors).
    held: BTreeMap<u128, Vec<GrantHeld>>,
    /// The `cedar_attr` Links from each Object, read ahead (a list reads
    /// them for every row at once): (Link name, `to`). An Object absent here
    /// has its Links read when authorized.
    cedar_links: BTreeMap<u128, Vec<(String, u128)>>,
    /// How every request of this call came ([`authz::Entry`]): it picks
    /// the base set and writes `context.via` (and `context.confirmed_by`).
    /// Set by the method that opens the call, never from an input; nested
    /// Operations run under the same entry.
    entry: authz::Entry,
}

/// A group held through a grant Link given on Object `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GrantHeld {
    group: &'static str,
    at: u128,
    /// The Link lets whoever holds it give the group on.
    reshare: bool,
}

/// A Link created or removed, as an effect.
struct LinkWrite {
    create: bool,
    link: &'static LinkMeta,
    from: u128,
    to: u128,
}

impl Executor {
    /// Checks the declarations and builds the authorizer. Refuses to start
    /// when an Operation resolves a Link other than the listed one.
    ///
    /// **Build one `Executor` at process start** and share it (the HTTP
    /// server and the worker of the same process take it by reference):
    /// the moment it is built is the start of its process, which orders
    /// binaries as writers of `Tick` schedules. A process started later
    /// (a newer deploy) wins: an older one never rewrites what it wrote.
    /// Building another `Executor` later in the same process would make
    /// that process look newer than it is.
    ///
    /// The HTTP server writes schedules too: [`Executor::create_root`]
    /// schedules the catalog's `Tick`s of each new root, as this process.
    /// A root created before 0.3.0 needs [`Executor::schedule`] once.
    // Refs: D-0067.
    pub fn new(declarations: Declarations, catalog: Catalog) -> Result<Self, StartError> {
        declarations.check_links()?;
        declarations.check_calendars()?;
        let authorizer = Authorizer::new(catalog.clone())?;
        // A clock before 1970 orders this process first: it wins nothing.
        let started = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_micros()).ok())
            .unwrap_or(0);
        Ok(Self {
            declarations,
            catalog,
            authorizer,
            started,
        })
    }

    /// The catalog this executor runs.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Creates a root with its policies, its default roles, and `first`
    /// holding `first_role`, signing in as `first_identity` (a system step),
    /// and each `Tick` handler scheduled from its first firing after now.
    pub async fn create_root(
        &self,
        client: &mut Client,
        root: RootId,
        policies: &str,
        first: Principal,
        first_role: &str,
        first_identity: Identity<'_>,
    ) -> Result<(), StartError> {
        self.authorizer.root_policies(root, policies)?;
        roles::create_root(
            client,
            root,
            policies,
            &self.catalog.roles,
            (first, first_role, first_identity),
            &self.tick_set(),
        )
        .await?;
        Ok(())
    }

    /// Reads Object `id` of type `type_name` as `caller`:
    /// its attributes, if the caller may `<type>.read` it, by the same rules
    /// as a target read in an Operation (roles, grants on its ancestors,
    /// root policies, an agent within its delegation, a Contact on what is
    /// linked to it). In a read-only transaction: nothing is written.
    ///
    /// Refused, missing, of another type or of another root: the same
    /// `NotFound` (design §12: the caller learns nothing it did not know).
    /// A `Caller` signed in to another root is `Denied` first, before any
    /// Object is looked at (it depends on no Object).
    ///
    /// Each attribute comes with the provenance of its last write
    /// ([`Loaded::provenance`], design §4): one an agent wrote, a copy or a
    /// value derived from what others wrote is marked so, and whoever shows
    /// a marked value (or one with no provenance) treats it as untrusted.
    // Refs: plan-leitura L1.
    pub async fn read(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        type_name: &str,
        id: u128,
    ) -> Result<Loaded, ExecError> {
        same_root(root, caller)?;
        let Some(meta) = self.type_meta(type_name) else {
            return Err(ExecError::NotFound);
        };
        // Read-only to the end of the transaction: a bug below cannot write.
        let tx = begin_root_read_only(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        let policies = self.policies(&tx, root).await?;
        let authority = self.authority(&tx, root, caller).await?;
        let Some(row) = self.read_row(&tx, root, id, None).await? else {
            return Err(ExecError::NotFound);
        };
        if row.type_name != meta.name {
            return Err(ExecError::NotFound);
        }
        let holder = authority.holder;
        let only = authority.grants.clone();
        let mut scope = Scope {
            tx: &tx,
            root,
            // As in an Operation: an agent acting for a person is checked
            // as the person, and again, as itself, against every forbid but
            // the owner one.
            caller: authz::Caller {
                principal: if authority.agent.is_some() {
                    holder
                } else {
                    caller.actor.principal
                },
                root,
                roles: authority.roles,
                delegated: authority.delegated,
            },
            agent: authority.agent,
            policies,
            held: BTreeMap::new(),
            cedar_links: BTreeMap::new(),
            entry: authz::Entry::Direct,
        };
        let ancestry = ancestors(&tx, root, id).await?;
        let held = self
            .grants_on(&tx, root, holder, only.as_ref(), &ancestry)
            .await?;
        scope.held.insert(id, held);
        let object = Loaded {
            id,
            attrs: row.attrs,
            provenance: row.provenance,
        };
        let read = format!("{}.read", snake(meta.name));
        if !self
            .allows(&scope, &read, meta, &object, &[], BTreeMap::new())
            .await?
        {
            return Err(ExecError::NotFound);
        }
        drop(scope);
        tx.commit().await?;
        Ok(object)
    }

    /// One page of read model `read_model` as `caller`:
    /// calling needs `<name>.view`; each row needs `<name>.view` and
    /// `<type>.read` on it (Cedar, row by row), so a `view` from a grant
    /// lists the grant's subtree only. Rows go in id order after `after`;
    /// a page stops at `max_page` rows or `max_scan` examined rows, and
    /// `next` is the last row examined when more remain. Read-only.
    ///
    /// With no chance of `view` anywhere (no role, no grant, no root
    /// policy naming it): `Denied`, before any Object and whatever the
    /// filters or `after`. A filter not declared, repeated or malformed:
    /// `BadFilter`.
    ///
    /// A read model `scope: owner(<Link>)` shows a row
    /// to its owner by `<name>.view_own` (its `own_group`) or to a manager
    /// by `<name>.view` (its `group`, by a role or a grant), and never by
    /// `<type>.read`'s permits; any `forbid` on `<type>.read` still hides
    /// the row.
    // Refs: plan-leitura L2; plan-leitura L3.
    pub async fn list(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        read_model: &str,
        filters: &[(String, String)],
        from: ListFrom,
    ) -> Result<Page, ExecError> {
        same_root(root, caller)?;
        // An aggregate is not a list (`Executor::aggregate`): the same
        // answer as a name that is not declared.
        let Some(model) = self
            .declarations
            .read_models
            .iter()
            .find(|m| m.name == read_model && !matches!(m.scope, ReadScope::Aggregate(_)))
        else {
            return Err(ExecError::NotFound);
        };
        let Some(meta) = self.type_meta(model.on) else {
            return Err(ExecError::NotFound);
        };
        let tx = begin_root_read_only(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        let policies = self.policies(&tx, root).await?;
        let authority = self.authority(&tx, root, caller).await?;
        // 1. The view, before any Object (and before reading the filters:
        //    the refusal is the same whatever is asked). An owner read
        //    model: `view_own` or `view`.
        let view_own = match model.scope {
            ReadScope::Owner { view_own, .. } => Some(view_own),
            ReadScope::Read => None,
            ReadScope::Aggregate(_) => return Err(ExecError::NotFound),
        };
        // An agent acting for a role has no person behind it: it owns
        // nothing and manages nothing in an owner read model (R1, R4).
        let role_agent =
            caller.actor.principal.kind == PrincipalKind::Agent && authority.agent.is_none();
        if view_own.is_some() && role_agent {
            return Err(ExecError::Denied);
        }
        let by_view = self
            .callable(
                &tx,
                root,
                &authority,
                &policies,
                caller,
                model.view,
                authz::Entry::Direct,
            )
            .await?;
        let by_own = match view_own {
            Some(action) => {
                self.callable(
                    &tx,
                    root,
                    &authority,
                    &policies,
                    caller,
                    action,
                    authz::Entry::Direct,
                )
                .await?
            }
            None => false,
        };
        if !by_view && !by_own {
            return Err(ExecError::Denied);
        }
        let filters = list_filters(model, meta, filters)?;
        let after = match from {
            ListFrom::Start => None,
            ListFrom::After(id) => Some(id),
            ListFrom::BadCursor => return Err(ExecError::BadCursor),
        };

        // 2. Candidates, by a SQL pre-filter that may only include more
        //    than allowed: a role or a root permit gives the whole type; a
        //    grant, the subtrees of where it was given.
        //    An owner read model: the rows the holder owns (where `view_own`
        //    may hold), or those where `view` may hold.
        let read = format!("{}.read", snake(meta.name));
        let view_paths = self
            .reach(&tx, root, &authority, &policies, model.view)
            .await?;
        let reach = match model.scope {
            ReadScope::Aggregate(_) => return Err(ExecError::NotFound),
            ReadScope::Read => ListReach::Read {
                view: view_paths,
                read: self.reach(&tx, root, &authority, &policies, &read).await?,
            },
            ReadScope::Owner { link, view_own, .. } => ListReach::Owner {
                link,
                holder: authority.holder.id,
                own: match by_own {
                    true => Some(
                        self.reach(&tx, root, &authority, &policies, view_own)
                            .await?,
                    ),
                    false => None,
                },
                view: match by_view {
                    true => Some(view_paths),
                    false => None,
                },
            },
        };
        let candidates = list_candidates(&tx, root, meta, model, after, &reach).await?;
        let more = candidates.len() > model.max_scan as usize;
        let examined = &candidates[..candidates.len().min(model.max_scan as usize)];

        // 3. Each row, as an Operation's target would be authorized: grants
        //    on its ancestors (from its path), then Cedar.
        let holder = authority.holder;
        let only = authority.grants.clone();
        let mut scope = Scope {
            tx: &tx,
            root,
            caller: authz::Caller {
                principal: if authority.agent.is_some() {
                    holder
                } else {
                    caller.actor.principal
                },
                root,
                roles: authority.roles,
                delegated: authority.delegated,
            },
            agent: authority.agent,
            policies,
            held: BTreeMap::new(),
            cedar_links: BTreeMap::new(),
            entry: authz::Entry::Direct,
        };
        let everyone: Vec<u128> = examined
            .iter()
            .flat_map(|c| c.chain.iter().copied())
            .collect::<BTreeSet<u128>>()
            .into_iter()
            .collect();
        let all_held = self
            .grants_on(&tx, root, holder, only.as_ref(), &everyone)
            .await?;
        for candidate in examined {
            let held = all_held
                .iter()
                .filter(|h| candidate.chain.contains(&h.at))
                .copied()
                .collect();
            scope.held.insert(candidate.id, held);
        }
        // A full page looks on for one more visible row: `next` tells that
        // more may be seen, never that hidden rows follow (only that some
        // rows were not examined, when the scan ceiling stopped it).
        // The `cedar_attr` Links of every examined row, in one query.
        let cedar_names: Vec<&str> = self
            .catalog
            .links
            .iter()
            .filter(|l| l.from == meta.name && l.cedar_attr.is_some())
            .map(|l| l.name)
            .collect();
        let examined_ids: Vec<String> = examined.iter().map(|c| uuid_text(c.id)).collect();
        for candidate in examined {
            scope.cedar_links.insert(candidate.id, Vec::new());
        }
        if !cedar_names.is_empty() {
            let links = tx
                .query(
                    "SELECT from_id::text, type, to_id::text FROM aprumo.links
                     WHERE root = $1::text::uuid AND from_id = ANY($2::text[]::uuid[])
                       AND type = ANY($3::text[])",
                    &[&uuid_text(root.raw()), &examined_ids, &cedar_names],
                )
                .await?;
            for row in &links {
                let from: String = row.try_get(0)?;
                let name: String = row.try_get(1)?;
                let to: String = row.try_get(2)?;
                let (Some(from), Some(to)) = (parse_uuid(&from), parse_uuid(&to)) else {
                    continue;
                };
                if let Some(read_ahead) = scope.cedar_links.get_mut(&from) {
                    read_ahead.push((name, to));
                }
            }
        }
        let mut rows = Vec::new();
        let mut boundary = None;
        let mut overflow = false;
        for candidate in examined {
            let attrs = decode_attrs(meta, &candidate.attrs);
            let provenance = decode_provenance(candidate.id, candidate.attr_meta.as_ref(), &attrs)?;
            let object = Loaded {
                id: candidate.id,
                attrs,
                provenance,
            };
            let shown = match view_own {
                None => {
                    self.allows(&scope, model.view, meta, &object, &[], BTreeMap::new())
                        .await?
                        && self
                            .allows(&scope, &read, meta, &object, &[], BTreeMap::new())
                            .await?
                }
                Some(own) => {
                    let seen = self
                        .allows(&scope, own, meta, &object, &[], BTreeMap::new())
                        .await?
                        || self
                            .allows(&scope, model.view, meta, &object, &[], BTreeMap::new())
                            .await?;
                    // A type without `read` has no such action, and no
                    // forbid names it (the scope replaces it, L3).
                    let read_forbids = aprumo::decl::has_permission(meta.permissions, "read")
                        && self.forbids(&scope, &read, meta, &object).await?;
                    seen && !read_forbids
                }
            };
            // The filters after the decision (never in the SQL): what was
            // examined does not depend on them, so a page with `next` says
            // nothing about the values of hidden rows.
            if !shown || !matches_filters(&candidate.attrs, &filters) {
                continue;
            }
            if rows.len() == model.max_page as usize {
                overflow = true;
                break;
            }
            // Only the read model's `fields` leave the executor: in
            // `scope: owner` the row shows without `read`.
            let mut object = object;
            object
                .attrs
                .retain(|name, _| model.fields.contains(&name.as_str()));
            rows.push(object);
            if rows.len() == model.max_page as usize {
                boundary = Some(candidate.id);
            }
        }
        let next = match (overflow, more) {
            (true, _) => boundary,
            (false, true) => examined.last().map(|c| c.id),
            (false, false) => None,
        };
        drop(scope);
        tx.commit().await?;
        Ok(Page { rows, next })
    }

    /// Where `action` may hold for the caller: everywhere (`None`: a role
    /// with its group, or a root policy naming it), or under the Objects
    /// where a grant of its group was given to whom the caller acts for
    /// (their paths).
    async fn reach(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        authority: &Authority,
        policies: &RootPolicies,
        action: &str,
    ) -> Result<Option<Vec<String>>, ExecError> {
        let Some(group) = self.catalog.group_of(action) else {
            return Ok(Some(Vec::new()));
        };
        let by_role = authority
            .roles
            .iter()
            .any(|r| self.catalog.groups_of_role(r).contains(&group));
        if by_role || policies.may_permit(action) {
            return Ok(None);
        }
        let grant_links: Vec<&str> = self
            .declarations
            .links
            .iter()
            .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&group))
            .map(|l| l.name)
            .collect();
        let rows = tx
            .query(
                "SELECT DISTINCT o.path::text FROM aprumo.links l
                 JOIN aprumo.objects o ON o.root = l.root AND o.id = l.from_id
                 WHERE l.root = $1::text::uuid AND l.to_id = $2::text::uuid
                   AND l.type = ANY($3::text[])",
                &[
                    &uuid_text(root.raw()),
                    &uuid_text(authority.holder.id),
                    &grant_links,
                ],
            )
            .await?;
        let mut paths = Vec::with_capacity(rows.len());
        for row in &rows {
            paths.push(row.try_get::<_, String>(0)?);
        }
        Ok(Some(paths))
    }

    /// The principal `identity` signs in as, in `root` (none: not
    /// authenticated). Read on every request: removing an identity takes
    /// effect on the next one.
    pub async fn principal_for(
        &self,
        client: &mut Client,
        root: RootId,
        identity: Identity<'_>,
    ) -> Result<Option<Principal>, ExecError> {
        let tx = begin_root(client, root).await?;
        let principal = roles::identity(&tx, root, identity).await?;
        tx.commit().await?;
        Ok(principal)
    }

    /// `identity.add`: links `identity` to a principal, new or existing,
    /// of a kind that signs in (never the system). Sensitive: a person in
    /// the `role_admin` group, stepped up. An identity linked already (to
    /// anyone) is a conflict; an existing principal that is not there (or
    /// any other Object) is `NotFound`. Returns the Event and the principal.
    pub async fn add_identity(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        identity: Identity<'_>,
        of: IdentityOf,
    ) -> Result<(u64, Principal), ExecError> {
        same_root(root, caller)?;
        let kind = match of {
            IdentityOf::New(kind) => kind,
            IdentityOf::Existing(principal) => principal.kind,
        };
        if !SIGN_IN_KINDS.contains(&kind) {
            return Err(ExecError::Denied);
        }
        let tx = self.structural(client, root, caller).await?;
        // People whose delegation to the agent stops (design §12.1).
        let mut others: Vec<Principal> = Vec::new();
        let principal = match of {
            IdentityOf::New(kind) => {
                let principal = Principal {
                    kind,
                    id: new_id()?,
                };
                roles::ensure_principal(&tx, root, principal).await?;
                principal
            }
            IdentityOf::Existing(principal) => {
                if !roles::principal_exists(&tx, root, principal).await? {
                    return Err(ExecError::NotFound);
                }
                // An identity lets its holder act as the principal (design
                // §12.1): for oneself, always; for someone else, only to
                // recover one left with no identity, and without escalating.
                let other = principal != caller.actor.principal;
                others = self
                    .agent_identity_change(&tx, root, caller, principal)
                    .await?;
                if other && roles::has_identity(&tx, root, principal).await? {
                    return Err(ExecError::Denied);
                }
                if other
                    && !self
                        .holds_all_of(&tx, root, caller.actor.principal, principal)
                        .await?
                {
                    return Err(ExecError::Denied);
                }
                principal
            }
        };
        let fields = BTreeMap::from([("iss".to_string(), identity.iss.as_bytes().to_vec())]);
        let seq = chain::append(
            &tx,
            root,
            roles::structural_draft("identity.add", caller.actor, None, fields),
        )
        .await?
        .header
        .seq;
        if !roles::add_identity(&tx, root, caller.actor, seq, identity, principal).await? {
            return Err(ExecError::Conflict);
        }
        for person in others {
            roles::remove_delegation(&tx, root, caller.actor, seq, person, principal).await?;
        }
        tx.commit().await?;
        Ok((seq, principal))
    }

    /// `identity.remove`: unlinks `identity`. Sensitive, like
    /// [`Executor::add_identity`]. The root never stays without a person in
    /// `role_admin` who can sign in.
    pub async fn remove_identity(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        identity: Identity<'_>,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        let tx = self.structural(client, root, caller).await?;
        // Removing someone else's identity does not escalate (design §12.1).
        let Some(owner) = roles::identity(&tx, root, identity).await? else {
            return Err(ExecError::NotFound);
        };
        if owner != caller.actor.principal
            && !self
                .holds_all_of(&tx, root, caller.actor.principal, owner)
                .await?
        {
            return Err(ExecError::Denied);
        }
        let others = self.agent_identity_change(&tx, root, caller, owner).await?;
        let fields = BTreeMap::from([("iss".to_string(), identity.iss.as_bytes().to_vec())]);
        let seq = chain::append(
            &tx,
            root,
            roles::structural_draft("identity.remove", caller.actor, None, fields),
        )
        .await?
        .header
        .seq;
        if roles::remove_identity(&tx, root, caller.actor, seq, identity)
            .await?
            .is_none()
        {
            return Err(ExecError::NotFound);
        }
        if roles::holders(&tx, root, &self.admin_roles()).await? == 0 {
            return Err(ExecError::Conflict);
        }
        for person in others {
            roles::remove_delegation(&tx, root, caller.actor, seq, person, owner).await?;
        }
        tx.commit().await?;
        Ok(seq)
    }

    /// Delegates `groups` to `agent` until `until`: the person calling (a
    /// stepped-up person, acting for itself) must hold each group, by a role
    /// or by some grant ("do not escalate"). Replaces an earlier delegation
    /// to the same agent.
    pub async fn delegate(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        agent: Principal,
        groups: &[&str],
        until: SystemTime,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        let person = caller.actor.principal;
        if person.kind != PrincipalKind::Person
            || caller.actor.on_behalf_of.is_some()
            || agent.kind != PrincipalKind::Agent
            || groups.is_empty()
            || until <= SystemTime::now()
            || until > SystemTime::now() + MAX_DELEGATION
        {
            return Err(ExecError::Denied);
        }
        if !recent(caller.step_up_at) {
            return Err(ExecError::StepUpRequired);
        }
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, true).await?;
        let held = self.groups_held(&tx, root, person).await?;
        if !groups.iter().all(|g| held.contains(*g)) {
            return Err(ExecError::Denied);
        }
        // The agent signs in already: delegating never creates it.
        if !roles::principal_exists(&tx, root, agent).await? {
            return Err(ExecError::NotFound);
        }
        let fields = BTreeMap::from([("groups".to_string(), groups.join(",").into_bytes())]);
        let seq = chain::append(
            &tx,
            root,
            roles::structural_draft("delegation.give", caller.actor, None, fields),
        )
        .await?
        .header
        .seq;
        let delegation = roles::Delegation {
            groups: groups.iter().map(|g| (*g).to_owned()).collect(),
            until,
        };
        roles::set_delegation(&tx, root, caller.actor, seq, person, agent, &delegation).await?;
        tx.commit().await?;
        Ok(seq)
    }

    /// Takes back what the calling person delegated to `agent`.
    pub async fn revoke_delegation(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        agent: Principal,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        let person = caller.actor.principal;
        if person.kind != PrincipalKind::Person || caller.actor.on_behalf_of.is_some() {
            return Err(ExecError::Denied);
        }
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, true).await?;
        let seq = chain::append(
            &tx,
            root,
            roles::structural_draft("delegation.take", caller.actor, None, BTreeMap::new()),
        )
        .await?
        .header
        .seq;
        if !roles::remove_delegation(&tx, root, caller.actor, seq, person, agent).await? {
            return Err(ExecError::NotFound);
        }
        tx.commit().await?;
        Ok(seq)
    }

    /// `grant.renounce`: removes grant Link `link` that points to the
    /// caller, with no group of the app needed. Humans only (a Person or a
    /// Contact, acting for itself). A grant of someone else, or none, is
    /// the same `NotFound`. Does not cascade.
    pub async fn renounce_grant(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        link: u128,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        let me = caller.actor.principal;
        let human = matches!(me.kind, PrincipalKind::Person | PrincipalKind::Contact);
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        // Who calls is authenticated first: an agent with no valid
        // delegation is not authenticated (design §12.1), before the
        // refusal of agents.
        self.authority(&tx, root, caller).await?;
        if !human || caller.actor.on_behalf_of.is_some() {
            return Err(ExecError::Denied);
        }
        let root_text = uuid_text(root.raw());
        let found = tx
            .query_opt(
                "SELECT l.type, l.from_id::text FROM aprumo.links l
                 JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
                 WHERE l.root = $1::text::uuid AND l.id = $2::text::uuid AND l.to_id = $3::text::uuid
                   AND p.type = $4 AND p.attrs ->> 'kind' = $5",
                &[
                    &root_text,
                    &uuid_text(link),
                    &uuid_text(me.id),
                    &roles::PRINCIPAL_TYPE,
                    &me.kind.as_str(),
                ],
            )
            .await?
            .ok_or(ExecError::NotFound)?;
        let link_type: String = found.try_get(0)?;
        let from: String = found.try_get(1)?;
        let grant = self
            .declarations
            .links
            .iter()
            .find(|l| l.name == link_type && l.kind == LinkKind::Grant)
            .ok_or(ExecError::NotFound)?;
        let from = parse_uuid(&from).ok_or(ExecError::NotFound)?;
        // A grant changes only under a write lock on its Object.
        self.read_row(&tx, root, from, Some(Strength::Update))
            .await?
            .ok_or(ExecError::NotFound)?;
        let removed = tx
            .execute(
                "DELETE FROM aprumo.links WHERE root = $1::text::uuid AND id = $2::text::uuid",
                &[&root_text, &uuid_text(link)],
            )
            .await?;
        if removed == 0 {
            return Err(ExecError::NotFound);
        }
        let authors = BTreeSet::from([me]);
        let field = |value: Vec<u8>| DraftField {
            value,
            authors: authors.clone(),
        };
        let origin = roles::origin_of(caller.actor);
        let renounce = chain::append(
            &tx,
            root,
            Draft {
                kind: "grant.renounce".to_owned(),
                actor: caller.actor,
                origin,
                cause: None,
                fields: BTreeMap::from([("link".to_owned(), field(uuid_text(link).into_bytes()))]),
            },
        )
        .await?;
        let fields = BTreeMap::from([
            ("from".to_owned(), field(uuid_text(from).into_bytes())),
            ("to".to_owned(), field(uuid_text(me.id).into_bytes())),
        ]);
        chain::append(
            &tx,
            root,
            Draft {
                kind: format!("{}.removed", grant.name),
                actor: caller.actor,
                origin,
                cause: Some(renounce.header.seq),
                fields,
            },
        )
        .await?;
        tx.commit().await?;
        Ok(renounce.header.seq)
    }

    /// Opens a structural step: a person acting for itself, in the
    /// `role_admin` group, stepped up; the membership lock taken exclusive.
    async fn structural<'c>(
        &self,
        client: &'c mut Client,
        root: RootId,
        caller: Caller,
    ) -> Result<Transaction<'c>, ExecError> {
        self.admin_gate(client, root, caller, true).await
    }

    /// Opens what only an admin reads (the `dead` rows): the gate of a
    /// structural step, with the membership lock taken shared, as an
    /// Operation takes it (reading never holds up the root).
    async fn admin_read<'c>(
        &self,
        client: &'c mut Client,
        root: RootId,
        caller: Caller,
    ) -> Result<Transaction<'c>, ExecError> {
        self.admin_gate(client, root, caller, false).await
    }

    /// A person acting for itself, in the `role_admin` group, stepped up,
    /// in a transaction of `root` holding the membership lock (exclusive
    /// or shared).
    async fn admin_gate<'c>(
        &self,
        client: &'c mut Client,
        root: RootId,
        caller: Caller,
        exclusive: bool,
    ) -> Result<Transaction<'c>, ExecError> {
        if caller.actor.principal.kind != PrincipalKind::Person
            || caller.actor.on_behalf_of.is_some()
        {
            return Err(ExecError::Denied);
        }
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, exclusive).await?;
        let roles = roles::load(&tx, root, caller.actor.principal).await?;
        let role_admin = self.declarations.role_admin;
        let is_admin = roles
            .iter()
            .any(|r| self.catalog.groups_of_role(r).contains(&role_admin));
        if !is_admin {
            return Err(ExecError::Denied);
        }
        if !recent(caller.step_up_at) {
            return Err(ExecError::StepUpRequired);
        }
        Ok(tx)
    }

    /// Roles that include the `role_admin` group.
    fn admin_roles(&self) -> Vec<&'static str> {
        let role_admin = self.declarations.role_admin;
        self.catalog
            .roles
            .iter()
            .filter(|r| r.groups.contains(&role_admin))
            .map(|r| r.name)
            .collect()
    }

    /// An identity change on an Agent (design §12.1): an agent someone
    /// delegated to changes identity only by one of those people (who keeps
    /// its delegation); the others' delegations are returned, to be removed
    /// (they delegate again). An agent with no delegation follows the
    /// general rule. Anyone else: refused.
    async fn agent_identity_change(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        caller: Caller,
        target: Principal,
    ) -> Result<Vec<Principal>, ExecError> {
        if target.kind != PrincipalKind::Agent {
            return Ok(Vec::new());
        }
        let delegators = roles::delegators_of(tx, root, target).await?;
        if delegators.is_empty() {
            return Ok(Vec::new());
        }
        if !delegators.contains(&caller.actor.principal) {
            return Err(ExecError::Denied);
        }
        Ok(delegators
            .into_iter()
            .filter(|d| *d != caller.actor.principal)
            .collect())
    }

    /// "Do not escalate" between two principals: `giver` holds every group
    /// `other` holds (by roles and grants).
    async fn holds_all_of(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        giver: Principal,
        other: Principal,
    ) -> Result<bool, ExecError> {
        let held = self.groups_held(tx, root, giver).await?;
        let theirs = self.groups_held(tx, root, other).await?;
        Ok(theirs.is_subset(&held))
    }

    /// Every group `principal` holds somewhere: by its roles, or by a grant
    /// anywhere in the root.
    async fn groups_held(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        principal: Principal,
    ) -> Result<BTreeSet<&'static str>, ExecError> {
        let mut held: BTreeSet<&'static str> = roles::load(tx, root, principal)
            .await?
            .iter()
            .flat_map(|r| self.catalog.groups_of_role(r))
            .collect();
        let rows = tx
            .query(
                "SELECT DISTINCT l.type FROM aprumo.links l
                 JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
                 WHERE l.root = $1::text::uuid AND l.to_id = $2::text::uuid
                   AND p.type = $3 AND p.attrs ->> 'kind' = $4",
                &[
                    &uuid_text(root.raw()),
                    &uuid_text(principal.id),
                    &roles::PRINCIPAL_TYPE,
                    &principal.kind.as_str(),
                ],
            )
            .await?;
        for row in &rows {
            let name: String = row.try_get(0)?;
            for link in self
                .declarations
                .links
                .iter()
                .filter(|l| l.name == name && l.kind == LinkKind::Grant)
            {
                held.extend(link.grants.iter().copied());
            }
        }
        Ok(held)
    }

    /// Runs Operation `O` in `root` for `caller`, on `this` (an existing
    /// Object; `None` when `O` creates).
    pub async fn execute<O: Operation>(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        this: Option<u128>,
        input: &O::Input,
    ) -> Result<Outcome, ExecError> {
        same_root(root, caller)?;
        let values = input.values()?;
        self.run(client, root, caller, this, &O::RUN, values, None)
            .await
    }

    /// Like [`Executor::execute`], at most once per `once.key` (for the
    /// same actor and Operation): a repeated call with the same body gets
    /// the first answer, without running again.
    pub async fn execute_once<O: Operation>(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        this: Option<u128>,
        input: &O::Input,
        once: Once<'_>,
    ) -> Result<Outcome, ExecError> {
        same_root(root, caller)?;
        if once.key.starts_with(RESERVED_KEY_PREFIX) {
            return Err(ExecError::BadIdempotencyKey);
        }
        let values = input.values()?;
        self.run(client, root, caller, this, &O::RUN, values, Some(once))
            .await
    }

    /// Runs a call whose input a transport already decoded and checked
    /// (e.g. with `aprumo::wire::decode_input`).
    pub async fn execute_call(
        &self,
        client: &mut Client,
        call: Call<'_>,
    ) -> Result<Outcome, ExecError> {
        same_root(call.root, call.caller)?;
        if call
            .once
            .is_some_and(|once| once.key.starts_with(RESERVED_KEY_PREFIX))
        {
            return Err(ExecError::BadIdempotencyKey);
        }
        self.run(
            client,
            call.root,
            call.caller,
            call.this,
            call.run,
            call.input,
            call.once,
        )
        .await
    }

    // The 9 steps read top to bottom; the call's parts stay separate
    // arguments rather than a struct used only here.
    #[allow(clippy::too_many_arguments)]
    async fn run(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        this: Option<u128>,
        run: &'static Runnable,
        input: InputValues,
        once: Option<Once<'_>>,
    ) -> Result<Outcome, ExecError> {
        // 1. Open the root's transaction; the membership lock comes first
        //    (exclusive when this Operation gives or takes a membership).
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, gives_membership(run)).await?;
        let authority = self.authority(&tx, root, caller).await?;
        let outcome = self
            .run_in(&tx, root, caller, authority, None, this, run, input, once)
            .await?;
        tx.commit().await?;
        Ok(outcome)
    }

    /// Steps 1 (after the lock) to 9 of [`Executor::run`], in a transaction
    /// already bound to `root` whose first command took the membership lock
    /// (see [`gives_membership`]), with `authority` already established.
    /// Commits nothing: the caller does. `handler` is set when a handler
    /// asked for the Operation (the worker): its depth and Event.
    #[allow(clippy::too_many_arguments)]
    async fn run_in(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        caller: Caller,
        authority: Authority,
        handler: Option<HandlerOrigin>,
        this: Option<u128>,
        run: &'static Runnable,
        input: InputValues,
        once: Option<Once<'_>>,
    ) -> Result<Outcome, ExecError> {
        let principal = caller.actor.principal;
        let self_type = run.self_type;
        // How the call came: a handler run, or a direct call (`execute`).
        let entry = match handler {
            Some(_) => authz::Entry::Handler,
            None => authz::Entry::Direct,
        };
        let policies = self.policies(tx, root).await?;
        if let Some(once) = once
            && let Some(done) = claim(tx, root, caller.actor, run.meta.name, this, once).await?
        {
            return Ok(done);
        }
        // Whose authority the new outbox rows snapshot (plan 0.3, RV-26).
        let snapshot_of = authority.clone();
        let only = authority.grants.clone();

        // 2. Authorize the Operation on an existing `self` as it is now, with
        //    the roles read from member_of and the grants on its ancestors.
        //    Step 5 repeats it on the locked `self`. A refusal that depends on
        //    no Object (outside `callers`, the group held nowhere) is
        //    `Denied`; on `self` it is `NotFound`, like a missing `self`. A
        //    new Object is authorized in step 5, once its parent is known
        //    (grants come from there).
        let holder = authority.holder;
        if !self
            .callable(
                tx,
                root,
                &authority,
                &policies,
                caller,
                run.meta.name,
                entry,
            )
            .await?
        {
            return Err(ExecError::Denied);
        }
        let mut scope = Scope {
            tx,
            root,
            // The principal of the policies is whom the caller acts for: an
            // agent acting for a person is checked as the person, and again,
            // as itself, against every forbid but the owner one.
            caller: authz::Caller {
                principal: if authority.agent.is_some() {
                    holder
                } else {
                    principal
                },
                root,
                roles: authority.roles,
                delegated: authority.delegated,
            },
            agent: authority.agent,
            policies,
            held: BTreeMap::new(),
            cedar_links: BTreeMap::new(),
            entry,
        };
        let draft_self = match (run.creates, this) {
            (true, None) => Loaded::new(new_id()?, initial_attrs(self_type, &input)?),
            (false, Some(id)) => {
                let row = self
                    .read_row(tx, root, id, None)
                    .await?
                    .ok_or(ExecError::NotFound)?;
                if row.type_name != self_type.name {
                    return Err(ExecError::NotFound);
                }
                Loaded {
                    id,
                    attrs: row.attrs,
                    provenance: row.provenance,
                }
            }
            _ => return Err(ExecError::NotFound),
        };
        let context = cedar_context(&self.catalog, run.meta.name, &input);
        if !run.creates {
            let ancestry = ancestors(tx, root, draft_self.id).await?;
            let held = self
                .grants_on(tx, root, holder, only.as_ref(), &ancestry)
                .await?;
            scope.held.insert(draft_self.id, held);
            if !self
                .allows(
                    &scope,
                    run.meta.name,
                    self_type,
                    &draft_self,
                    &[],
                    context.clone(),
                )
                .await?
            {
                return Err(ExecError::NotFound);
            }
        }

        // 3. Resolve the uses paths: the Objects each reaches, and the
        //    Objects it goes through (whose Links or children it follows).
        let mut resolved: Vec<Resolved> = Vec::with_capacity(run.targets.len());
        for target in run.targets {
            resolved
                .push(resolve(tx, root, target, &draft_self, run.creates, holder, &input).await?);
        }

        // 4. Lock everything, in canonical order: what the paths go through
        //    in share mode (a Link or child changes only under a write lock
        //    on its Object), then resolve again; a path that changed in
        //    between is the generic conflict.
        let mut requests = Vec::new();
        if !run.creates {
            requests.push((draft_self.id, Strength::Update));
        }
        for (target, found) in run.targets.iter().zip(&resolved) {
            let strength = target_strength(target.modes);
            requests.extend(found.ids.iter().map(|id| (*id, strength)));
            requests.extend(found.through.iter().map(|id| (*id, Strength::Share)));
        }
        // The ancestors of every Object authorized here: their grants count,
        // and a grant changes only under a write lock on its Object (parents
        // never change, so the chains are stable).
        let mut chains: BTreeMap<u128, Vec<u128>> = BTreeMap::new();
        let authorized: BTreeSet<u128> = requests.iter().map(|(id, _)| *id).collect();
        // One query for every chain (a transaction stays short with many
        // targets).
        chains.extend(ancestors_of(tx, root, &authorized).await?);
        for chain in chains.values() {
            requests.extend(chain.iter().skip(1).map(|a| (*a, Strength::Share)));
        }
        let order = lock_order(&requests);
        if order.len() > MAX_READS {
            return Err(ExecError::TooManyReads);
        }
        let mut rows: BTreeMap<u128, Row> = BTreeMap::new();
        for (id, strength) in order {
            let row = self
                .read_row(tx, root, id, Some(strength))
                .await?
                .ok_or(ExecError::Conflict)?;
            rows.insert(id, row);
        }
        for (target, found) in run.targets.iter().zip(&resolved) {
            let again = resolve(tx, root, target, &draft_self, run.creates, holder, &input).await?;
            if again != *found {
                return Err(ExecError::Conflict);
            }
        }
        // One query for the grants on every Object of every chain.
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
        let through: BTreeSet<u128> = resolved
            .iter()
            .flat_map(|r| r.through.iter().copied())
            .collect();
        let target_ids: Vec<Vec<u128>> = resolved.into_iter().map(|r| r.ids).collect();
        let mut targets: Vec<Vec<Loaded>> = Vec::with_capacity(run.targets.len());
        for (target, ids) in run.targets.iter().zip(&target_ids) {
            let mut loaded = Vec::with_capacity(ids.len());
            for id in ids {
                let row = rows.get(id).ok_or(ExecError::Conflict)?;
                if target.type_name.is_some_and(|t| t != row.type_name) {
                    return Err(ExecError::Conflict);
                }
                loaded.push(Loaded {
                    id: *id,
                    attrs: row.attrs.clone(),
                    provenance: row.provenance.clone(),
                });
            }
            targets.push(loaded);
        }
        let this_loaded = match rows.get(&draft_self.id) {
            Some(row) => Loaded {
                id: draft_self.id,
                attrs: row.attrs.clone(),
                provenance: row.provenance.clone(),
            },
            None => draft_self,
        };

        // 5. Authorize the Operation on the locked `self` or, creating, on the
        //    new Object under its parent (no deeper than MAX_DEPTH), then each
        //    mode of each target. A target that fails is the generic conflict.
        let parent = self.parent_of_new(run, &targets, &rows)?;
        if run.creates {
            let mut chain = vec![this_loaded.id];
            if let Some(parent) = parent {
                chain.extend(chains.get(&parent).ok_or(ExecError::Conflict)?);
            }
            let held = self
                .grants_on(tx, root, holder, only.as_ref(), &chain)
                .await?;
            scope.held.insert(this_loaded.id, held);
            // Under a parent, a refusal must not tell the parent exists: it
            // is the generic conflict, like a missing parent. The depth is
            // told only to whoever may create there.
            if !self
                .allows(
                    &scope,
                    run.meta.name,
                    self_type,
                    &this_loaded,
                    &[],
                    context.clone(),
                )
                .await?
            {
                return Err(if parent.is_some() {
                    ExecError::Conflict
                } else {
                    ExecError::Denied
                });
            }
            if chain.len() > MAX_DEPTH {
                return Err(ExecError::TooDeep);
            }
        }
        if !run.creates
            && !self
                .allows(&scope, run.meta.name, self_type, &this_loaded, &[], context)
                .await?
        {
            return Err(ExecError::NotFound);
        }
        // A path reads what it goes through (its Links, children or
        // parent): `read` on each Object it passes, other than `self` (design
        // §12). Refused looks like missing: the generic conflict.
        for id in through.iter().filter(|id| **id != this_loaded.id) {
            let row = rows.get(id).ok_or(ExecError::Conflict)?;
            let Some(meta) = self.type_meta(&row.type_name) else {
                return Err(ExecError::Conflict);
            };
            let object = Loaded {
                id: *id,
                attrs: row.attrs.clone(),
                provenance: row.provenance.clone(),
            };
            let read = format!("{}.read", snake(&row.type_name));
            if !self
                .allows(&scope, &read, meta, &object, &[], BTreeMap::new())
                .await?
            {
                return Err(ExecError::Conflict);
            }
        }
        for (target, objects) in run.targets.iter().zip(&targets) {
            for object in objects {
                let row = rows.get(&object.id).ok_or(ExecError::Conflict)?;
                if !self
                    .modes_allowed(&scope, target, row, object, &this_loaded, self_type)
                    .await?
                {
                    return Err(ExecError::Conflict);
                }
            }
        }
        if self.is_sensitive(run.meta.name) && !recent(caller.step_up_at) {
            return Err(ExecError::StepUpRequired);
        }

        // 6. Run check. 7. Run apply, then each Operation written through.
        //    Both are pure and synchronous (no await while they run).
        //    They are handed only what the declaration lets them read
        //    (0.3 R5 review): an Operation written by hand gets no more.
        let shown_this = Loaded::new(this_loaded.id, BTreeMap::new());
        let shown_targets = self.handed(run, &targets, &rows);
        let effects = check_and_apply(run, &shown_this, &input, &shown_targets, &rows)?;
        // Every effect must be one the declarations allow, whatever the
        // code that recorded it: an action, Operation or Link mode declared
        // on the target it hits, or a declared attribute of the `self` it
        // sets.
        for (owner, effect) in &effects {
            if !declared(run, &targets, this_loaded.id, &effects, *owner, effect) {
                return Err(ExecError::UndeclaredEffect);
            }
        }

        // 8. Apply the effects to the locked state; check the write ceiling,
        //    invariants, uniqueness and, for a new Object, `<type>.create`
        //    on it as it will be stored.
        let created = run.creates.then_some(this_loaded.id);
        // Who wrote what (design §4): the input is the caller's (for a
        // handler's `op!`, the acting principal's and the authors of what
        // the `do` read); a derived value is never cleaner than the input
        // together with everything this Operation read.
        let input_authors = match &handler {
            Some(origin) => origin.input_authors.clone(),
            None => Authors::one(caller.actor.principal),
        };
        // Every attribute `check` and `apply` were handed counts: those of
        // the targets read, and the one a `reveals` answers from.
        let mut derived = input_authors.clone();
        for object in shown_targets.iter().flatten() {
            for name in object.attrs.keys() {
                derived.extend(&object.authors_of(name));
            }
        }
        // Each claim was held to the value it names in `check_and_apply`:
        // a read value has the authors this Operation loaded for it.
        let authors_from = |source: &Source| match source.claim() {
            Claim::Input { .. } => input_authors.clone(),
            Claim::Read { object, attr } => readable(run, &shown_targets)
                .find(|loaded| loaded.id == object)
                .map_or_else(|| derived.clone(), |loaded| loaded.authors_of(attr)),
            _ => derived.clone(),
        };
        // The new authors of each attribute written, by Object.
        let mut written_by: BTreeMap<u128, BTreeMap<&'static str, Authors>> = BTreeMap::new();
        if let Some(id) = created {
            let given = self_type.attrs.iter().map(|attr| {
                // An attribute from the input is the caller's; an `init`,
                // a literal of the app, is derived.
                let authors = match input.get(attr.name) {
                    Some(InputValue::Absent) | None => derived.clone(),
                    Some(_) => input_authors.clone(),
                };
                (attr.name, authors)
            });
            written_by.insert(id, given.collect());
        }
        let mut state: BTreeMap<u128, (String, BTreeMap<String, Value>)> = rows
            .iter()
            .map(|(id, row)| (*id, (row.type_name.clone(), row.attrs.clone())))
            .collect();
        if let Some(id) = created {
            state.insert(id, (self_type.name.to_owned(), this_loaded.attrs.clone()));
        }
        // What each written Object went through, for its Event's kind, and
        // which of its attributes changed, for its Event's fields.
        let mut changed: BTreeMap<u128, BTreeSet<&'static str>> = BTreeMap::new();
        let mut changed_attrs: BTreeMap<u128, BTreeSet<&'static str>> = BTreeMap::new();
        let mut access_writes: BTreeSet<&'static str> = BTreeSet::new();
        // Which `access` attributes each written Object may have set: the
        // `writes_access` of the Operations that ran on it (this one on
        // `self`, each nested one on its Object). Any other `access` write is
        // refused, for every actor (plan 0.4, RV4-1): a hand-written
        // `Runnable` cannot skip what `define_operation!` checks. A chave é
        // o Object: uma aninhada sobre o mesmo Object da de fora cobriria
        // escritas dela; só um `Runnable` à mão chega a isso (D-0240).
        let mut may_set_access: BTreeMap<u128, BTreeSet<&'static str>> = BTreeMap::new();
        may_set_access
            .entry(this_loaded.id)
            .or_default()
            .extend(run.meta.writes_access.iter().copied());
        for (_, effect) in &effects {
            if let Effect::Nested {
                object,
                run: nested,
                ..
            } = effect
            {
                // A aninhada vale pelo que ela declara **e** pelo que o
                // catálogo declara para o mesmo nome: um `Runnable` aninhado
                // à mão não declara por si o que o catálogo não declara.
                let listed = self
                    .declarations
                    .operations
                    .iter()
                    .find(|m| m.name == nested.meta.name)
                    .map_or(&[][..], |m| m.writes_access);
                may_set_access.entry(*object).or_default().extend(
                    nested
                        .meta
                        .writes_access
                        .iter()
                        .copied()
                        .filter(|attr| listed.contains(attr)),
                );
            }
        }
        let mut links: Vec<LinkWrite> = Vec::new();
        for (owner, effect) in &effects {
            match effect {
                Effect::Action {
                    object,
                    action,
                    delta,
                    source,
                } => {
                    let (type_name, attrs) = state.get_mut(object).ok_or(ExecError::Conflict)?;
                    let meta = self.type_meta(type_name).ok_or(ExecError::Conflict)?;
                    let action_meta = meta
                        .actions
                        .iter()
                        .find(|a| a.name == *action)
                        .ok_or(ExecError::Conflict)?;
                    let current = attrs
                        .get(action_meta.attr)
                        .cloned()
                        .ok_or(ExecError::Conflict)?;
                    let next = apply_delta(current, *delta, action_meta.direction)
                        .map_err(|_| ExecError::Conflict)?;
                    attrs.insert(action_meta.attr.to_owned(), next);
                    // The new value is the old one moved by the delta: the
                    // authors of both.
                    let mut authors = written_by
                        .get(object)
                        .and_then(|w| w.get(action_meta.attr))
                        .cloned()
                        .or_else(|| {
                            rows.get(object)
                                .map(|row| authors_kept(&row.provenance, action_meta.attr))
                        })
                        .unwrap_or(Authors::Many);
                    authors.extend(&authors_from(source));
                    written_by
                        .entry(*object)
                        .or_default()
                        .insert(action_meta.attr, authors);
                    changed.entry(*object).or_default().insert(action);
                    changed_attrs
                        .entry(*object)
                        .or_default()
                        .insert(action_meta.attr);
                }
                Effect::Set {
                    attr,
                    value,
                    source,
                } => {
                    written_by
                        .entry(*owner)
                        .or_default()
                        .insert(attr, authors_from(source));
                    let (type_name, attrs) = state.get_mut(owner).ok_or(ExecError::Conflict)?;
                    let access = self
                        .type_meta(type_name)
                        .is_some_and(|m| m.attrs.iter().any(|a| a.name == *attr && a.access));
                    if access {
                        let declared = may_set_access
                            .get(owner)
                            .is_some_and(|attrs| attrs.contains(attr));
                        if !declared {
                            return Err(ExecError::Denied);
                        }
                        access_writes.insert(*attr);
                    }
                    attrs.insert((*attr).to_owned(), value.clone());
                    changed_attrs.entry(*owner).or_default().insert(attr);
                    // A nested Operation's own writes are labeled by it.
                    if *owner == this_loaded.id {
                        changed.entry(*owner).or_default().insert("updated");
                    }
                }
                Effect::Link { link, to } => links.push(LinkWrite {
                    create: true,
                    link,
                    from: *owner,
                    to: *to,
                }),
                Effect::Unlink { link, to } => links.push(LinkWrite {
                    create: false,
                    link,
                    from: *owner,
                    to: *to,
                }),
                Effect::Nested {
                    object,
                    run: nested,
                    ..
                } => {
                    changed
                        .entry(*object)
                        .or_default()
                        .insert(nested.meta.short);
                }
            }
        }
        let mut written: BTreeSet<u128> = changed.keys().copied().collect();
        written.extend(created);
        if written.len() + links.len() > MAX_WRITES {
            return Err(ExecError::TooManyWrites);
        }
        // A new Object's `access` attributes given by the input are written
        // by the caller too (an `init` is the app's, not the caller's).
        if run.creates {
            let given = self_type
                .attrs
                .iter()
                .filter(|a| a.access && input.contains_key(a.name));
            for attr in given {
                if !run.meta.writes_access.contains(&attr.name) {
                    return Err(ExecError::Denied);
                }
                access_writes.insert(attr.name);
            }
        }
        // Writing an `access` attribute is structural (design §42): no agent
        // writes one until human confirmation exists; it gives what root
        // policies unlock through it ("do not escalate", §7, as for
        // `cedar_attr`); and when a root permit of a sensitive Operation
        // reads it, it needs a recent step-up.
        let agent = caller.actor.principal.kind == PrincipalKind::Agent
            || caller.actor.on_behalf_of.is_some();
        for attr in &access_writes {
            if agent || !self.may_give(&scope, &Gift::Access(attr)) {
                return Err(ExecError::Denied);
            }
            let sensitive = scope
                .policies
                .permits_reading(attr)
                .iter()
                .any(|(_, action)| self.is_sensitive(action));
            if sensitive && !recent(caller.step_up_at) {
                return Err(ExecError::StepUpRequired);
            }
        }
        // A Link with `cedar_attr` gives authority: `role(...)` never points
        // at the human behind the actor; anything else pointing at another
        // principal follows "do not escalate" (design §3.2).
        for write in &links {
            if !self.structural_allowed(caller.actor, write)
                || !self.cedar_attr_allowed(&scope, caller.actor, write, created)
                || !self.grant_allowed(&scope, caller.actor, write)
            {
                return Err(ExecError::Denied);
            }
        }
        // The new Object is authorized before anything about it (its
        // invariants, its unique values) is told to the actor.
        if let Some(id) = created {
            let (_, attrs) = state.get(&id).ok_or(ExecError::Conflict)?;
            let new_object = Loaded::new(id, attrs.clone());
            let new_links: Vec<(&str, u128)> = links
                .iter()
                .filter(|l| l.create && l.from == id)
                .map(|l| (l.link.name, l.to))
                .collect();
            let create = format!("{}.create", snake(self_type.name));
            if !self
                .allows(
                    &scope,
                    &create,
                    self_type,
                    &new_object,
                    &new_links,
                    BTreeMap::new(),
                )
                .await?
            {
                return Err(ExecError::Denied);
            }
        }
        let readable: BTreeSet<u128> = run
            .targets
            .iter()
            .zip(&targets)
            .filter(|(t, _)| t.has_read())
            .flat_map(|(_, objects)| objects.iter().map(|o| o.id))
            // A new Object is the actor's own input; an existing `self` is
            // readable only through a `self => read` target.
            .chain(created)
            .collect();
        for id in &written {
            let (type_name, attrs) = state.get(id).ok_or(ExecError::Conflict)?;
            let meta = self.type_meta(type_name).ok_or(ExecError::Conflict)?;
            let Some(attr) = broken_invariant(meta, attrs) else {
                continue;
            };
            if !readable.contains(id) {
                return Err(ExecError::Conflict);
            }
            return Err(ExecError::InvariantViolated {
                type_name: meta.name,
                attr,
            });
        }
        self.check_unique(tx, root, &written, &state).await?;
        // 9. Write state and Events, then commit.
        let root_text = uuid_text(root.raw());
        let origin_now = roles::origin_of(caller.actor);
        // A Link's `to` chosen by the input (`input.x`, a lookup, a list,
        // `actor`, with no step after) is the input's authors'; one reached
        // along a path was chosen by whoever wrote that path: `many` (RV-31,
        // the backfill's rule; review R4-1).
        let mut chosen: BTreeSet<u128> = BTreeSet::new();
        for (target, objects) in run.targets.iter().zip(&targets) {
            let by_input = matches!(
                target.origin,
                Origin::Input(_) | Origin::Lookup { .. } | Origin::List { .. } | Origin::Actor
            );
            if by_input && target.steps.is_empty() {
                chosen.extend(objects.iter().map(|o| o.id));
            }
        }
        let link_meta = |to: u128| {
            let authors = if chosen.contains(&to) {
                input_authors.clone()
            } else {
                Authors::Many
            };
            Provenance {
                origin: origin_now,
                authors,
                by: Some(caller.actor.principal),
            }
            .to_json()
        };
        if let Some(id) = created {
            let (_, attrs) = state.get(&id).ok_or(ExecError::Conflict)?;
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type, parent, attrs, attr_meta)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5, $6)",
                &[
                    &root_text,
                    &uuid_text(id),
                    &self_type.name,
                    &parent.map(uuid_text),
                    &attrs_json(attrs),
                    &meta_json(written_by.get(&id), origin_now, caller.actor.principal),
                ],
            )
            .await?;
        }
        for id in written.iter().filter(|id| Some(**id) != created) {
            let (type_name, attrs) = state.get(id).ok_or(ExecError::Conflict)?;
            // Only the attributes written get a new provenance; the rest
            // keep theirs.
            tx.execute(
                "UPDATE aprumo.objects SET attrs = $3, attr_meta = coalesce(attr_meta, '{}'::jsonb) || $4
                 WHERE root = $1::text::uuid AND id = $2::text::uuid",
                &[
                    &root_text,
                    &uuid_text(*id),
                    &attrs_json(attrs),
                    &meta_json(written_by.get(id), origin_now, caller.actor.principal),
                ],
            )
            .await?;
            // A dimension, a summed value or an `access` attribute of a
            // type with an aggregate that changed: recorded, so the change
            // counts only after the grace (plan-leitura L4, D-0030).
            let before = rows.get(id).map(|row| &row.attrs);
            for attr in self.graced_attrs(type_name) {
                let old = before.and_then(|b| b.get(attr)).map(Value::to_json);
                let new = attrs.get(attr).map(Value::to_json);
                aggregate::record_change(tx, root, *id, attr, old, new).await?;
            }
        }
        // A Link exists at most once: creating one that exists, or removing
        // one that does not, is the generic conflict. Removals first, so an
        // Operation that changes an owner (unlink + link) never holds two.
        for write in links.iter().filter(|w| !w.create) {
            let removed = tx.execute(
                "DELETE FROM aprumo.links
                 WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid AND to_id = $4::text::uuid",
                &[&root_text, &write.link.name, &uuid_text(write.from), &uuid_text(write.to)],
            )
            .await?;
            if removed == 0 {
                return Err(ExecError::Conflict);
            }
            if self.is_graced_link(write.link.from, write.link.name) {
                let old = Some(aggregate::subject_json(write.to));
                aggregate::record_change(tx, root, write.from, write.link.name, old, None).await?;
            }
        }
        for write in links.iter().filter(|w| w.create) {
            // The subject of an aggregate, on an Object that existed, or on
            // one created in someone else's name: its new owner counts only
            // after the grace (D-0027). A row one creates as one's own
            // counts at once.
            // Any other `cedar_attr` Link of such a type (a forbid may read
            // it), on an Object that existed, waits the grace too (D-0030).
            let foreign = write.to != human_behind(caller.actor).id;
            let existed = Some(write.from) != created;
            let graced = match self.is_subject(write.link.from, write.link.name) {
                true => existed || foreign,
                false => existed && self.is_graced_link(write.link.from, write.link.name),
            };
            if graced {
                let new = Some(aggregate::subject_json(write.to));
                aggregate::record_change(tx, root, write.from, write.link.name, None, new).await?;
            }
            // One owner per Object (L3): a `cedar_attr: owner` Link takes
            // the Object's owner slot, and finds it free first (old data
            // without the slot counts too). An owner Link goes to a Person,
            // so its `from` is `self`, held under a write lock: two calls
            // never both find the slot free.
            let owner = self.is_owner_link(write.link.name);
            if owner {
                let taken: i64 = tx
                    .query_one(
                        "SELECT count(*) FROM aprumo.links
                         WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid",
                        &[&root_text, &write.link.name, &uuid_text(write.from)],
                    )
                    .await?
                    .try_get(0)?;
                if taken > 0 {
                    return Err(ExecError::Conflict);
                }
            }
            let inserted = tx
                .execute(
                    "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot, provenance)
                     VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid, $6, $7)
                     ON CONFLICT (root, type, from_id, to_id) DO NOTHING",
                    &[
                        &root_text,
                        &uuid_text(new_id()?),
                        &write.link.name,
                        &uuid_text(write.from),
                        &uuid_text(write.to),
                        &owner,
                        &link_meta(write.to),
                    ],
                )
                .await
                .map_err(|e| match e.as_db_error().and_then(|d| d.constraint()) {
                    // The last barrier, should the check above ever miss:
                    // the same generic 409.
                    Some("link_one_owner") => ExecError::Conflict,
                    _ => ExecError::from(e),
                })?;
            if inserted == 0 {
                return Err(ExecError::Conflict);
            }
        }

        // The Operation's Event (its input), then one per Object and Link
        // written, each caused by it.
        let actor = caller.actor;
        let origin = roles::origin_of(actor);
        let authors = BTreeSet::from([actor.principal]);
        let field = |value: Vec<u8>| DraftField {
            value,
            authors: authors.clone(),
        };
        let mut operation_fields: BTreeMap<String, DraftField> = input
            .iter()
            .filter(|(_, v)| !matches!(v, InputValue::Absent))
            .map(|(name, value)| ((*name).to_owned(), field(value.to_bytes())))
            .collect();
        operation_fields.insert(
            "self".to_owned(),
            field(uuid_text(this_loaded.id).into_bytes()),
        );
        // A handler's Operation names the handler and the Event that woke
        // it: the chain links every effect to its cause.
        if let Some(origin) = &handler {
            operation_fields.insert(
                HANDLER_FIELD.to_owned(),
                field(origin.handler.as_bytes().to_vec()),
            );
            // An Event by its seq; a `Tick` (no Event) by `tick:` and when
            // it was due, in µs.
            let cause = match origin.event {
                aprumo::handler::EventAt::Seq(seq) => seq.to_string(),
                aprumo::handler::EventAt::Tick(micros) => format!("tick:{micros}"),
            };
            operation_fields.insert(CAUSE_FIELD.to_owned(), field(cause.into_bytes()));
        }
        let operation = chain::append(
            tx,
            root,
            Draft {
                kind: run.meta.name.to_owned(),
                actor,
                origin,
                cause: None,
                fields: operation_fields,
            },
        )
        .await?;
        let cause = Some(operation.header.seq);
        // One per Object and Link written, appended together (a short
        // transaction even near the write ceiling).
        let mut drafts = Vec::with_capacity(written.len() + links.len());
        // The kind and the Object (`self` of a handler) of each, in order.
        let mut subjects: Vec<(String, u128)> = Vec::with_capacity(written.len() + links.len());
        for id in &written {
            let (type_name, attrs) = state.get(id).ok_or(ExecError::Conflict)?;
            let what = match (Some(*id) == created, changed.get(id)) {
                (true, _) => "created",
                (false, Some(names)) if names.len() == 1 => {
                    names.first().copied().unwrap_or("updated")
                }
                _ => "updated",
            };
            let mut fields: BTreeMap<String, DraftField> = attrs
                .iter()
                .filter(|(name, _)| {
                    Some(*id) == created
                        || changed_attrs
                            .get(id)
                            .is_some_and(|names| names.contains(name.as_str()))
                })
                .map(|(name, value)| (name.clone(), field(value.to_bytes())))
                .collect();
            fields.insert("id".to_owned(), field(uuid_text(*id).into_bytes()));
            let kind = format!("{type_name}.{what}");
            subjects.push((kind.clone(), *id));
            drafts.push(Draft {
                kind,
                actor,
                origin,
                cause,
                fields,
            });
        }
        for write in &links {
            let what = if write.create { "created" } else { "removed" };
            let fields = BTreeMap::from([
                ("from".to_owned(), field(uuid_text(write.from).into_bytes())),
                ("to".to_owned(), field(uuid_text(write.to).into_bytes())),
            ]);
            let kind = format!("{}.{what}", write.link.name);
            subjects.push((kind.clone(), write.from));
            drafts.push(Draft {
                kind,
                actor,
                origin,
                cause,
                fields,
            });
        }
        let sealed = chain::append_all(tx, root, drafts).await?;
        // 10. One outbox row per (Event, handler) whose `on` matches it
        //     (plan 0.3, RV-23), in this same transaction.
        let mut events = vec![(
            operation.header.seq,
            run.meta.name.to_owned(),
            this_loaded.id,
        )];
        for ((kind, subject), event) in subjects.into_iter().zip(&sealed) {
            events.push((event.header.seq, kind, subject));
        }
        let chain = handler::Chain {
            depth: handler.as_ref().map_or(1, |origin| origin.depth + 1),
            by_agent: handler.as_ref().is_some_and(|origin| origin.by_agent),
        };
        self.write_outbox(tx, root, caller.actor, &snapshot_of, chain, &events)
            .await?;
        let outcome = Outcome {
            event: operation.header.seq,
            created,
        };
        if let Some(once) = once {
            remember(tx, root, caller.actor, run.meta.name, once, outcome).await?;
        }
        Ok(outcome)
    }

    /// `role.give`: gives `role` to `principal`. A structural, sensitive
    /// step: the giver is a person in the catalog's `role_admin` group, holds
    /// every group of the role ("do not escalate") and stepped up recently.
    pub async fn give_role(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        role: &str,
        principal: Principal,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        self.change_role(client, root, caller, role, principal, true)
            .await
    }

    /// `role.take`: takes `role` from `principal`, under the same rules as
    /// [`Executor::give_role`]. Executions that already read the roles
    /// finish; the next ones see the change.
    pub async fn take_role(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        role: &str,
        principal: Principal,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        self.change_role(client, root, caller, role, principal, false)
            .await
    }

    async fn change_role(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        role: &str,
        principal: Principal,
        give: bool,
    ) -> Result<u64, ExecError> {
        if !self.catalog.roles.iter().any(|r| r.name == role) {
            return Err(ExecError::NoSuchRole);
        }
        // Roles are given and taken by people only: agents and
        // integrations never run sensitive steps, and step-up is human.
        if caller.actor.principal.kind != PrincipalKind::Person
            || caller.actor.on_behalf_of.is_some()
        {
            return Err(ExecError::Denied);
        }
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, true).await?;
        let policies = self.policies(&tx, root).await?;
        let giver_roles = roles::load(&tx, root, caller.actor.principal).await?;
        let role_admin = self.declarations.role_admin;
        // Renouncing one's own role needs neither role_admin nor "do not
        // escalate" (it only takes away).
        let renouncing = !give && principal == caller.actor.principal;
        let is_admin = giver_roles
            .iter()
            .any(|r| self.catalog.groups_of_role(r).contains(&role_admin));
        if !renouncing && !is_admin {
            return Err(ExecError::Denied);
        }
        if !renouncing
            && self
                .authorizer
                .may_give(&giver_roles, &Gift::Role(role), &policies)
                .is_err()
        {
            return Err(ExecError::Denied);
        }
        if !recent(caller.step_up_at) {
            return Err(ExecError::StepUpRequired);
        }
        let kind = if give { "role.give" } else { "role.take" };
        let fields = BTreeMap::from([("role".to_string(), role.as_bytes().to_vec())]);
        let operation = chain::append(
            &tx,
            root,
            roles::structural_draft(kind, caller.actor, None, fields),
        )
        .await?;
        let seq = operation.header.seq;
        // Giving a role already held, or taking one not held, writes
        // nothing.
        let changed = if give {
            roles::link_member(&tx, root, caller.actor, seq, role, principal).await?
        } else {
            roles::unlink_member(&tx, root, caller.actor, seq, role, principal).await?
        };
        if !changed {
            return Err(ExecError::Conflict);
        }
        // The root never stays without someone who manages roles: checked
        // under the exclusive membership lock, so two crossed removals of
        // the last two admins cannot both pass.
        if !give && roles::holders(&tx, root, &self.admin_roles()).await? == 0 {
            return Err(ExecError::Conflict);
        }
        tx.commit().await?;
        Ok(seq)
    }

    /// The root's policies, merged with the base ones. Policies that no
    /// longer pass deny everything, as `StoredPolicies` (reported, never a
    /// silent 403).
    async fn policies(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
    ) -> Result<RootPolicies, ExecError> {
        let row = tx
            .query_opt(
                "SELECT policies FROM aprumo.roots WHERE id = $1::text::uuid",
                &[&uuid_text(root.raw())],
            )
            .await?
            .ok_or(ExecError::Denied)?;
        let text: String = row.try_get(0)?;
        self.authorizer
            .root_policies(root, &text)
            .map_err(|error| ExecError::StoredPolicies {
                root: root.raw(),
                error,
            })
    }

    /// What `check` and `apply` of `run` are handed of each target:
    /// all of an Object loaded with `read`; of one without, its
    /// id and only the attribute a declared action with `reveals` answers
    /// from (`available`), never the rest. `self` is handed with no
    /// attributes: reading it needs a target `self => read`.
    fn handed(
        &self,
        run: &Runnable,
        targets: &[Vec<Loaded>],
        rows: &BTreeMap<u128, Row>,
    ) -> Vec<Vec<Loaded>> {
        run.targets
            .iter()
            .zip(targets)
            .map(|(target, objects)| {
                if target.has_read() {
                    return objects.clone();
                }
                objects
                    .iter()
                    .map(|object| {
                        // What an action reveals follows the type of the
                        // row, never the type the mode names: an action of
                        // another type hands nothing (review of PR #34).
                        let row_type = rows.get(&object.id).map(|row| row.type_name.as_str());
                        let revealed: BTreeSet<&str> = target
                            .modes
                            .iter()
                            .filter_map(|mode| match mode {
                                Mode::Action { type_name, action }
                                    if Some(*type_name) == row_type =>
                                {
                                    self.type_meta(type_name)?
                                        .actions
                                        .iter()
                                        .find(|a| a.name == *action && a.reveals_max.is_some())
                                        .map(|a| a.attr)
                                }
                                _ => None,
                            })
                            .collect();
                        Loaded {
                            id: object.id,
                            attrs: object
                                .attrs
                                .iter()
                                .filter(|(name, _)| revealed.contains(name.as_str()))
                                .map(|(name, value)| (name.clone(), value.clone()))
                                .collect(),
                            provenance: object
                                .provenance
                                .iter()
                                .filter(|(name, _)| revealed.contains(name.as_str()))
                                .map(|(name, p)| (name.clone(), p.clone()))
                                .collect(),
                        }
                    })
                    .collect()
            })
            .collect()
    }

    fn type_meta(&self, name: &str) -> Option<&'static TypeMeta> {
        self.declarations.types.iter().find(|t| t.name == name)
    }

    fn is_sensitive(&self, operation: &str) -> bool {
        self.catalog
            .operations
            .iter()
            .any(|o| o.name == operation && o.sensitive)
    }

    /// Whether every mode of a target is allowed on one of its Objects.
    async fn modes_allowed(
        &self,
        scope: &Scope<'_, '_>,
        target: &Target,
        row: &Row,
        object: &Loaded,
        this: &Loaded,
        self_type: &'static TypeMeta,
    ) -> Result<bool, ExecError> {
        let type_meta = self.type_meta(&row.type_name);
        let permission = |name: &str| format!("{}.{name}", snake(&row.type_name));
        for mode in target.modes {
            let allowed = match (mode, type_meta) {
                // Link modes check the Link's `requires` on its two ends.
                (Mode::Link(link) | Mode::Unlink(link), _) => {
                    target
                        .modes
                        .iter()
                        .any(|m| matches!(m, Mode::Read | Mode::Reference))
                        && self.link_end_matches(link, row)
                        && self
                            .link_requirements_met(
                                scope, link.name, this, self_type, object, type_meta,
                            )
                            .await?
                }
                // A principal target (`actor`, a Person list) is only
                // referenced or linked to.
                (Mode::Reference | Mode::Create, None) => true,
                (_, None) => false,
                (Mode::Read, Some(meta)) => {
                    self.allows(
                        scope,
                        &permission("read"),
                        meta,
                        object,
                        &[],
                        BTreeMap::new(),
                    )
                    .await?
                }
                // `read` implies `reference`; the parent of a new Object
                // is referenced.
                (Mode::Reference | Mode::Create, Some(meta)) => {
                    self.allows(
                        scope,
                        &permission("reference"),
                        meta,
                        object,
                        &[],
                        BTreeMap::new(),
                    )
                    .await?
                        || self
                            .allows(
                                scope,
                                &permission("read"),
                                meta,
                                object,
                                &[],
                                BTreeMap::new(),
                            )
                            .await?
                }
                (Mode::Action { action, .. }, Some(meta)) => {
                    self.allows(
                        scope,
                        &permission(action),
                        meta,
                        object,
                        &[],
                        BTreeMap::new(),
                    )
                    .await?
                }
                // An Operation written through is authorized as if the
                // actor called it (its callers, agents and rule).
                (Mode::Operation(nested), Some(meta)) => {
                    self.allows(scope, nested.meta.name, meta, object, &[], BTreeMap::new())
                        .await?
                }
            };
            if !allowed {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// An agent never creates or removes a structural Link (`grant`,
    /// `member_of`, `cedar_attr`), for a person or for a role: design §4.1
    /// asks for human confirmation, and until drafts and confirmation exist
    /// the answer is no.
    fn structural_allowed(&self, actor: Actor, write: &LinkWrite) -> bool {
        let agent = actor.principal.kind == PrincipalKind::Agent || actor.on_behalf_of.is_some();
        if !agent {
            return true;
        }
        let cedar_attr = self
            .catalog
            .links
            .iter()
            .find(|l| l.name == write.link.name)
            .is_some_and(|l| l.cedar_attr.is_some());
        !cedar_attr && !matches!(write.link.kind, LinkKind::Grant | LinkKind::MemberOf)
    }

    /// "Do not escalate" for a gift: the holder's roles hold every group it
    /// unlocks, and an agent's delegation covers them all.
    fn may_give(&self, scope: &Scope<'_, '_>, gift: &Gift<'_>) -> bool {
        if self
            .authorizer
            .may_give(&scope.caller.roles, gift, &scope.policies)
            .is_err()
        {
            return false;
        }
        let Ok(groups) = self.authorizer.gift_groups(gift, &scope.policies) else {
            return false;
        };
        groups.iter().all(|g| scope.caller.may_use(g))
    }

    /// Whose authority the caller uses. An agent acts for a person (with a
    /// valid delegation: the person's roles and grants, limited to its
    /// groups) or for a role it is a member of (that role's groups). Anyone
    /// else acts for itself.
    async fn authority(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        caller: Caller,
    ) -> Result<Authority, ExecError> {
        same_root(root, caller)?;
        let actor = caller.actor;
        let agent = actor.principal.kind == PrincipalKind::Agent;
        match (agent, actor.on_behalf_of) {
            (false, None) => Ok(Authority {
                holder: actor.principal,
                roles: roles::load(tx, root, actor.principal).await?,
                delegated: None,
                agent: None,
                grants: None,
            }),
            (true, Some(Delegator::Person(id))) => {
                let person = Principal {
                    kind: PrincipalKind::Person,
                    id,
                };
                let delegation = roles::delegation(tx, root, person, actor.principal)
                    .await?
                    .filter(|d| SystemTime::now() < d.until)
                    .ok_or(ExecError::Unauthenticated)?;
                // A person who cannot sign in has no agents: the delegation
                // stays, but counts again only once an identity is linked.
                if !roles::has_identity(tx, root, person).await? {
                    return Err(ExecError::Unauthenticated);
                }
                Ok(Authority {
                    holder: person,
                    roles: roles::load(tx, root, person).await?,
                    delegated: Some(delegation.groups),
                    agent: Some(actor.principal),
                    grants: None,
                })
            }
            (true, Some(Delegator::Role(id))) => {
                let role = self
                    .catalog
                    .roles
                    .iter()
                    .find(|r| roles::role_id(r.name) == id)
                    .ok_or(ExecError::Unauthenticated)?;
                let member = roles::load(tx, root, actor.principal)
                    .await?
                    .iter()
                    .any(|r| r == role.name);
                if !member {
                    return Err(ExecError::Unauthenticated);
                }
                Ok(Authority {
                    holder: actor.principal,
                    roles: vec![role.name.to_owned()],
                    delegated: None,
                    agent: None,
                    grants: None,
                })
            }
            _ => Err(ExecError::Unauthenticated),
        }
    }

    /// Whether the caller could run `operation` anywhere: its kind is among
    /// the callers (an agent: `agents: allow`, and the kind of whom it acts
    /// for among the callers), and it holds the Operation's group by a role
    /// or by some grant in the root (within its delegation), or a root
    /// `permit` names the Operation. A refusal here tells nothing about any
    /// Object.
    #[allow(clippy::too_many_arguments)]
    async fn callable(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        authority: &Authority,
        policies: &RootPolicies,
        caller: Caller,
        operation: &str,
        entry: authz::Entry,
    ) -> Result<bool, ExecError> {
        let Some(decl) = self.catalog.operations.iter().find(|o| o.name == operation) else {
            return Ok(false);
        };
        let kind = caller.actor.principal.kind;
        // `agents: confirm` opens only to a confirmation's entries
        // (`Proposal`, `Confirmed`), which only `propose` and `confirm`
        // choose. Exhaustive: a new `agents:` does not compile until decided.
        let opens = match decl.agents {
            Agents::Allow => true,
            Agents::Confirm => entry.confirmation(),
            Agents::Never => false,
        };
        let admitted = match (kind, authority.agent) {
            (PrincipalKind::Agent, Some(_)) => {
                opens && decl.callers.contains(&authority.holder.kind)
            }
            (PrincipalKind::Agent, None) => opens,
            _ => decl.callers.contains(&kind),
        };
        let Some(group) = self.catalog.group_of(operation) else {
            return Ok(false);
        };
        let delegated = authority
            .delegated
            .as_ref()
            .is_none_or(|groups| groups.contains(group));
        if !admitted || !delegated {
            return Ok(false);
        }
        if policies.may_permit(operation) {
            return Ok(true);
        }
        let by_role = authority
            .roles
            .iter()
            .any(|r| self.catalog.groups_of_role(r).contains(&group));
        if by_role {
            return Ok(true);
        }
        let rows = tx
            .query(
                "SELECT l.type, l.id::text FROM aprumo.links l
                 JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
                 WHERE l.root = $1::text::uuid AND l.to_id = $2::text::uuid
                   AND p.type = $3 AND p.attrs ->> 'kind' = $4",
                &[
                    &uuid_text(root.raw()),
                    &uuid_text(authority.holder.id),
                    &roles::PRINCIPAL_TYPE,
                    &authority.holder.kind.as_str(),
                ],
            )
            .await?;
        // Only the grants that count (a snapshot's, for a `causer` handler).
        let counts = |row: &tokio_postgres::Row| {
            let Some(only) = &authority.grants else {
                return true;
            };
            row.try_get::<_, String>(1)
                .ok()
                .and_then(|id| parse_uuid(&id))
                .is_some_and(|id| only.contains(&id))
        };
        let granted = rows
            .iter()
            .filter(|row| counts(row))
            .filter_map(|row| row.try_get::<_, String>(0).ok())
            .any(|name| {
                self.declarations.links.iter().any(|l| {
                    l.name == name && l.kind == LinkKind::Grant && l.grants.contains(&group)
                })
            });
        Ok(granted)
    }

    /// Whether creating or removing `write` respects its `cedar_attr`:
    /// `role(...)` never points at oneself, and pointing at someone else
    /// needs the groups the attribute unlocks (`may_give`); removing one's
    /// own is always allowed. `owner(...)`: see [`Self::owner_allowed`].
    fn cedar_attr_allowed(
        &self,
        scope: &Scope<'_, '_>,
        actor: Actor,
        write: &LinkWrite,
        created: Option<u128>,
    ) -> bool {
        let Some(decl) = self
            .catalog
            .links
            .iter()
            .find(|l| l.name == write.link.name)
        else {
            return false;
        };
        let (Some(cedar_attr), LinkEnd::Principal(kind)) = (decl.cedar_attr, decl.to) else {
            return true;
        };
        let target = Principal { kind, id: write.to };
        // "Self" is the human behind the actor; only a human acting for
        // itself removes its own Link freely (an agent never renounces for
        // anyone).
        let is_self = target == human_behind(actor);
        let by_itself = actor.on_behalf_of.is_none();
        match (write.create, cedar_attr, is_self) {
            (_, CedarAttr::Owner(attr), _) => {
                let own_new = write.create && is_self && created == Some(write.from);
                own_new || self.owner_allowed(scope, write, attr)
            }
            (true, CedarAttr::Role(_), true) => false,
            (false, _, true) if by_itself => true,
            _ => self.may_give(scope, &Gift::CedarAttr(cedar_attr.name())),
        }
    }

    /// Creating or removing an owner Link other than for oneself on an
    /// Object this Operation creates (becoming the owner of
    /// someone else's row, giving a row away, renouncing it): whoever does
    /// it holds, valid on that Object (by a role, or by a grant on it or on
    /// an ancestor), the manager group of every read model
    /// `scope: owner(<that Link>)`, the group of every read model
    /// `scope: aggregate(subject: <that Link>, ...)`, and every group root
    /// policies unlock through the attribute.
    fn owner_allowed(&self, scope: &Scope<'_, '_>, write: &LinkWrite, attr: &str) -> bool {
        let Ok(mut needed) = self
            .authorizer
            .gift_groups(&Gift::CedarAttr(attr), &scope.policies)
        else {
            return false;
        };
        // Each read model the Link is the owner or the subject of: moving
        // it shapes what that model shows (plan-leitura L3, L4).
        for model in self.declarations.read_models {
            let shapes = match model.scope {
                ReadScope::Owner { link, .. } => link == write.link.name,
                ReadScope::Aggregate(a) => a.subject == write.link.name,
                _ => false,
            };
            if shapes {
                needed.insert(model.group.to_owned());
            }
        }
        let by_role: BTreeSet<&str> = scope
            .caller
            .roles
            .iter()
            .flat_map(|r| self.catalog.groups_of_role(r))
            .collect();
        let on_x = scope.held.get(&write.from);
        needed.iter().all(|group| {
            let held = by_role.contains(group.as_str())
                || on_x.into_iter().flatten().any(|h| h.group == group);
            held && scope.caller.may_use(group)
        })
    }

    /// Whether Link `name` is a `cedar_attr: owner` Link (one per Object).
    fn is_owner_link(&self, name: &str) -> bool {
        self.catalog
            .links
            .iter()
            .any(|l| l.name == name && matches!(l.cedar_attr, Some(CedarAttr::Owner(_))))
    }

    /// "Do not escalate" for a grant Link on Object X: whoever creates or
    /// removes it holds each of its groups on X, by a role or by a grant on
    /// X or an ancestor that may be given on (`reshare`). Removing one's own
    /// grant is always allowed. Removing does not cascade: grants given on
    /// by the holder stay.
    fn grant_allowed(&self, scope: &Scope<'_, '_>, actor: Actor, write: &LinkWrite) -> bool {
        if write.link.kind != LinkKind::Grant {
            return true;
        }
        let to = self
            .catalog
            .links
            .iter()
            .find(|l| l.name == write.link.name)
            .map(|l| l.to);
        let Some(LinkEnd::Principal(kind)) = to else {
            return false;
        };
        // Only a human acting for itself renounces freely; an agent removing
        // its person's grant needs the grant's groups, like anyone else.
        let renouncing = !write.create
            && actor.on_behalf_of.is_none()
            && Principal { kind, id: write.to } == actor.principal;
        if renouncing {
            return true;
        }
        let by_role: BTreeSet<&str> = scope
            .caller
            .roles
            .iter()
            .flat_map(|r| self.catalog.groups_of_role(r))
            .collect();
        let on_x = scope.held.get(&write.from);
        write.link.grants.iter().all(|group| {
            let held = by_role.contains(group)
                || on_x
                    .into_iter()
                    .flatten()
                    .any(|h| h.group == *group && h.reshare);
            held && scope.caller.may_use(group)
        })
    }

    /// Groups `principal` holds through grant Links from the Objects of
    /// `chain` (an Object and its ancestors).
    async fn grants_on(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        principal: Principal,
        only: Option<&BTreeSet<u128>>,
        chain: &[u128],
    ) -> Result<Vec<GrantHeld>, ExecError> {
        if chain.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = chain.iter().map(|id| uuid_text(*id)).collect();
        let rows = tx
            .query(
                "SELECT l.type, l.from_id::text, l.id::text FROM aprumo.links l
                 JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
                 WHERE l.root = $1::text::uuid AND l.from_id = ANY($2::text[]::uuid[])
                   AND l.to_id = $3::text::uuid AND p.type = $4 AND p.attrs ->> 'kind' = $5",
                &[
                    &uuid_text(root.raw()),
                    &ids,
                    &uuid_text(principal.id),
                    &roles::PRINCIPAL_TYPE,
                    &principal.kind.as_str(),
                ],
            )
            .await?;
        let mut held = Vec::new();
        for row in &rows {
            let link_name: String = row.try_get(0)?;
            let from: String = row.try_get(1)?;
            let link_id: String = row.try_get(2)?;
            let Some(at) = parse_uuid(&from) else {
                continue;
            };
            // A grant outside the snapshot (given after the Event) counts
            // for nothing.
            let counted = match (only, parse_uuid(&link_id)) {
                (None, _) => true,
                (Some(only), Some(id)) => only.contains(&id),
                (Some(_), None) => false,
            };
            if !counted {
                continue;
            }
            let grant = self
                .declarations
                .links
                .iter()
                .find(|l| l.name == link_name && l.kind == LinkKind::Grant);
            let Some(grant) = grant else {
                continue;
            };
            held.extend(grant.grants.iter().map(|group| GrantHeld {
                group,
                at,
                reshare: grant.reshare,
            }));
        }
        Ok(held)
    }

    /// The Object a Link points to is of the Link's declared `to`: an
    /// Object type, or a principal of that kind.
    fn link_end_matches(&self, link: &LinkMeta, row: &Row) -> bool {
        if link.to_type {
            return self
                .type_meta(&row.type_name)
                .is_some_and(|meta| meta.path == link.to);
        }
        let kind = link.to.to_lowercase();
        row.type_name == roles::PRINCIPAL_TYPE
            && matches!(row.attrs.get("kind"), Some(Value::Text(k)) if *k == kind)
    }

    /// The parent of a new Object: the target with mode `create`, of the
    /// type's declared parent. A type with a parent needs one.
    fn parent_of_new(
        &self,
        run: &Runnable,
        targets: &[Vec<Loaded>],
        rows: &BTreeMap<u128, Row>,
    ) -> Result<Option<u128>, ExecError> {
        let mut parents = run
            .targets
            .iter()
            .zip(targets)
            .filter(|(t, _)| t.modes.iter().any(|m| matches!(m, Mode::Create)))
            .flat_map(|(_, objects)| objects.iter().map(|o| o.id));
        let parent = parents.next();
        if !run.creates || parents.next().is_some() {
            return if parent.is_none() {
                Ok(None)
            } else {
                Err(ExecError::Conflict)
            };
        }
        let declared = run.self_type.parent;
        let found = parent
            .and_then(|id| rows.get(&id))
            .and_then(|row| self.type_meta(&row.type_name))
            .map(|meta| meta.path);
        if declared != found {
            return Err(ExecError::Conflict);
        }
        Ok(parent)
    }

    /// Asks the authorizer whether the caller may do `action` on `object`,
    /// with its `access` attributes and the principals its `cedar_attr`
    /// Links point to (stored ones plus `new_links`, for a new Object).
    async fn allows(
        &self,
        scope: &Scope<'_, '_>,
        action: &str,
        meta: &'static TypeMeta,
        object: &Loaded,
        new_links: &[(&str, u128)],
        context: BTreeMap<String, authz::Value>,
    ) -> Result<bool, ExecError> {
        // An agent uses only the groups its person delegated (design §7),
        // whatever would allow the action: a role, a grant or a root policy.
        if scope.caller.delegated.is_some() {
            let delegated = self
                .catalog
                .group_of(action)
                .is_some_and(|group| scope.caller.may_use(group));
            if !delegated {
                return Ok(false);
            }
        }
        // Two owners (old data): nothing on the Object is allowed.
        let Some(request) = self
            .target_request(scope, action, meta, object, new_links, context)
            .await?
        else {
            return Ok(false);
        };
        if !matches!(
            self.authorizer
                .authorize_entry(&request, &scope.policies, scope.entry),
            Decision::Allow(_)
        ) {
            return Ok(false);
        }
        // An agent acting for a person: the same request as the agent, for
        // every forbid, of the base (agents outside `agents: allow`,
        // sensitive Operations, across roots) and of the root (D-0037). The
        // decision is the intersection. The owner of a row is checked as the
        // person (`base:owner:*`): the agent's own principal never owns
        // anything.
        let Some(agent) = scope.agent else {
            return Ok(true);
        };
        // The agent holds no group as itself: no role, and no grant (the
        // person's grants count in the person's evaluation).
        let mut target = request.target;
        target.grants = Vec::new();
        let as_agent = Request {
            caller: authz::Caller {
                principal: agent,
                root: scope.root,
                roles: Vec::new(),
                delegated: None,
            },
            target,
            ..request
        };
        // Every forbid but the owner one; one that fails to evaluate counts
        // as forbidden (D-0021).
        Ok(!self
            .authorizer
            .forbidden_for_agent_entry(&as_agent, &scope.policies, scope.entry))
    }

    /// Whether some `forbid` (of the base or of the root) denies `action` on
    /// `object`, whatever any `permit` says; for an agent, as its person and
    /// as itself. A read model `scope: owner(...)` keeps `<type>.read`'s
    /// forbids this way, without its permits.
    // Refs: plan-leitura L3.
    async fn forbids(
        &self,
        scope: &Scope<'_, '_>,
        action: &str,
        meta: &'static TypeMeta,
        object: &Loaded,
    ) -> Result<bool, ExecError> {
        // Two owners (old data): forbidden, whatever the policies say.
        let Some(request) = self
            .target_request(scope, action, meta, object, &[], BTreeMap::new())
            .await?
        else {
            return Ok(true);
        };
        if self
            .authorizer
            .forbidden_entry(&request, &scope.policies, scope.entry)
        {
            return Ok(true);
        }
        let Some(agent) = scope.agent else {
            return Ok(false);
        };
        let as_agent = Request {
            caller: authz::Caller {
                principal: agent,
                root: scope.root,
                roles: Vec::new(),
                delegated: None,
            },
            // As in `allows`: the agent, as itself, holds no grant.
            target: authz::Target {
                grants: Vec::new(),
                ..request.target
            },
            ..request
        };
        Ok(self
            .authorizer
            .forbidden_for_agent_entry(&as_agent, &scope.policies, scope.entry))
    }

    /// The Cedar request for `action` on `object`: its `access` attributes,
    /// the principals its `cedar_attr` Links point to (stored ones plus
    /// `new_links`, for a new Object), its contacts and the grants held on
    /// its ancestors. `None` when an owner attribute points to more than
    /// one principal (data from before the one-owner rule): a `forbid` that
    /// reads the owner would not fire, so nothing on the Object is allowed.
    async fn target_request(
        &self,
        scope: &Scope<'_, '_>,
        action: &str,
        meta: &'static TypeMeta,
        object: &Loaded,
        new_links: &[(&str, u128)],
        context: BTreeMap<String, authz::Value>,
    ) -> Result<Option<Request>, ExecError> {
        let mut attrs = BTreeMap::new();
        for attr in meta.attrs.iter().filter(|a| a.access) {
            let value = match object.attrs.get(attr.name) {
                Some(Value::Bool(b)) => authz::Value::Bool(*b),
                Some(Value::Int(n)) => authz::Value::Long(*n),
                Some(Value::Text(t)) => authz::Value::Text(t.clone()),
                _ => continue,
            };
            attrs.insert(attr.name.to_owned(), value);
        }
        for link in self.catalog.links.iter().filter(|l| l.from == meta.name) {
            let (Some(cedar_attr), LinkEnd::Principal(kind)) = (link.cedar_attr, link.to) else {
                continue;
            };
            let stored: Vec<u128> = match scope.cedar_links.get(&object.id) {
                Some(read_ahead) => read_ahead
                    .iter()
                    .filter(|(name, _)| name == link.name)
                    .map(|(_, to)| *to)
                    .collect(),
                None => scope
                    .tx
                    .query(
                        "SELECT to_id::text FROM aprumo.links
                         WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid",
                        &[
                            &uuid_text(scope.root.raw()),
                            &link.name,
                            &uuid_text(object.id),
                        ],
                    )
                    .await?
                    .iter()
                    .filter_map(|row| row.try_get::<_, String>(0).ok())
                    .filter_map(|id| parse_uuid(&id))
                    .collect(),
            };
            let stored = stored.into_iter();
            let added = new_links
                .iter()
                .filter(|(name, _)| *name == link.name)
                .map(|(_, to)| *to);
            let principals: BTreeSet<Principal> = stored
                .chain(added)
                .map(|id| Principal { kind, id })
                .collect();
            let value = match cedar_attr {
                // An owner is one principal; none leaves the attribute out
                // (a policy reads it after `has`); two fail closed.
                CedarAttr::Owner(_) if principals.len() > 1 => return Ok(None),
                CedarAttr::Owner(_) => match principals.first() {
                    Some(p) => authz::Value::Principal(*p),
                    None => continue,
                },
                CedarAttr::Role(_) => authz::Value::Principals(principals),
            };
            attrs.insert(cedar_attr.name().to_owned(), value);
        }
        let request = Request {
            caller: scope.caller.clone(),
            operation: action.to_owned(),
            target: authz::Target {
                type_name: meta.name.to_owned(),
                id: object.id,
                root: scope.root,
                attrs,
                // A Contact holding a grant here is linked to this Object
                // (design §7: it reads what is linked to it).
                contacts: contact_link(scope, object.id),
                grants: scope
                    .held
                    .get(&object.id)
                    .into_iter()
                    .flatten()
                    .map(|h| authz::Held {
                        group: h.group.to_owned(),
                        at: h.at,
                    })
                    .collect(),
            },
            // `via` (and `confirmed_by`) are the entry's: the authorizer
            // writes them, and refuses a context that has them.
            context,
        };
        Ok(Some(request))
    }

    /// A Link's `requires`: the actor holds each required Operation on the
    /// Link's ends.
    async fn link_requirements_met(
        &self,
        scope: &Scope<'_, '_>,
        link: &str,
        this: &Loaded,
        this_meta: &'static TypeMeta,
        target: &Loaded,
        target_meta: Option<&'static TypeMeta>,
    ) -> Result<bool, ExecError> {
        let Some(decl) = self.catalog.links.iter().find(|l| l.name == link) else {
            return Ok(false);
        };
        for requirement in &decl.requires {
            let (object, meta) = match requirement.side {
                LinkSide::From => (this, Some(this_meta)),
                LinkSide::To => (target, target_meta),
            };
            let Some(meta) = meta else {
                return Ok(false);
            };
            let action = format!("{}.{}", snake(meta.name), requirement.operation);
            if !self
                .allows(scope, &action, meta, object, &[], BTreeMap::new())
                .await?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reads an Object, locking it when `lock` says how.
    async fn read_row(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        id: u128,
        lock: Option<Strength>,
    ) -> Result<Option<Row>, ExecError> {
        let lock = match lock {
            None => "",
            Some(Strength::KeyShare) => "FOR KEY SHARE",
            Some(Strength::Share) => "FOR SHARE",
            Some(Strength::Update) => "FOR NO KEY UPDATE",
        };
        let sql = format!(
            "SELECT type, attrs, attr_meta FROM aprumo.objects
             WHERE root = $1::text::uuid AND id = $2::text::uuid {lock}"
        );
        let Some(row) = tx
            .query_opt(&sql, &[&uuid_text(root.raw()), &uuid_text(id)])
            .await?
        else {
            return Ok(None);
        };
        let type_name: String = row.try_get(0)?;
        let json: Json = row.try_get(1)?;
        let attrs = match self.type_meta(&type_name) {
            Some(meta) => decode_attrs(meta, &json),
            // A principal's Object holds only its kind.
            None if type_name == roles::PRINCIPAL_TYPE => json
                .get("kind")
                .and_then(Json::as_str)
                .map(|kind| BTreeMap::from([("kind".to_owned(), Value::Text(kind.to_owned()))]))
                .unwrap_or_default(),
            None => BTreeMap::new(),
        };
        let meta: Option<Json> = row.try_get(2)?;
        let provenance = decode_provenance(id, meta.as_ref(), &attrs)?;
        Ok(Some(Row {
            type_name,
            attrs,
            provenance,
        }))
    }

    /// Refuses a second Object of a type with the same `unique(lookup)` or
    /// `constraints: [unique(...)]` value. Each key is serialized by an
    /// advisory lock, taken in sorted order.
    async fn check_unique(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        written: &BTreeSet<u128>,
        state: &BTreeMap<u128, (String, BTreeMap<String, Value>)>,
    ) -> Result<(), ExecError> {
        let mut keys: BTreeMap<String, (u128, &'static TypeMeta, &'static [&'static str])> =
            BTreeMap::new();
        for id in written {
            let (type_name, attrs) = state.get(id).ok_or(ExecError::Conflict)?;
            let meta = self.type_meta(type_name).ok_or(ExecError::Conflict)?;
            let lookups = meta
                .attrs
                .iter()
                .filter(|a| a.lookup)
                .map(|a| std::slice::from_ref(&a.name));
            for key in lookups.chain(meta.uniques.iter().copied()) {
                let values: Vec<String> = key
                    .iter()
                    .map(|a| {
                        attrs
                            .get(*a)
                            .map(|v| v.to_json().to_string())
                            .unwrap_or_default()
                    })
                    .collect();
                let lock_key = format!("{}/{}/{}", meta.name, key.join(","), values.join("\u{1f}"));
                if keys.insert(lock_key, (*id, meta, key)).is_some() {
                    // Two Objects written here with the same value.
                    return Err(ExecError::Conflict);
                }
            }
        }
        let root_text = uuid_text(root.raw());
        for lock_key in keys.keys() {
            tx.query_one(
                "SELECT pg_advisory_xact_lock(
                            (lock_id::bigint << 32) | (hashtext($2)::bigint & $3))::text
                 FROM aprumo.roots WHERE id = $1::text::uuid",
                &[&root_text, lock_key, &UNIQUE_LOCK_LOW_BITS],
            )
            .await?;
        }
        for (id, meta, key) in keys.values() {
            let (_, attrs) = state.get(id).ok_or(ExecError::Conflict)?;
            let wanted: serde_json::Map<String, Json> = key
                .iter()
                .map(|a| {
                    (
                        (*a).to_owned(),
                        attrs.get(*a).map_or(Json::Null, Value::to_json),
                    )
                })
                .collect();
            let taken = tx
                .query_opt(
                    "SELECT 1 FROM aprumo.objects
                     WHERE root = $1::text::uuid AND type = $2 AND id <> $3::text::uuid AND attrs @> $4",
                    &[&root_text, &meta.name, &uuid_text(*id), &Json::Object(wanted)],
                )
                .await?;
            if taken.is_some() {
                return Err(ExecError::Conflict);
            }
        }
        Ok(())
    }
}

/// Where a path leads: the Objects it reaches, in order (input order for
/// a list), and the Objects it goes through to get there.
#[derive(Debug, PartialEq, Eq)]
struct Resolved {
    ids: Vec<u128>,
    through: BTreeSet<u128>,
}

/// Resolves a target's path, in the transaction's root.
async fn resolve(
    tx: &Transaction<'_>,
    root: RootId,
    target: &Target,
    this: &Loaded,
    creates: bool,
    principal: Principal,
    input: &InputValues,
) -> Result<Resolved, ExecError> {
    let root_text = uuid_text(root.raw());
    let mut ids: Vec<u128> = match target.origin {
        Origin::SelfObject if !creates => vec![this.id],
        Origin::SelfObject => return Err(ExecError::Conflict),
        Origin::Parent => {
            let row = tx
                .query_opt(
                    "SELECT parent::text FROM aprumo.objects WHERE root = $1::text::uuid AND id = $2::text::uuid",
                    &[&root_text, &uuid_text(this.id)],
                )
                .await?
                .ok_or(ExecError::Conflict)?;
            let parent: Option<String> = row.try_get(0)?;
            vec![
                parent
                    .as_deref()
                    .and_then(parse_uuid)
                    .ok_or(ExecError::Conflict)?,
            ]
        }
        Origin::Actor => {
            roles::ensure_principal(tx, root, principal).await?;
            vec![principal.id]
        }
        Origin::Input(field) => match input.get(field) {
            Some(InputValue::Id(id)) => vec![*id],
            _ => return Err(ExecError::Conflict),
        },
        Origin::Lookup {
            type_name,
            attr,
            input: field,
        } => {
            let wanted = match input.get(field) {
                Some(InputValue::Value(value)) => value.to_json(),
                _ => return Err(ExecError::Conflict),
            };
            let rows = tx
                .query(
                    "SELECT id::text FROM aprumo.objects
                     WHERE root = $1::text::uuid AND type = $2 AND attrs -> $3 = $4",
                    &[&root_text, &type_name, &attr, &wanted],
                )
                .await?;
            let found = uuids(&rows);
            if found.len() != 1 {
                return Err(ExecError::Conflict);
            }
            found
        }
        // A list keeps the input's order (so `apply` can pair items with
        // targets); a repeated id is an input error.
        Origin::List {
            input: field, max, ..
        } => match input.get(field) {
            Some(InputValue::Ids(ids)) if ids.len() <= max as usize => {
                let unique: BTreeSet<&u128> = ids.iter().collect();
                if unique.len() != ids.len() {
                    return Err(ExecError::Input(InputError::Shape { field }));
                }
                ids.clone()
            }
            _ => return Err(ExecError::Conflict),
        },
    };
    let mut through = BTreeSet::new();
    // One row past the ceiling tells it is passed, without reading the rest.
    let ceiling = i64::try_from(MAX_READS + 1).map_err(|_| ExecError::TooManyReads)?;
    for step in target.steps {
        if !matches!(step, PathStep::To) {
            through.extend(ids.iter().copied());
        }
        let current: Vec<String> = ids.iter().map(|id| uuid_text(*id)).collect();
        let rows = match step {
            // `.links(L).to` is the same set as `.links(L)`.
            PathStep::To => continue,
            PathStep::Parent => {
                tx.query(
                    "SELECT parent::text FROM aprumo.objects
                     WHERE root = $1::text::uuid AND id = ANY($2::text[]::uuid[]) AND parent IS NOT NULL",
                    &[&root_text, &current],
                )
                .await?
            }
            PathStep::Children(type_name) => {
                tx.query(
                    "SELECT id::text FROM aprumo.objects
                     WHERE root = $1::text::uuid AND parent = ANY($2::text[]::uuid[]) AND type = $3
                     LIMIT $4",
                    &[&root_text, &current, type_name, &ceiling],
                )
                .await?
            }
            PathStep::Links(link) => {
                tx.query(
                    "SELECT to_id::text FROM aprumo.links
                     WHERE root = $1::text::uuid AND from_id = ANY($2::text[]::uuid[]) AND type = $3
                     LIMIT $4",
                    &[&root_text, &current, &link.name, &ceiling],
                )
                .await?
            }
        };
        if rows.len() > MAX_READS {
            return Err(ExecError::TooManyReads);
        }
        ids = uuids(&rows)
            .into_iter()
            .collect::<BTreeSet<u128>>()
            .into_iter()
            .collect();
    }
    Ok(Resolved { ids, through })
}

fn uuids(rows: &[tokio_postgres::Row]) -> Vec<u128> {
    rows.iter()
        .filter_map(|row| row.try_get::<_, String>(0).ok())
        .filter_map(|id| parse_uuid(&id))
        .collect()
}

/// The strongest lock a target's modes need.
pub fn target_strength(modes: &[Mode]) -> Strength {
    modes
        .iter()
        .map(|mode| match mode {
            Mode::Action { .. } | Mode::Operation(_) => Strength::Update,
            Mode::Read => Strength::Share,
            // A new child is created under a write lock on its parent, so
            // a path following `children(T)` (share lock) sees a stable set.
            Mode::Create => Strength::Update,
            Mode::Reference | Mode::Link(_) | Mode::Unlink(_) => Strength::KeyShare,
        })
        .max()
        .unwrap_or(Strength::KeyShare)
}

/// The authors kept of `attr` ([`Authors::Many`] when none).
fn authors_kept(provenance: &BTreeMap<String, Provenance>, attr: &str) -> Authors {
    provenance
        .get(attr)
        .map_or(Authors::Many, |p| p.authors.clone())
}

/// The `attr_meta` entries of the attributes written: each with `origin`,
/// its authors and who wrote it.
fn meta_json(
    written: Option<&BTreeMap<&'static str, Authors>>,
    origin: aprumo::event::Origin,
    by: Principal,
) -> Json {
    let mut out = serde_json::Map::new();
    for (attr, authors) in written.into_iter().flatten() {
        let entry = Provenance {
            origin,
            authors: authors.clone(),
            by: Some(by),
        };
        out.insert((*attr).to_owned(), entry.to_json());
    }
    Json::Object(out)
}

/// The provenance of each attribute in `attrs` from `objects.attr_meta`;
/// an attribute with none (a row written before provenance existed, or an
/// entry that does not read) is left out, and so untrusted.
///
/// An entry that is there but does not read is an error naming the Object
/// and the attribute ([`ExecError::StoredProvenance`]), never `many` in
/// silence.
pub(crate) fn decode_provenance(
    object: u128,
    meta: Option<&Json>,
    attrs: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Provenance>, ExecError> {
    let Some(meta) = meta else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for name in attrs.keys() {
        let Some(stored) = meta.get(name) else {
            continue;
        };
        let entry = Provenance::from_json(stored).ok_or_else(|| ExecError::StoredProvenance {
            object,
            attr: name.clone(),
        })?;
        out.insert(name.clone(), entry);
    }
    Ok(out)
}

/// The declared attributes of a stored Object, each read by its type.
fn decode_attrs(meta: &TypeMeta, json: &Json) -> BTreeMap<String, Value> {
    meta.attrs
        .iter()
        .filter_map(|attr| {
            let value = Value::from_json(json.get(attr.name)?, attr.ty)?;
            Some((attr.name.to_owned(), value))
        })
        .collect()
}

fn attrs_json(attrs: &BTreeMap<String, Value>) -> Json {
    Json::Object(
        attrs
            .iter()
            .map(|(k, v)| (k.clone(), v.to_json()))
            .collect(),
    )
}

/// Attributes of a new Object: from the input field of the same name, or
/// the attribute's `init`.
fn initial_attrs(
    meta: &TypeMeta,
    input: &InputValues,
) -> Result<BTreeMap<String, Value>, ExecError> {
    let mut attrs = BTreeMap::new();
    for attr in meta.attrs {
        let shape = || ExecError::Input(InputError::Shape { field: attr.name });
        let value = match (input.get(attr.name), attr.init) {
            (Some(InputValue::Value(value)), _) => value.clone(),
            (Some(InputValue::MoneyDelta(delta)), _) => Value::Money(Money {
                minor: i128::from(delta.minor()),
                currency: delta.currency(),
            }),
            (Some(InputValue::QtyDelta(delta)), _) => Value::Qty(Qty(i128::from(delta.get()))),
            (_, Some(Init::Text(t))) => Value::Text(t.to_owned()),
            (_, Some(Init::Bool(b))) => Value::Bool(b),
            (_, Some(Init::Int(n))) => Value::Int(n),
            (_, Some(Init::Qty(n))) => Value::Qty(Qty(n)),
            (_, Some(Init::Money(n))) => {
                let ValueType::Money(code) = attr.ty else {
                    return Err(shape());
                };
                Value::Money(Money {
                    minor: n,
                    currency: Currency::from_code(code).ok_or_else(shape)?,
                })
            }
            _ => return Err(shape()),
        };
        if !aprumo::run::fits(&value, attr.ty) {
            return Err(shape());
        }
        attrs.insert(attr.name.to_owned(), value);
    }
    Ok(attrs)
}

fn apply_delta(current: Value, delta: Delta, direction: Direction) -> Result<Value, MoneyError> {
    let up = direction == Direction::Up;
    match (current, delta) {
        (Value::Money(m), Delta::Money(d)) => if up {
            m.checked_add(d)
        } else {
            m.checked_sub(d)
        }
        .map(Value::Money),
        (Value::Qty(q), Delta::Qty(d)) => if up {
            q.checked_add(d)
        } else {
            q.checked_sub(d)
        }
        .map(Value::Qty),
        _ => Err(MoneyError::CurrencyMismatch),
    }
}

/// The first invariant `attrs` break, by attribute.
fn broken_invariant(meta: &TypeMeta, attrs: &BTreeMap<String, Value>) -> Option<&'static str> {
    meta.invariants.iter().find_map(|invariant| {
        let value = match attrs.get(invariant.attr) {
            Some(Value::Money(m)) => m.minor,
            Some(Value::Qty(q)) => q.0,
            Some(Value::Int(n)) => i128::from(*n),
            _ => return Some(invariant.attr),
        };
        (!holds(invariant, value)).then_some(invariant.attr)
    })
}

/// Cedar context of an Operation: each declared context attribute from the
/// input field of the same name (amounts as minor units).
fn cedar_context(
    catalog: &Catalog,
    operation: &str,
    input: &InputValues,
) -> BTreeMap<String, authz::Value> {
    let Some(decl) = catalog.operations.iter().find(|o| o.name == operation) else {
        return BTreeMap::new();
    };
    decl.context
        .iter()
        .filter_map(|attr| {
            let value = match input.get(attr.name)? {
                InputValue::Value(Value::Bool(b)) => authz::Value::Bool(*b),
                InputValue::Value(Value::Int(n)) => authz::Value::Long(*n),
                InputValue::Value(Value::Text(t)) => authz::Value::Text(t.clone()),
                InputValue::MoneyDelta(d) => authz::Value::Long(d.minor()),
                InputValue::QtyDelta(d) => authz::Value::Long(d.get()),
                _ => return None,
            };
            Some((attr.name.to_owned(), value))
        })
        .collect()
}

/// Whether a step-up happened within [`STEP_UP_WINDOW`].
fn recent(step_up_at: Option<SystemTime>) -> bool {
    step_up_at
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_some_and(|age| age <= STEP_UP_WINDOW)
}

/// Steps 6 and 7: `check` (it only decides: anything it records is
/// refused), then `apply`, then each Operation written through, on its own
/// `self` (it has no targets of its own). Effects come back with the Object
/// they belong to.
fn check_and_apply(
    run: &Runnable,
    this: &Loaded,
    input: &InputValues,
    targets: &[Vec<Loaded>],
    rows: &BTreeMap<u128, Row>,
) -> Result<Vec<(u128, Effect)>, ExecError> {
    decide(run.check, this, input, targets)?;
    let recorder = Recorder::default();
    (run.apply)(&ApplyContext {
        this,
        input,
        targets,
        recorder: &recorder,
    });
    let mut effects: Vec<(u128, Effect)> = recorder
        .finish()?
        .into_iter()
        .map(|e| (this.id, held_to_its_value(e, run, input, targets)))
        .collect();
    let mut nested_effects = Vec::new();
    for (_, effect) in &effects {
        let Effect::Nested {
            object,
            run: nested,
            input: nested_input,
        } = effect
        else {
            continue;
        };
        // Written through, an Operation has no targets: it reads nothing,
        // not even its own `self`.
        if !rows.contains_key(object) {
            return Err(ExecError::Conflict);
        }
        let nested_this = Loaded::new(*object, BTreeMap::new());
        decide(nested.check, &nested_this, nested_input, &[])?;
        let nested_recorder = Recorder::default();
        (nested.apply)(&ApplyContext {
            this: &nested_this,
            input: nested_input,
            targets: &[],
            recorder: &nested_recorder,
        });
        // The nested input is what the outer `apply` passed: its values
        // are derived there, never the caller's own (design §4); and an
        // Operation written through reads nothing.
        let written = nested_recorder.finish()?.into_iter().map(|mut e| {
            if let Effect::Set { source, .. } | Effect::Action { source, .. } = &mut e {
                *source = Source::derived();
            }
            (*object, e)
        });
        nested_effects.extend(written);
    }
    effects.extend(nested_effects);
    Ok(effects)
}

/// The Objects `run` loaded with `read`: what its `apply` may have read.
fn readable<'a>(run: &'a Runnable, targets: &'a [Vec<Loaded>]) -> impl Iterator<Item = &'a Loaded> {
    run.targets
        .iter()
        .zip(targets)
        .filter(|(target, _)| target.has_read())
        .flat_map(|(_, objects)| objects)
}

/// `effect` with its claim held to the value it names: an input
/// field only when the value is the one the input has in that field (a
/// derived claim, held or not, stays derived), a read value only
/// when it is the attribute it names of an Object loaded with `read`, as
/// loaded. Anything else (a wrapper the app made up, around another value
/// or another Object) is derived: never cleaner than what was read.
// Refs: 0.3 R5.
fn held_to_its_value(
    effect: Effect,
    run: &Runnable,
    input: &InputValues,
    targets: &[Vec<Loaded>],
) -> Effect {
    match effect {
        Effect::Set {
            attr,
            value,
            source,
        } => {
            let holds = match source.claim() {
                Claim::Input { field } => {
                    matches!(input.get(field), Some(InputValue::Value(v)) if *v == value)
                }
                Claim::Read { object, attr: read } => readable(run, targets)
                    .any(|loaded| loaded.id == object && loaded.attrs.get(read) == Some(&value)),
                _ => false,
            };
            let source = if holds { source } else { Source::derived() };
            Effect::Set {
                attr,
                value,
                source,
            }
        }
        Effect::Action {
            object,
            action,
            delta,
            source,
        } => {
            // A delta is never an attribute as stored: only an input field
            // or derived.
            let holds = match source.claim() {
                Claim::Input { field } => match (input.get(field), delta) {
                    (Some(InputValue::MoneyDelta(d)), Delta::Money(m)) => *d == m,
                    (Some(InputValue::QtyDelta(d)), Delta::Qty(q)) => *d == q,
                    _ => false,
                },
                _ => false,
            };
            let source = if holds { source } else { Source::derived() };
            Effect::Action {
                object,
                action,
                delta,
                source,
            }
        }
        other => other,
    }
}

/// Runs a `check`: refused if it fails, or if it tries to write.
fn decide(
    check: Option<fn(&ApplyContext<'_>) -> bool>,
    this: &Loaded,
    input: &InputValues,
    targets: &[Vec<Loaded>],
) -> Result<(), ExecError> {
    let Some(check) = check else {
        return Ok(());
    };
    let recorder = Recorder::default();
    let passed = check(&ApplyContext {
        this,
        input,
        targets,
        recorder: &recorder,
    });
    if !recorder.finish()?.is_empty() {
        return Err(ExecError::CheckWrote);
    }
    if !passed {
        return Err(ExecError::CheckFailed);
    }
    Ok(())
}

/// Whether `effect`, recorded for `owner`, is allowed by the declarations:
/// on `self`, a typed write of a declared attribute; on a target, a mode it
/// declares (`<type>.<action>`, `<type>.<operation>`, `link(L)`,
/// `unlink(L)`); inside an Operation written through, only writes of its
/// own `self`'s attributes.
fn declared(
    run: &Runnable,
    targets: &[Vec<Loaded>],
    this: u128,
    effects: &[(u128, Effect)],
    owner: u128,
    effect: &Effect,
) -> bool {
    let fits_attr = |ty: &TypeMeta, attr: &str, value: &Value| {
        ty.attrs
            .iter()
            .any(|a| a.name == attr && aprumo::run::fits(value, a.ty))
    };
    let declares = |object: u128, wanted: &dyn Fn(&Mode) -> bool| {
        run.targets.iter().zip(targets).any(|(target, objects)| {
            objects.iter().any(|o| o.id == object) && target.modes.iter().any(wanted)
        })
    };
    if owner != this {
        // Inside a nested Operation: it has no targets, only its `self`.
        let Effect::Set { attr, value, .. } = effect else {
            return false;
        };
        return effects.iter().any(|(top, nested)| {
            *top == this
                && matches!(nested, Effect::Nested { object, run: inner, .. }
                    if *object == owner && fits_attr(inner.self_type, attr, value))
        });
    }
    match effect {
        Effect::Set { attr, value, .. } => fits_attr(run.self_type, attr, value),
        Effect::Action { object, action, .. } => declares(
            *object,
            &|m| matches!(m, Mode::Action { action: declared, .. } if declared == action),
        ),
        Effect::Nested {
            object, run: inner, ..
        } => declares(
            *object,
            &|m| matches!(m, Mode::Operation(declared) if declared.meta.name == inner.meta.name),
        ),
        Effect::Link { link, to } => declares(
            *to,
            &|m| matches!(m, Mode::Link(declared) if declared.name == link.name),
        ),
        Effect::Unlink { link, to } => declares(
            *to,
            &|m| matches!(m, Mode::Unlink(declared) if declared.name == link.name),
        ),
    }
}

/// Deletes the idempotency keys of `root` older than
/// [`IDEMPOTENCY_WINDOW`] (the base's own, of handler calls, older than
/// [`crate::worker::OUTBOX_RETENTION`]). Runs as `aprumo_shredder`: the app role cannot
/// delete them. Returns how many were deleted.
pub async fn sweep_idempotency(shredder: &mut Client, root: RootId) -> Result<u64, Error> {
    let window = f64::from(u32::try_from(IDEMPOTENCY_WINDOW.as_secs()).unwrap_or(u32::MAX));
    let retention =
        f64::from(u32::try_from(crate::worker::OUTBOX_RETENTION.as_secs()).unwrap_or(u32::MAX));
    let tx = begin_root(shredder, root).await?;
    // The base's keys (`aprumo/...`, a handler's calls) are kept as long as
    // the outbox keeps its finished rows (plan 0.3, RV-28).
    let deleted = tx
        .execute(
            "DELETE FROM aprumo.idempotency
             WHERE root = $1::text::uuid
               AND at < now() - make_interval(secs => CASE WHEN starts_with(key, $4::text)
                                                           THEN $3::float8 ELSE $2::float8 END)",
            &[
                &uuid_text(root.raw()),
                &window,
                &retention,
                &RESERVED_KEY_PREFIX,
            ],
        )
        .await?;
    tx.commit().await?;
    Ok(deleted)
}

/// Claims `once.key` for this call in the transaction. Returns the first
/// answer when the key was already used for the same call (same body, same
/// `self`); a repeated key for another call is refused. The key belongs to
/// the actor and to whom it acts for. A key still being used by a
/// concurrent call makes this one wait for it (the unique index), then
/// answer the same. Expired keys (older than [`IDEMPOTENCY_WINDOW`]) are
/// reused.
async fn claim(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    operation: &str,
    target: Option<u128>,
    once: Once<'_>,
) -> Result<Option<Outcome>, ExecError> {
    let printable = once.key.bytes().all(|b| (0x20..=0x7e).contains(&b));
    if once.key.is_empty() || once.key.len() > IDEMPOTENCY_KEY_MAX || !printable {
        return Err(ExecError::BadIdempotencyKey);
    }
    // The base's own keys (a handler's calls) live as long as the outbox
    // keeps its finished rows (plan 0.3, RV-28).
    let lives = if once.key.starts_with(RESERVED_KEY_PREFIX) {
        crate::worker::OUTBOX_RETENTION
    } else {
        IDEMPOTENCY_WINDOW
    };
    let window =
        f64::from(u32::try_from(lives.as_secs()).map_err(|_| ExecError::BadIdempotencyKey)?);
    let root_text = uuid_text(root.raw());
    let actor_id = uuid_text(actor.principal.id);
    let behalf = on_behalf_text(actor);
    let hash = once.body_hash.as_slice();
    let target = target.map(uuid_text);
    let claimed = tx
        .query_opt(
            "INSERT INTO aprumo.idempotency
                 (root, actor_kind, actor, on_behalf_of, operation, key, body_hash, target)
             VALUES ($1::text::uuid, $2, $3::text::uuid, $4, $5, $6, $7, $8::text::uuid)
             ON CONFLICT (root, actor_kind, actor, on_behalf_of, operation, key) DO UPDATE
                 SET body_hash = EXCLUDED.body_hash, target = EXCLUDED.target,
                     event = NULL, created = NULL, at = now()
                 WHERE aprumo.idempotency.at < now() - make_interval(secs => $9)
             RETURNING 1",
            &[
                &root_text,
                &actor.principal.kind.as_str(),
                &actor_id,
                &behalf,
                &operation,
                &once.key,
                &hash,
                &target,
                &window,
            ],
        )
        .await?;
    if claimed.is_some() {
        return Ok(None);
    }
    let row = tx
        .query_one(
            "SELECT body_hash, target::text, event, created::text FROM aprumo.idempotency
             WHERE root = $1::text::uuid AND actor_kind = $2 AND actor = $3::text::uuid
               AND on_behalf_of = $4 AND operation = $5 AND key = $6",
            &[
                &root_text,
                &actor.principal.kind.as_str(),
                &actor_id,
                &behalf,
                &operation,
                &once.key,
            ],
        )
        .await?;
    let stored: Vec<u8> = row.try_get(0)?;
    let stored_target: Option<String> = row.try_get(1)?;
    if stored != once.body_hash || stored_target != target {
        return Err(ExecError::IdempotencyMismatch);
    }
    let event: Option<i64> = row.try_get(2)?;
    let created: Option<String> = row.try_get(3)?;
    let event = event
        .and_then(|e| u64::try_from(e).ok())
        .ok_or(ExecError::IdempotencyMismatch)?;
    Ok(Some(Outcome {
        event,
        created: created.as_deref().and_then(parse_uuid),
    }))
}

/// Stores the answer of a call claimed with `once` (ids and status only).
async fn remember(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    operation: &str,
    once: Once<'_>,
    outcome: Outcome,
) -> Result<(), ExecError> {
    let event = i64::try_from(outcome.event).map_err(|_| ExecError::IdempotencyMismatch)?;
    tx.execute(
        "UPDATE aprumo.idempotency SET event = $7, created = $8::text::uuid
         WHERE root = $1::text::uuid AND actor_kind = $2 AND actor = $3::text::uuid
           AND on_behalf_of = $4 AND operation = $5 AND key = $6",
        &[
            &uuid_text(root.raw()),
            &actor.principal.kind.as_str(),
            &uuid_text(actor.principal.id),
            &on_behalf_text(actor),
            &operation,
            &once.key,
            &event,
            &outcome.created.map(uuid_text),
        ],
    )
    .await?;
    Ok(())
}

/// Whom an actor acts for, as stored with its idempotency keys.
fn on_behalf_text(actor: Actor) -> String {
    match actor.on_behalf_of {
        None => String::new(),
        Some(delegator) => format!("{}:{:032x}", delegator.kind_str(), delegator.id()),
    }
}

/// The human behind an actor: the person it acts for, or itself.
fn human_behind(actor: Actor) -> Principal {
    match actor.on_behalf_of {
        Some(Delegator::Person(id)) => Principal {
            kind: PrincipalKind::Person,
            id,
        },
        _ => actor.principal,
    }
}

/// The caller, when it is a Contact holding a grant on `object`: the
/// Contacts linked to it for the base forbid.
fn contact_link(scope: &Scope<'_, '_>, object: u128) -> BTreeSet<u128> {
    let principal = scope.caller.principal;
    let granted = scope.held.get(&object).is_some_and(|held| !held.is_empty());
    if principal.kind == PrincipalKind::Contact && granted {
        return BTreeSet::from([principal.id]);
    }
    BTreeSet::new()
}

/// For each of `ids`, the Object and its ancestors by `parent`, nearest
/// first, at most [`MAX_DEPTH`] each: one query for all.
async fn ancestors_of(
    tx: &Transaction<'_>,
    root: RootId,
    ids: &BTreeSet<u128>,
) -> Result<BTreeMap<u128, Vec<u128>>, ExecError> {
    let mut chains: BTreeMap<u128, Vec<u128>> = ids.iter().map(|id| (*id, Vec::new())).collect();
    if ids.is_empty() {
        return Ok(chains);
    }
    let depth = i32::try_from(MAX_DEPTH).map_err(|_| ExecError::TooDeep)?;
    let texts: Vec<String> = ids.iter().map(|id| uuid_text(*id)).collect();
    let rows = tx
        .query(
            "WITH RECURSIVE up (origin, id, parent, depth) AS (
                 SELECT id, id, parent, 1 FROM aprumo.objects
                 WHERE root = $1::text::uuid AND id = ANY($2::text[]::uuid[])
               UNION ALL
                 SELECT up.origin, o.id, o.parent, up.depth + 1 FROM aprumo.objects o
                 JOIN up ON o.root = $1::text::uuid AND o.id = up.parent
                 WHERE up.depth < $3
             )
             SELECT origin::text, id::text FROM up ORDER BY origin, depth",
            &[&uuid_text(root.raw()), &texts, &depth],
        )
        .await?;
    for row in &rows {
        let origin: String = row.try_get(0)?;
        let id: String = row.try_get(1)?;
        if let (Some(origin), Some(id)) = (parse_uuid(&origin), parse_uuid(&id))
            && let Some(chain) = chains.get_mut(&origin)
        {
            chain.push(id);
        }
    }
    Ok(chains)
}

/// The Object and its ancestors by `parent`, nearest first, at most
/// [`MAX_DEPTH`] of them. Empty when the Object is not stored (yet).
async fn ancestors(tx: &Transaction<'_>, root: RootId, id: u128) -> Result<Vec<u128>, ExecError> {
    let depth = i32::try_from(MAX_DEPTH).map_err(|_| ExecError::TooDeep)?;
    let rows = tx
        .query(
            "WITH RECURSIVE up (id, parent, depth) AS (
                 SELECT id, parent, 1 FROM aprumo.objects
                 WHERE root = $1::text::uuid AND id = $2::text::uuid
               UNION ALL
                 SELECT o.id, o.parent, up.depth + 1 FROM aprumo.objects o
                 JOIN up ON o.root = $1::text::uuid AND o.id = up.parent
                 WHERE up.depth < $3
             )
             SELECT id::text FROM up ORDER BY depth",
            &[&uuid_text(root.raw()), &uuid_text(id), &depth],
        )
        .await?;
    Ok(uuids(&rows))
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn strength() -> impl Strategy<Value = Strength> {
        prop_oneof![
            Just(Strength::KeyShare),
            Just(Strength::Share),
            Just(Strength::Update)
        ]
    }

    proptest! {
        /// Whatever the targets, locks go by id, each once, at the
        /// strongest strength asked for: two executions cannot take the
        /// same Objects in opposite orders.
        #[test]
        fn lock_order_is_canonical(requests in prop::collection::vec((0u128..20, strength()), 0..40)) {
            let order = lock_order(&requests);
            prop_assert!(order.windows(2).all(|w| w[0].0 < w[1].0));
            for (id, strength) in &order {
                let strongest = requests.iter().filter(|(i, _)| i == id).map(|(_, s)| *s).max();
                prop_assert_eq!(Some(*strength), strongest);
            }
            let ids: BTreeSet<u128> = requests.iter().map(|(id, _)| *id).collect();
            prop_assert_eq!(order.len(), ids.len());
            let mut reversed = requests.clone();
            reversed.reverse();
            prop_assert_eq!(lock_order(&reversed), order);
        }
    }
}

/// Where a page of a list starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListFrom {
    /// The first page.
    Start,
    /// After this row (the `next` of the page before). Only ever from a
    /// cursor the base sealed (`aprumo_axum::cursor`): an app that builds it
    /// from an id a client sent gives that client a position oracle over
    /// rows it cannot read.
    After(u128),
    /// The caller sent a cursor that was refused: the list answers
    /// `BadCursor`, but only after the `view` and the filters (a caller
    /// without `view` gets the same `Denied` whatever it sends).
    BadCursor,
}

/// A page of a read model's list.
// Refs: plan-leitura L2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// The rows the caller may see, in the declared order, each with the
    /// read model's `fields` only.
    pub rows: Vec<Loaded>,
    /// Where the next page starts (the last row examined), when more rows
    /// remain to examine.
    pub next: Option<u128>,
}

/// A row a list examines: its id, attributes and ancestor chain (from its
/// path, itself included).
struct Candidate {
    id: u128,
    attrs: Json,
    attr_meta: Option<Json>,
    chain: Vec<u128>,
}

/// The filters of a call, checked against the read model: declared, once
/// each, and in the canonical text of the attribute's stored value.
fn list_filters(
    model: &ReadModelMeta,
    meta: &TypeMeta,
    filters: &[(String, String)],
) -> Result<Vec<(&'static str, String)>, ExecError> {
    let mut out: Vec<(&'static str, String)> = Vec::with_capacity(filters.len());
    for (name, value) in filters {
        if value.len() > aprumo::decl::MAX_FILTER_VALUE_BYTES {
            return Err(ExecError::BadFilter);
        }
        let Some(declared) = model.filters.iter().find(|f| **f == name.as_str()) else {
            return Err(ExecError::BadFilter);
        };
        if out.iter().any(|(n, _)| n == declared) {
            return Err(ExecError::BadFilter);
        }
        // `scope: owner` shows rows without `read`: a filter on an attribute
        // it does not show would tell its value (the macro refuses it; a
        // hand-written `ReadModelMeta` is refused here).
        let owner = matches!(model.scope, ReadScope::Owner { .. });
        if owner && !model.fields.contains(declared) {
            return Err(ExecError::BadFilter);
        }
        let Some(attr) = meta.attrs.iter().find(|a| a.name == *declared) else {
            return Err(ExecError::BadFilter);
        };
        let canonical = match attr.ty {
            ValueType::Text => Some(value.clone()),
            ValueType::Bool if value == "true" || value == "false" => Some(value.clone()),
            ValueType::Int => aprumo::wire::canonical(value)
                .filter(|n| i64::try_from(*n).is_ok())
                .map(|n| n.to_string()),
            ValueType::Qty => aprumo::wire::canonical(value).map(|n| n.to_string()),
            _ => None,
        };
        let Some(canonical) = canonical else {
            return Err(ExecError::BadFilter);
        };
        out.push((declared, canonical));
    }
    Ok(out)
}

/// Whether a row's stored attributes equal each filter, as their canonical
/// text: a string as is (Int and Qty are stored as canonical text), a
/// boolean as `true` or `false`; a missing attribute matches nothing.
/// Called only after the row's decision, on purpose: filtering first would
/// spare evaluations, and the time saved would tell hidden values.
fn matches_filters(attrs: &Json, filters: &[(&'static str, String)]) -> bool {
    filters.iter().all(|(name, value)| match attrs.get(*name) {
        Some(Json::String(text)) => text == value,
        Some(Json::Bool(flag)) => flag.to_string() == *value,
        Some(Json::Number(number)) => number.to_string() == *value,
        _ => false,
    })
}

/// Where the rows of a page may be, for the SQL pre-filter (it may include
/// more than allowed, never less). Paths: `None` is everywhere, `Some` the
/// subtrees under them.
enum ListReach {
    /// `scope: read`: under the `view` paths and the `read` paths.
    Read {
        view: Option<Vec<String>>,
        read: Option<Vec<String>>,
    },
    /// `scope: owner(<Link>)`: owned by `holder` (through `link`) under the
    /// `own` paths, or under the `view` paths. The outer `None`: that
    /// action is not callable at all.
    Owner {
        link: &'static str,
        holder: u128,
        own: Option<Option<Vec<String>>>,
        view: Option<Option<Vec<String>>>,
    },
}

/// A caller acts only in the root it signed in to: anything else is
/// `Denied`, before any read.
fn same_root(root: RootId, caller: Caller) -> Result<(), ExecError> {
    if caller.root != root {
        return Err(ExecError::Denied);
    }
    Ok(())
}

/// The candidate rows of a page: of the read model's type, past `after` in
/// the declared order, where `reach` says they may (the filters apply
/// later, after the decision), at most `max_scan + 1` (the last one only
/// tells that more remain).
async fn list_candidates(
    tx: &Transaction<'_>,
    root: RootId,
    meta: &TypeMeta,
    model: &ReadModelMeta,
    after: Option<u128>,
    reach: &ListReach,
) -> Result<Vec<Candidate>, ExecError> {
    let type_name = meta.name.to_owned();
    let after = after.map(uuid_text);
    // The root besides RLS, as every other query of the executor.
    let root_text = uuid_text(root.raw());
    let limit = i64::from(model.max_scan) + 1;
    // The declared order; `after` is the last row of the page before.
    let (past, direction) = match model.order {
        ListOrder::IdAsc => (">", "ASC"),
        ListOrder::IdDesc => ("<", "DESC"),
        ListOrder::Dims => return Err(ExecError::NotFound),
    };
    let mut sql = format!(
        "SELECT id::text, attrs, path::text, attr_meta FROM aprumo.objects
         WHERE root = $3::text::uuid AND type = $1
           AND ($2::text IS NULL OR id {past} $2::text::uuid)"
    );
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&type_name, &after, &root_text];
    // `<@ ANY(...)`: the form the path's GiST index serves.
    let under = |n: usize| format!("path OPERATOR(aprumo.<@) ANY(${n}::text[]::aprumo.ltree[])");
    let (owner_link, owner) = match reach {
        ListReach::Owner { link, holder, .. } => (link.to_string(), uuid_text(*holder)),
        ListReach::Read { .. } => (String::new(), String::new()),
    };
    match reach {
        ListReach::Read { view, read } => {
            for paths in [view, read].into_iter().flatten() {
                sql.push_str(&format!(" AND {}", under(params.len() + 1)));
                params.push(paths);
            }
        }
        // Everywhere by `view`: no condition.
        ListReach::Owner {
            view: Some(None), ..
        } => {}
        ListReach::Owner { own, view, .. } => {
            let mut either = Vec::new();
            if let Some(own) = own {
                let mut owned = format!(
                    "EXISTS (SELECT 1 FROM aprumo.links l WHERE l.root = objects.root
                       AND l.type = ${} AND l.to_id = ${}::text::uuid AND l.from_id = objects.id)",
                    params.len() + 1,
                    params.len() + 2
                );
                params.push(&owner_link);
                params.push(&owner);
                if let Some(paths) = own {
                    owned.push_str(&format!(" AND {}", under(params.len() + 1)));
                    params.push(paths);
                }
                either.push(format!("({owned})"));
            }
            if let Some(Some(paths)) = view {
                either.push(under(params.len() + 1));
                params.push(paths);
            }
            match either.is_empty() {
                true => sql.push_str(" AND false"),
                false => sql.push_str(&format!(" AND ({})", either.join(" OR "))),
            }
        }
    }
    sql.push_str(&format!(
        " ORDER BY id {direction} LIMIT ${}",
        params.len() + 1
    ));
    params.push(&limit);
    let rows = tx.query(&sql, &params).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: String = row.try_get(0)?;
        let attrs: Json = row.try_get(1)?;
        let path: String = row.try_get(2)?;
        let attr_meta: Option<Json> = row.try_get(3)?;
        let Some(id) = parse_uuid(&id) else {
            continue;
        };
        let chain = path
            .split('.')
            .filter_map(|label| u128::from_str_radix(label, 16).ok())
            .collect();
        out.push(Candidate {
            id,
            attrs,
            attr_meta,
            chain,
        });
    }
    Ok(out)
}
