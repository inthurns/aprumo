//! Roots and their roles (design §7).
//!
//! A root is born with one `aprumo.Role` Object per default role
//! (`define_role!`), with an id that is stable per role name. Whoever holds
//! a role is linked to it by `aprumo.MemberOf: Role -> Principal`, where the
//! principal is, for now, an `aprumo.Principal` Object holding only its id
//! (until `define_actor!` gives actors their own type). Reading a
//! principal's roles takes the membership lock in shared mode; giving or
//! taking a role takes it exclusive (see `executor`).
//!
//! Every write here (roots, memberships, identities, delegations) is
//! crate-private: an app goes through the [`crate::executor::Executor`],
//! which checks step-up, `role_admin` and "do not escalate" first. What is
//! public only reads (or takes the membership lock).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aprumo::catalog::RoleDecl;
use aprumo::decl::name_key;
use aprumo::event::{Draft, DraftField, Origin};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use tokio_postgres::{Client, Transaction};

use crate::{Error, begin_root, chain, new_id, uuid_text};

/// An identity of a provider: issuer and subject, as in a verified token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity<'a> {
    /// Issuer (`iss`).
    pub iss: &'a str,
    /// Subject (`sub`).
    pub sub: &'a str,
}

/// The delegation Link: `Principal(person) -> Principal(agent)`, with the
/// groups and the end of validity in its attributes.
pub const DELEGATION: &str = "aprumo.Delegation";

/// What a person delegated to an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegation {
    /// The groups the agent may use (and the person must still hold).
    pub groups: BTreeSet<String>,
    /// Valid until then.
    pub until: SystemTime,
}

/// Type of the role Objects.
pub const ROLE_TYPE: &str = "aprumo.Role";
/// Type of the principal Objects (provisional).
pub const PRINCIPAL_TYPE: &str = "aprumo.Principal";
/// The membership Link: `Role -> Principal`.
pub const MEMBER_OF: &str = "aprumo.MemberOf";

/// Namespace of the advisory lock on a root's memberships:
/// `pg_advisory_xact_lock[_shared](MEMBERSHIP_LOCK, lock_id)`, with the
/// root's internal `lock_id` (two roots never share it).
pub const MEMBERSHIP_LOCK: i32 = 0x6170_0002;

/// The id of a role's Object: the same in every root for a given name.
pub const fn role_id(role: &str) -> u128 {
    ((name_key(role) as u128) << 64) | name_key("aprumo/role") as u128
}

/// The base's own principal, one per root with the same id in every root
/// (plan 0.3, RV-25): what a `system` handler acts as. It holds no role and
/// no grant; a handler's authority is computed from its `owner` each run.
pub const fn system_principal() -> Principal {
    Principal {
        kind: PrincipalKind::System,
        id: ((name_key("aprumo/system") as u128) << 64) | name_key("aprumo/principal") as u128,
    }
}

/// Makes sure the root has the [`system_principal`] Object (roots created
/// before 0.3 get it the first time a `system` handler runs there).
pub(crate) async fn ensure_system(tx: &Transaction<'_>, root: RootId) -> Result<(), Error> {
    ensure_principal(tx, root, system_principal()).await
}

/// Takes the root's membership lock: shared to read roles, exclusive to
/// give or take one. It is the first command of the transaction after
/// binding the root.
pub async fn lock_memberships(
    tx: &Transaction<'_>,
    root: RootId,
    exclusive: bool,
) -> Result<(), Error> {
    // A root that does not exist has nothing to lock (what follows finds
    // no roles in it).
    let sql = if exclusive {
        "SELECT pg_advisory_xact_lock($1, lock_id) FROM aprumo.roots WHERE id = $2::text::uuid"
    } else {
        "SELECT pg_advisory_xact_lock_shared($1, lock_id) FROM aprumo.roots WHERE id = $2::text::uuid"
    };
    tx.execute(sql, &[&MEMBERSHIP_LOCK, &uuid_text(root.raw())])
        .await?;
    Ok(())
}

/// The roles `principal` holds in the transaction's root.
pub async fn load(
    tx: &Transaction<'_>,
    root: RootId,
    principal: Principal,
) -> Result<Vec<String>, Error> {
    let rows = tx
        .query(
            "SELECT r.attrs ->> 'name'
             FROM aprumo.links l
             JOIN aprumo.objects r ON r.root = l.root AND r.id = l.from_id
             JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
             WHERE l.root = $1::text::uuid AND l.type = $2 AND l.to_id = $3::text::uuid
               AND r.type = $4 AND p.type = $5 AND p.attrs ->> 'kind' = $6",
            &[
                &uuid_text(root.raw()),
                &MEMBER_OF,
                &uuid_text(principal.id),
                &ROLE_TYPE,
                &PRINCIPAL_TYPE,
                &principal.kind.as_str(),
            ],
        )
        .await?;
    let roles: BTreeSet<String> = rows
        .iter()
        .filter_map(|row| row.try_get::<_, Option<String>>(0).ok().flatten())
        .collect();
    Ok(roles.into_iter().collect())
}

/// How many people hold any of `roles` in the root and can sign in (an
/// identity is linked to them): only they can give and take roles.
pub async fn holders(tx: &Transaction<'_>, root: RootId, roles: &[&str]) -> Result<i64, Error> {
    let names: Vec<String> = roles.iter().map(|r| (*r).to_owned()).collect();
    let count: i64 = tx
        .query_one(
            "SELECT count(DISTINCT l.to_id)
             FROM aprumo.links l
             JOIN aprumo.objects r ON r.root = l.root AND r.id = l.from_id
             JOIN aprumo.objects p ON p.root = l.root AND p.id = l.to_id
             WHERE l.root = $1::text::uuid AND l.type = $2 AND r.type = $3
               AND r.attrs ->> 'name' = ANY($4)
               AND p.type = $5 AND p.attrs ->> 'kind' = $6
               AND EXISTS (SELECT 1 FROM aprumo.identities i
                           WHERE i.root = l.root AND i.principal = l.to_id)",
            &[
                &uuid_text(root.raw()),
                &MEMBER_OF,
                &ROLE_TYPE,
                &names,
                &PRINCIPAL_TYPE,
                &PrincipalKind::Person.as_str(),
            ],
        )
        .await?
        .try_get(0)?;
    Ok(count)
}

/// Makes sure the principal has its Object in the root. An id already
/// standing for another kind (or for a non-principal Object) is refused.
pub(crate) async fn ensure_principal(
    tx: &Transaction<'_>,
    root: RootId,
    principal: Principal,
) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, $3, jsonb_build_object('kind', $4::text))
         ON CONFLICT (root, id) DO NOTHING",
        &[
            &uuid_text(root.raw()),
            &uuid_text(principal.id),
            &PRINCIPAL_TYPE,
            &principal.kind.as_str(),
        ],
    )
    .await?;
    let stored = tx
        .query_opt(
            "SELECT 1 FROM aprumo.objects
             WHERE root = $1::text::uuid AND id = $2::text::uuid AND type = $3 AND attrs ->> 'kind' = $4",
            &[
                &uuid_text(root.raw()),
                &uuid_text(principal.id),
                &PRINCIPAL_TYPE,
                &principal.kind.as_str(),
            ],
        )
        .await?;
    if stored.is_none() {
        return Err(Error::PrincipalKind);
    }
    Ok(())
}

/// Creates a root: its row with its policies (already checked by the
/// caller), one role Object per default role, and the first principal
/// holding `first_role`. A system step: the base runs it when an app signs
/// a new tenant up. `first` is (principal, role, identity); `firings` the
/// first firing of each `Tick` handler, scheduled in the same transaction.
pub(crate) async fn create_root(
    client: &mut Client,
    root: RootId,
    policies: &str,
    roles: &[RoleDecl],
    first: (Principal, &str, Identity<'_>),
    firings: &[(&'static str, i64)],
) -> Result<(), Error> {
    let (first, first_role, first_identity) = first;
    if !roles.iter().any(|r| r.name == first_role) {
        return Err(Error::NoSuchRole);
    }
    let tx = begin_root(client, root).await?;
    let root_text = uuid_text(root.raw());
    tx.execute(
        "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, $2)",
        &[&root_text, &policies],
    )
    .await?;
    // After the insert: the lock is keyed by the root's `lock_id`.
    lock_memberships(&tx, root, true).await?;
    for role in roles {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, $3, jsonb_build_object('name', $4::text))",
            &[
                &root_text,
                &uuid_text(role_id(role.name)),
                &ROLE_TYPE,
                &role.name,
            ],
        )
        .await?;
    }
    ensure_system(&tx, root).await?;
    // The root's one System principal (RV-25): the same that `system`
    // handlers act as.
    let system = Actor {
        principal: system_principal(),
        on_behalf_of: None,
    };
    let created = chain::append(
        &tx,
        root,
        structural_draft("aprumo.root.create", system, None, BTreeMap::new()),
    )
    .await?;
    link_member(&tx, root, system, created.header.seq, first_role, first).await?;
    add_identity(&tx, root, system, created.header.seq, first_identity, first).await?;
    // The `Tick`s of the catalog, from their first firing after now (D5).
    let ticks: Vec<&str> = firings.iter().map(|(name, _)| *name).collect();
    crate::executor::handler::seed_schedules(&tx, root, firings, &ticks).await?;

    tx.commit().await?;
    Ok(())
}

/// Links `principal` to `role` and records the Link's Event (caused by the
/// Operation Event `cause`). Returns false, writing nothing, when the
/// principal already holds the role.
pub(crate) async fn link_member(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    cause: u64,
    role: &str,
    principal: Principal,
) -> Result<bool, Error> {
    ensure_principal(tx, root, principal).await?;
    let link = new_id()?;
    let inserted = tx
        .execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid)
         ON CONFLICT (root, type, from_id, to_id) DO NOTHING",
            &[
                &uuid_text(root.raw()),
                &uuid_text(link),
                &MEMBER_OF,
                &uuid_text(role_id(role)),
                &uuid_text(principal.id),
            ],
        )
        .await?;
    if inserted == 0 {
        return Ok(false);
    }
    let fields = membership_fields(role, principal);
    chain::append(
        tx,
        root,
        structural_draft("aprumo.MemberOf.created", actor, Some(cause), fields),
    )
    .await?;
    Ok(true)
}

/// Removes the Link from `principal` to `role`, if any, and records it.
/// Returns whether there was one.
pub(crate) async fn unlink_member(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    cause: u64,
    role: &str,
    principal: Principal,
) -> Result<bool, Error> {
    let removed = tx
        .execute(
            "DELETE FROM aprumo.links
             WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid AND to_id = $4::text::uuid",
            &[&uuid_text(root.raw()), &MEMBER_OF, &uuid_text(role_id(role)), &uuid_text(principal.id)],
        )
        .await?;
    if removed == 0 {
        return Ok(false);
    }
    let fields = membership_fields(role, principal);
    chain::append(
        tx,
        root,
        structural_draft("aprumo.MemberOf.removed", actor, Some(cause), fields),
    )
    .await?;
    Ok(true)
}

/// The Event origin of what `actor` does.
pub fn origin_of(actor: Actor) -> Origin {
    match actor.principal.kind {
        PrincipalKind::Agent => Origin::ByAgent,
        PrincipalKind::System => Origin::System,
        _ => Origin::Direct,
    }
}

/// An Event of the base's own structure, with the actor as author of every
/// field.
pub(crate) fn structural_draft(
    kind: &str,
    actor: Actor,
    cause: Option<u64>,
    fields: BTreeMap<String, Vec<u8>>,
) -> Draft {
    let authors = BTreeSet::from([actor.principal]);
    Draft {
        kind: kind.to_owned(),
        actor,
        origin: origin_of(actor),
        cause,
        fields: fields
            .into_iter()
            .map(|(name, value)| {
                (
                    name,
                    DraftField {
                        value,
                        authors: authors.clone(),
                    },
                )
            })
            .collect(),
    }
}

fn membership_fields(role: &str, principal: Principal) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("role".to_string(), role.as_bytes().to_vec()),
        (
            "principal".to_string(),
            format!("{}:{:032x}", principal.kind.as_str(), principal.id).into_bytes(),
        ),
    ])
}

/// Whether some identity signs in as `principal`.
pub async fn has_identity(
    tx: &Transaction<'_>,
    root: RootId,
    principal: Principal,
) -> Result<bool, Error> {
    let row = tx
        .query_opt(
            "SELECT 1 FROM aprumo.identities i
             JOIN aprumo.objects p ON p.root = i.root AND p.id = i.principal
             WHERE i.root = $1::text::uuid AND i.principal = $2::text::uuid
               AND p.type = $3 AND p.attrs ->> 'kind' = $4
             LIMIT 1",
            &[
                &uuid_text(root.raw()),
                &uuid_text(principal.id),
                &PRINCIPAL_TYPE,
                &principal.kind.as_str(),
            ],
        )
        .await?;
    Ok(row.is_some())
}

/// Whether `principal` has its Object in the root (of its kind).
pub async fn principal_exists(
    tx: &Transaction<'_>,
    root: RootId,
    principal: Principal,
) -> Result<bool, Error> {
    let row = tx
        .query_opt(
            "SELECT 1 FROM aprumo.objects
             WHERE root = $1::text::uuid AND id = $2::text::uuid AND type = $3 AND attrs ->> 'kind' = $4",
            &[&uuid_text(root.raw()), &uuid_text(principal.id), &PRINCIPAL_TYPE, &principal.kind.as_str()],
        )
        .await?;
    Ok(row.is_some())
}

/// The principal an identity is linked to in the root, if any.
pub async fn identity(
    tx: &Transaction<'_>,
    root: RootId,
    identity: Identity<'_>,
) -> Result<Option<Principal>, Error> {
    let row = tx
        .query_opt(
            "SELECT p.attrs ->> 'kind', p.id::text FROM aprumo.identities i
             JOIN aprumo.objects p ON p.root = i.root AND p.id = i.principal
             WHERE i.root = $1::text::uuid AND i.iss = $2 AND i.sub = $3 AND p.type = $4",
            &[
                &uuid_text(root.raw()),
                &identity.iss,
                &identity.sub,
                &PRINCIPAL_TYPE,
            ],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let kind: Option<String> = row.try_get(0)?;
    let id: String = row.try_get(1)?;
    let kind = kind.as_deref().and_then(PrincipalKind::parse);
    Ok(kind
        .zip(crate::parse_uuid(&id))
        .map(|(kind, id)| Principal { kind, id }))
}

/// Links `identity` to `principal`. Returns false, writing nothing, when
/// the identity is already linked (to anyone).
pub(crate) async fn add_identity(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    cause: u64,
    identity: Identity<'_>,
    principal: Principal,
) -> Result<bool, Error> {
    let inserted = tx
        .execute(
            "INSERT INTO aprumo.identities (root, iss, sub, principal)
             VALUES ($1::text::uuid, $2, $3, $4::text::uuid)
             ON CONFLICT (root, iss, sub) DO NOTHING",
            &[
                &uuid_text(root.raw()),
                &identity.iss,
                &identity.sub,
                &uuid_text(principal.id),
            ],
        )
        .await?;
    if inserted == 0 {
        return Ok(false);
    }
    let fields = identity_fields(identity, principal);
    chain::append(
        tx,
        root,
        structural_draft("aprumo.Identity.created", actor, Some(cause), fields),
    )
    .await?;
    Ok(true)
}

/// Unlinks `identity`, returning whom it was linked to.
pub(crate) async fn remove_identity(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    cause: u64,
    identity: Identity<'_>,
) -> Result<Option<Principal>, Error> {
    let Some(principal) = self::identity(tx, root, identity).await? else {
        return Ok(None);
    };
    tx.execute(
        "DELETE FROM aprumo.identities WHERE root = $1::text::uuid AND iss = $2 AND sub = $3",
        &[&uuid_text(root.raw()), &identity.iss, &identity.sub],
    )
    .await?;
    let fields = identity_fields(identity, principal);
    chain::append(
        tx,
        root,
        structural_draft("aprumo.Identity.removed", actor, Some(cause), fields),
    )
    .await?;
    Ok(Some(principal))
}

fn identity_fields(identity: Identity<'_>, principal: Principal) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("iss".to_string(), identity.iss.as_bytes().to_vec()),
        ("sub".to_string(), identity.sub.as_bytes().to_vec()),
        (
            "principal".to_string(),
            format!("{}:{:032x}", principal.kind.as_str(), principal.id).into_bytes(),
        ),
    ])
}

/// What `person` delegated to `agent`, if anything (expired or not).
pub async fn delegation(
    tx: &Transaction<'_>,
    root: RootId,
    person: Principal,
    agent: Principal,
) -> Result<Option<Delegation>, Error> {
    let row = tx
        .query_opt(
            "SELECT l.attrs FROM aprumo.links l
             JOIN aprumo.objects f ON f.root = l.root AND f.id = l.from_id
             JOIN aprumo.objects t ON t.root = l.root AND t.id = l.to_id
             WHERE l.root = $1::text::uuid AND l.type = $2
               AND l.from_id = $3::text::uuid AND l.to_id = $4::text::uuid
               AND f.type = $5 AND f.attrs ->> 'kind' = $6
               AND t.type = $5 AND t.attrs ->> 'kind' = $7",
            &[
                &uuid_text(root.raw()),
                &DELEGATION,
                &uuid_text(person.id),
                &uuid_text(agent.id),
                &PRINCIPAL_TYPE,
                &person.kind.as_str(),
                &agent.kind.as_str(),
            ],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let attrs: serde_json::Value = row.try_get(0)?;
    let groups = attrs
        .get("groups")
        .and_then(serde_json::Value::as_array)
        .map(|groups| {
            groups
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let until = attrs
        .get("until")
        .and_then(serde_json::Value::as_str)
        .and_then(|secs| secs.parse::<u64>().ok())
        .map(|secs| UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap_or(UNIX_EPOCH);
    Ok(Some(Delegation { groups, until }))
}

/// Records (or replaces) what `person` delegates to `agent`.
pub(crate) async fn set_delegation(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    cause: u64,
    person: Principal,
    agent: Principal,
    delegation: &Delegation,
) -> Result<(), Error> {
    ensure_principal(tx, root, person).await?;
    let until = delegation
        .until
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Randomness)?
        .as_secs()
        .to_string();
    let attrs = serde_json::json!({ "groups": delegation.groups, "until": until });
    tx.execute(
        "INSERT INTO aprumo.links (root, id, type, from_id, to_id, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid, $6)
         ON CONFLICT (root, type, from_id, to_id) DO UPDATE SET attrs = EXCLUDED.attrs",
        &[
            &uuid_text(root.raw()),
            &uuid_text(new_id()?),
            &DELEGATION,
            &uuid_text(person.id),
            &uuid_text(agent.id),
            &attrs,
        ],
    )
    .await?;
    let groups: Vec<&str> = delegation.groups.iter().map(String::as_str).collect();
    let fields = BTreeMap::from([
        (
            "agent".to_string(),
            format!("{}:{:032x}", agent.kind.as_str(), agent.id).into_bytes(),
        ),
        ("groups".to_string(), groups.join(",").into_bytes()),
        ("until".to_string(), until.into_bytes()),
    ]);
    chain::append(
        tx,
        root,
        structural_draft("aprumo.Delegation.created", actor, Some(cause), fields),
    )
    .await?;
    Ok(())
}

/// Removes what `person` delegated to `agent`. Returns whether there was a
/// delegation.
/// The people who delegated to `agent`.
pub(crate) async fn delegators_of(
    tx: &Transaction<'_>,
    root: RootId,
    agent: Principal,
) -> Result<Vec<Principal>, Error> {
    let rows = tx
        .query(
            "SELECT l.from_id::text FROM aprumo.links l
             JOIN aprumo.objects f ON f.root = l.root AND f.id = l.from_id
             WHERE l.root = $1::text::uuid AND l.type = $2 AND l.to_id = $3::text::uuid
               AND f.type = $4 AND f.attrs ->> 'kind' = $5
             ORDER BY l.from_id",
            &[
                &uuid_text(root.raw()),
                &DELEGATION,
                &uuid_text(agent.id),
                &PRINCIPAL_TYPE,
                &PrincipalKind::Person.as_str(),
            ],
        )
        .await?;
    let mut people = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: String = row.try_get(0)?;
        if let Some(id) = crate::parse_uuid(&id) {
            people.push(Principal {
                kind: PrincipalKind::Person,
                id,
            });
        }
    }
    Ok(people)
}

pub(crate) async fn remove_delegation(
    tx: &Transaction<'_>,
    root: RootId,
    actor: Actor,
    cause: u64,
    person: Principal,
    agent: Principal,
) -> Result<bool, Error> {
    let removed = tx
        .execute(
            "DELETE FROM aprumo.links
             WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid AND to_id = $4::text::uuid",
            &[&uuid_text(root.raw()), &DELEGATION, &uuid_text(person.id), &uuid_text(agent.id)],
        )
        .await?;
    if removed == 0 {
        return Ok(false);
    }
    let fields = BTreeMap::from([(
        "agent".to_string(),
        format!("{}:{:032x}", agent.kind.as_str(), agent.id).into_bytes(),
    )]);
    chain::append(
        tx,
        root,
        structural_draft("aprumo.Delegation.removed", actor, Some(cause), fields),
    )
    .await?;
    Ok(true)
}
