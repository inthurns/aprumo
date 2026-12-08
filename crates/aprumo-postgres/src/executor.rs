//! The executor: runs one Operation, in a fixed order, in one transaction.
//!
//! Read [`Executor::run`] top to bottom; each numbered step is the plan's
//! (M4b):
//!
//! 1. Open the root's transaction (the membership lock first).
//! 2. Authorize the Operation on an existing `self`, with the roles read
//!    from `member_of` and the grants on its ancestors.
//! 3. Resolve the `uses` paths.
//! 4. Lock everything read or written, and the ancestors of each (whose
//!    grants count), in canonical `(root, id)` order.
//! 5. Authorize the Operation again on the locked `self` (or, creating, on
//!    the new Object under its parent), and each mode of each target.
//! 6. Run `check`.
//! 7. Run `apply` (and the Operations written through) to get the effects.
//! 8. Apply the effects; check invariants, uniqueness, the write ceiling
//!    and, for a new Object, `<type>.create` on it.
//! 9. Write state and Events, then commit.
//!
//! Failures on a target (missing, of another type, not authorized, breaking
//! an invariant the actor cannot read) all come out as the same
//! [`ExecError::Conflict`], so they cannot be told apart from "does not
//! exist" (design §12).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime};

use aprumo::authz::{self, Authorizer, Decision, Gift, Request, RootPolicies};
use aprumo::catalog::{Catalog, CatalogError, CedarAttr, LinkEnd, LinkKind, LinkSide};
use aprumo::decl::{
    Declarations, Direction, Init, LinkMeta, ShadowedLink, TypeMeta, ValueType, holds,
};
use aprumo::event::{Draft, DraftField};
use aprumo::id::RootId;
use aprumo::money::{Currency, Money, MoneyError, Qty};
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::{
    ApplyContext, ApplyError, Delta, Effect, Input, InputError, InputValue, InputValues, Loaded,
    Mode, Operation, Origin, PathStep, Recorder, Runnable, Target, Value,
};
use serde_json::Value as Json;
use tokio_postgres::{Client, Transaction};

use crate::{Error, begin_root, chain, new_id, parse_uuid, roles, uuid_text};

/// Most Objects and Links one execution may write (design §4).
pub const MAX_WRITES: usize = 500;

/// Most Objects one execution may reach and lock through its `uses`
/// paths (targets and the Objects the paths go through).
pub const MAX_READS: usize = 1_000;

/// Most Objects on a chain of `parent`, the Object included. Creating a
/// child deeper than this is refused; grants are read along the chain.
pub const MAX_DEPTH: usize = 16;

/// How recent a step-up must be for a `sensitive` Operation.
pub const STEP_UP_WINDOW: Duration = Duration::from_secs(5 * 60);

/// Namespace of the advisory locks that serialize `unique` checks:
/// `pg_advisory_xact_lock(UNIQUE_LOCK, hashtext(type/attrs/values))`.
const UNIQUE_LOCK: i32 = 0x6170_0003;

/// Who calls, as the authentication layer established it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The actor (and on whose behalf).
    pub actor: Actor,
    /// When the human behind the actor last stepped up, if ever.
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
    /// The actor may not create this Object, or give or take this role. (On
    /// an existing Object a refusal is [`ExecError::Conflict`].)
    #[error("not allowed")]
    Denied,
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

/// Runs Operations of one app.
pub struct Executor {
    declarations: Declarations,
    catalog: Catalog,
    authorizer: Authorizer,
}

/// An Object as read: type and attributes.
struct Row {
    type_name: String,
    attrs: BTreeMap<String, Value>,
}

/// What authorization needs inside one execution.
struct Scope<'a, 't> {
    tx: &'a Transaction<'t>,
    root: RootId,
    caller: authz::Caller,
    policies: RootPolicies,
    /// Grants the caller holds on each Object (from it or its ancestors).
    held: BTreeMap<u128, Vec<GrantHeld>>,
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
    pub fn new(declarations: Declarations, catalog: Catalog) -> Result<Self, StartError> {
        declarations.check_links()?;
        let authorizer = Authorizer::new(catalog.clone())?;
        Ok(Self {
            declarations,
            catalog,
            authorizer,
        })
    }

    /// The catalog this executor runs.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Creates a root with its policies, its default roles, and `first`
    /// holding `first_role` (a system step).
    pub async fn create_root(
        &self,
        client: &mut Client,
        root: RootId,
        policies: &str,
        first: Principal,
        first_role: &str,
    ) -> Result<(), StartError> {
        self.authorizer.root_policies(root, policies)?;
        roles::create_root(
            client,
            root,
            policies,
            &self.catalog.roles,
            first,
            first_role,
        )
        .await?;
        Ok(())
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
        let values = input.values()?;
        self.run(client, root, caller, this, &O::RUN, values).await
    }

    async fn run(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        this: Option<u128>,
        run: &'static Runnable,
        input: InputValues,
    ) -> Result<Outcome, ExecError> {
        let principal = caller.actor.principal;
        let self_type = run.self_type;
        let gives_membership =
            run.targets.iter().flat_map(|t| t.modes).any(
                |m| matches!(m, Mode::Link(l) | Mode::Unlink(l) if l.kind == LinkKind::MemberOf),
            );

        // 1. Open the root's transaction; the membership lock comes first
        //    (exclusive when this Operation gives or takes a membership).
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, gives_membership).await?;
        let policies = self.policies(&tx, root).await?;

        // 2. Authorize the Operation on an existing `self` as it is now, with
        //    the roles read from member_of and the grants on its ancestors.
        //    Step 5 repeats it on the locked `self`. A refusal is the generic
        //    conflict, like a missing `self`. A new Object is authorized in
        //    step 5, once its parent is known (grants come from there).
        let roles = roles::load(&tx, root, principal).await?;
        let mut scope = Scope {
            tx: &tx,
            root,
            caller: authz::Caller {
                principal,
                root,
                roles,
            },
            policies,
            held: BTreeMap::new(),
        };
        let draft_self = match (run.creates, this) {
            (true, None) => Loaded {
                id: new_id()?,
                attrs: initial_attrs(self_type, &input)?,
            },
            (false, Some(id)) => {
                let row = self
                    .read_row(&tx, root, id, None)
                    .await?
                    .ok_or(ExecError::Conflict)?;
                if row.type_name != self_type.name {
                    return Err(ExecError::Conflict);
                }
                Loaded {
                    id,
                    attrs: row.attrs,
                }
            }
            _ => return Err(ExecError::Conflict),
        };
        let context = cedar_context(&self.catalog, run.meta.name, &input);
        if !run.creates {
            let ancestry = ancestors(&tx, root, draft_self.id).await?;
            let held = self.grants_on(&tx, root, principal, &ancestry).await?;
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
                return Err(ExecError::Conflict);
            }
        }

        // 3. Resolve the uses paths: the Objects each reaches, and the
        //    Objects it goes through (whose Links or children it follows).
        let mut resolved: Vec<Resolved> = Vec::with_capacity(run.targets.len());
        for target in run.targets {
            resolved.push(
                resolve(
                    &tx,
                    root,
                    target,
                    &draft_self,
                    run.creates,
                    principal,
                    &input,
                )
                .await?,
            );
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
        for id in authorized {
            let chain = ancestors(&tx, root, id).await?;
            requests.extend(chain.iter().skip(1).map(|a| (*a, Strength::Share)));
            chains.insert(id, chain);
        }
        let order = lock_order(&requests);
        if order.len() > MAX_READS {
            return Err(ExecError::TooManyReads);
        }
        let mut rows: BTreeMap<u128, Row> = BTreeMap::new();
        for (id, strength) in order {
            let row = self
                .read_row(&tx, root, id, Some(strength))
                .await?
                .ok_or(ExecError::Conflict)?;
            rows.insert(id, row);
        }
        for (target, found) in run.targets.iter().zip(&resolved) {
            let again = resolve(
                &tx,
                root,
                target,
                &draft_self,
                run.creates,
                principal,
                &input,
            )
            .await?;
            if again != *found {
                return Err(ExecError::Conflict);
            }
        }
        for (id, chain) in &chains {
            let held = self.grants_on(&tx, root, principal, chain).await?;
            scope.held.insert(*id, held);
        }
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
                });
            }
            targets.push(loaded);
        }
        let this_loaded = match rows.get(&draft_self.id) {
            Some(row) => Loaded {
                id: draft_self.id,
                attrs: row.attrs.clone(),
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
            let held = self.grants_on(&tx, root, principal, &chain).await?;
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
            return Err(ExecError::Conflict);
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

        // 6. Run check. It only decides: anything it records is refused.
        if let Some(check) = run.check {
            let check_recorder = Recorder::default();
            let check_cx = ApplyContext {
                this: &this_loaded,
                input: &input,
                targets: &targets,
                recorder: &check_recorder,
            };
            let passed = check(&check_cx);
            if !check_recorder.finish()?.is_empty() {
                return Err(ExecError::CheckWrote);
            }
            if !passed {
                return Err(ExecError::CheckFailed);
            }
        }
        let recorder = Recorder::default();
        let cx = ApplyContext {
            this: &this_loaded,
            input: &input,
            targets: &targets,
            recorder: &recorder,
        };

        // 7. Run apply, then each Operation written through, on its own
        //    `self` (it has no targets of its own). Effects are kept with
        //    the Object they belong to.
        (run.apply)(&cx);
        let mut effects: Vec<(u128, Effect)> = recorder
            .finish()?
            .into_iter()
            .map(|e| (this_loaded.id, e))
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
            let row = rows.get(object).ok_or(ExecError::Conflict)?;
            let nested_this = Loaded {
                id: *object,
                attrs: row.attrs.clone(),
            };
            if let Some(check) = nested.check {
                let check_recorder = Recorder::default();
                let check_cx = ApplyContext {
                    this: &nested_this,
                    input: nested_input,
                    targets: &[],
                    recorder: &check_recorder,
                };
                let passed = check(&check_cx);
                if !check_recorder.finish()?.is_empty() {
                    return Err(ExecError::CheckWrote);
                }
                if !passed {
                    return Err(ExecError::CheckFailed);
                }
            }
            let nested_recorder = Recorder::default();
            let nested_cx = ApplyContext {
                this: &nested_this,
                input: nested_input,
                targets: &[],
                recorder: &nested_recorder,
            };
            (nested.apply)(&nested_cx);
            nested_effects.extend(nested_recorder.finish()?.into_iter().map(|e| (*object, e)));
        }
        effects.extend(nested_effects);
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
        let mut links: Vec<LinkWrite> = Vec::new();
        for (owner, effect) in &effects {
            match effect {
                Effect::Action {
                    object,
                    action,
                    delta,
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
                    changed.entry(*object).or_default().insert(action);
                    changed_attrs
                        .entry(*object)
                        .or_default()
                        .insert(action_meta.attr);
                }
                Effect::Set { attr, value } => {
                    let (_, attrs) = state.get_mut(owner).ok_or(ExecError::Conflict)?;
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
        // A Link with `cedar_attr` gives authority: `role(...)` never points
        // at the human behind the actor; anything else pointing at another
        // principal follows "do not escalate" (design §3.2).
        for write in &links {
            if !self.cedar_attr_allowed(&scope, caller.actor, write)
                || !self.grant_allowed(&scope, caller.actor, write)
            {
                return Err(ExecError::Denied);
            }
        }
        // The new Object is authorized before anything about it (its
        // invariants, its unique values) is told to the actor.
        if let Some(id) = created {
            let (_, attrs) = state.get(&id).ok_or(ExecError::Conflict)?;
            let new_object = Loaded {
                id,
                attrs: attrs.clone(),
            };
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
        self.check_unique(&tx, root, &written, &state).await?;
        // 9. Write state and Events, then commit.
        let root_text = uuid_text(root.raw());
        if let Some(id) = created {
            let (_, attrs) = state.get(&id).ok_or(ExecError::Conflict)?;
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5)",
                &[
                    &root_text,
                    &uuid_text(id),
                    &self_type.name,
                    &parent.map(uuid_text),
                    &attrs_json(attrs),
                ],
            )
            .await?;
        }
        for id in written.iter().filter(|id| Some(**id) != created) {
            let (_, attrs) = state.get(id).ok_or(ExecError::Conflict)?;
            tx.execute(
                "UPDATE aprumo.objects SET attrs = $3 WHERE root = $1::text::uuid AND id = $2::text::uuid",
                &[&root_text, &uuid_text(*id), &attrs_json(attrs)],
            )
            .await?;
        }
        // A Link exists at most once: creating one that exists, or removing
        // one that does not, is the generic conflict.
        for write in &links {
            if write.create {
                let inserted = tx
                    .execute(
                        "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                     VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid)
                     ON CONFLICT (root, type, from_id, to_id) DO NOTHING",
                        &[
                            &root_text,
                            &uuid_text(new_id()?),
                            &write.link.name,
                            &uuid_text(write.from),
                            &uuid_text(write.to),
                        ],
                    )
                    .await?;
                if inserted == 0 {
                    return Err(ExecError::Conflict);
                }
                continue;
            }
            let removed = tx.execute(
                "DELETE FROM aprumo.links
                 WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid AND to_id = $4::text::uuid",
                &[&root_text, &write.link.name, &uuid_text(write.from), &uuid_text(write.to)],
            )
            .await?;
            if removed == 0 {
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
        let operation = chain::append(
            &tx,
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
            chain::append(
                &tx,
                root,
                Draft {
                    kind,
                    actor,
                    origin,
                    cause,
                    fields,
                },
            )
            .await?;
        }
        for write in &links {
            let what = if write.create { "created" } else { "removed" };
            let fields = BTreeMap::from([
                ("from".to_owned(), field(uuid_text(write.from).into_bytes())),
                ("to".to_owned(), field(uuid_text(write.to).into_bytes())),
            ]);
            let kind = format!("{}.{what}", write.link.name);
            chain::append(
                &tx,
                root,
                Draft {
                    kind,
                    actor,
                    origin,
                    cause,
                    fields,
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(Outcome {
            event: operation.header.seq,
            created,
        })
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
        let admin_roles: Vec<&str> = self
            .catalog
            .roles
            .iter()
            .filter(|r| r.groups.contains(&role_admin))
            .map(|r| r.name)
            .collect();
        if !give && roles::holders(&tx, root, &admin_roles).await? == 0 {
            return Err(ExecError::Conflict);
        }
        tx.commit().await?;
        Ok(seq)
    }

    /// The root's policies, merged with the base ones. Unparseable policies
    /// deny everything.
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
            .map_err(|_| ExecError::Denied)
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

    /// Whether creating or removing `write` respects its `cedar_attr`:
    /// `owner(...)` may point at oneself, `role(...)` never; pointing at
    /// someone else needs the groups the attribute unlocks (`may_give`).
    /// Removing one's own is always allowed.
    fn cedar_attr_allowed(&self, scope: &Scope<'_, '_>, actor: Actor, write: &LinkWrite) -> bool {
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
        // An agent acting for a role has no human behind it: it never
        // creates or removes these Links (a human of the role confirms a
        // draft instead).
        if matches!(actor.on_behalf_of, Some(Delegator::Role(_))) {
            return false;
        }
        let target = Principal { kind, id: write.to };
        let is_self = target == human_behind(actor) || target == actor.principal;
        match (write.create, cedar_attr, is_self) {
            (true, CedarAttr::Role(_), true) => false,
            (_, CedarAttr::Owner(_), true) | (false, _, true) => true,
            _ => self
                .authorizer
                .may_give(
                    &scope.caller.roles,
                    &Gift::CedarAttr(cedar_attr.name()),
                    &scope.policies,
                )
                .is_ok(),
        }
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
        let renouncing = !write.create && Principal { kind, id: write.to } == human_behind(actor);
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
            by_role.contains(group)
                || on_x
                    .into_iter()
                    .flatten()
                    .any(|h| h.group == *group && h.reshare)
        })
    }

    /// Groups `principal` holds through grant Links from the Objects of
    /// `chain` (an Object and its ancestors).
    async fn grants_on(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        principal: Principal,
        chain: &[u128],
    ) -> Result<Vec<GrantHeld>, ExecError> {
        if chain.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = chain.iter().map(|id| uuid_text(*id)).collect();
        let rows = tx
            .query(
                "SELECT l.type, l.from_id::text FROM aprumo.links l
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
            let Some(at) = parse_uuid(&from) else {
                continue;
            };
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
            let rows = scope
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
                .await?;
            let stored = rows
                .iter()
                .filter_map(|row| row.try_get::<_, String>(0).ok())
                .filter_map(|id| parse_uuid(&id));
            let added = new_links
                .iter()
                .filter(|(name, _)| *name == link.name)
                .map(|(_, to)| *to);
            let principals: BTreeSet<Principal> = stored
                .chain(added)
                .map(|id| Principal { kind, id })
                .collect();
            let value = match cedar_attr {
                // An owner is one principal; two or none leave the
                // attribute out, and a policy that needs it fails closed.
                CedarAttr::Owner(_) if principals.len() == 1 => match principals.first() {
                    Some(p) => authz::Value::Principal(*p),
                    None => continue,
                },
                CedarAttr::Owner(_) => continue,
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
            context,
        };
        Ok(matches!(
            self.authorizer.authorize(&request, &scope.policies),
            Decision::Allow(_)
        ))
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
            "SELECT type, attrs FROM aprumo.objects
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
        Ok(Some(Row { type_name, attrs }))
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
        for lock_key in keys.keys() {
            tx.execute(
                "SELECT pg_advisory_xact_lock($1, hashtext($2))",
                &[&UNIQUE_LOCK, lock_key],
            )
            .await?;
        }
        let root_text = uuid_text(root.raw());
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
                     WHERE root = $1::text::uuid AND parent = ANY($2::text[]::uuid[]) AND type = $3",
                    &[&root_text, &current, type_name],
                )
                .await?
            }
            PathStep::Links(link) => {
                tx.query(
                    "SELECT to_id::text FROM aprumo.links
                     WHERE root = $1::text::uuid AND from_id = ANY($2::text[]::uuid[]) AND type = $3",
                    &[&root_text, &current, &link.name],
                )
                .await?
            }
        };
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
fn target_strength(modes: &[Mode]) -> Strength {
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
        let Effect::Set { attr, value } = effect else {
            return false;
        };
        return effects.iter().any(|(top, nested)| {
            *top == this
                && matches!(nested, Effect::Nested { object, run: inner, .. }
                    if *object == owner && fits_attr(inner.self_type, attr, value))
        });
    }
    match effect {
        Effect::Set { attr, value } => fits_attr(run.self_type, attr, value),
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
