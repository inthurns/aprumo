//! Roots and their roles (design §7).
//!
//! A root is born with one `aprumo.Role` Object per default role
//! (`define_role!`), with an id that is stable per role name. Whoever holds
//! a role is linked to it by `aprumo.MemberOf: Role -> Principal`, where the
//! principal is, for now, an `aprumo.Principal` Object holding only its id
//! (until `define_actor!` gives actors their own type). Reading a
//! principal's roles takes the membership lock in shared mode; giving or
//! taking a role takes it exclusive (see `executor`).

use std::collections::{BTreeMap, BTreeSet};

use aprumo::catalog::RoleDecl;
use aprumo::decl::name_key;
use aprumo::event::{Draft, DraftField, Origin};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use tokio_postgres::{Client, Transaction};

use crate::{Error, begin_root, chain, new_id, uuid_text};

/// Type of the role Objects.
pub const ROLE_TYPE: &str = "aprumo.Role";
/// Type of the principal Objects (provisional).
pub const PRINCIPAL_TYPE: &str = "aprumo.Principal";
/// The membership Link: `Role -> Principal`.
pub const MEMBER_OF: &str = "aprumo.MemberOf";

/// Namespace of the advisory lock on a root's memberships:
/// `pg_advisory_xact_lock[_shared](MEMBERSHIP_LOCK, hashtext(root))`.
pub const MEMBERSHIP_LOCK: i32 = 0x6170_0002;

/// The id of a role's Object: the same in every root for a given name.
pub const fn role_id(role: &str) -> u128 {
    ((name_key(role) as u128) << 64) | name_key("aprumo/role") as u128
}

/// Takes the root's membership lock: shared to read roles, exclusive to
/// give or take one. It is the first command of the transaction after
/// binding the root.
pub async fn lock_memberships(
    tx: &Transaction<'_>,
    root: RootId,
    exclusive: bool,
) -> Result<(), Error> {
    let sql = if exclusive {
        "SELECT pg_advisory_xact_lock($1, hashtext($2))"
    } else {
        "SELECT pg_advisory_xact_lock_shared($1, hashtext($2))"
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

/// How many people hold any of `roles` in the root (only people give and
/// take roles, so only they count).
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
               AND p.type = $5 AND p.attrs ->> 'kind' = $6",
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
pub async fn ensure_principal(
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
/// a new tenant up.
pub async fn create_root(
    client: &mut Client,
    root: RootId,
    policies: &str,
    roles: &[RoleDecl],
    first: Principal,
    first_role: &str,
) -> Result<(), Error> {
    if !roles.iter().any(|r| r.name == first_role) {
        return Err(Error::NoSuchRole);
    }
    let tx = begin_root(client, root).await?;
    lock_memberships(&tx, root, true).await?;
    let root_text = uuid_text(root.raw());
    tx.execute(
        "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, $2)",
        &[&root_text, &policies],
    )
    .await?;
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
    let system = Actor {
        principal: Principal {
            kind: PrincipalKind::System,
            id: 0,
        },
        on_behalf_of: None,
    };
    let created = chain::append(
        &tx,
        root,
        structural_draft("aprumo.root.create", system, None, BTreeMap::new()),
    )
    .await?;
    link_member(&tx, root, system, created.header.seq, first_role, first).await?;

    tx.commit().await?;
    Ok(())
}

/// Links `principal` to `role` and records the Link's Event (caused by the
/// Operation Event `cause`). Returns false, writing nothing, when the
/// principal already holds the role.
pub async fn link_member(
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
pub async fn unlink_member(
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
pub fn structural_draft(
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
