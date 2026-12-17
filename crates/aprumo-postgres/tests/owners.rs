//! Owners on Postgres 17 (plan-leitura L3): an Object has at most one
//! `cedar_attr: owner` Link of a kind, whoever writes it and however.

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Order {
        attrs: { note: Text },
        permissions: { read: reading, create: placing },
        ops: [place, assign, reassign],
    }}
    define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"),
    requires: [assign(from), reassign(from)] }

    define_operation! { place on Order, group: placing, creates: true,
        input: { note: Text max 50 },
        apply: |order, input| order.set_note(input.note.clone()),
    }
    define_operation! { assign on Order, group: managing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Seller) },
        apply: |_order, _input, who| who.link_seller(),
    }
    define_operation! { reassign on Order, group: managing,
        input: { from: Id, to: Id },
        uses: {
            from: input.from => reference + unlink(Seller),
            to: input.to => reference + link(Seller),
        },
        apply: |_order, _input, from, to| {
            from.unlink_seller();
            to.link_seller();
        },
    }

    define_role! { owner: [placing, managing, reading, admin] }

    catalog! {
        types: [Order],
        links: [Seller],
        operations: [order.place, order.assign, order.reassign],
        roles: [owner],
        read_models: [],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://issuer.example";
const ANA: Principal = person(0x300);
const BRUNO: Principal = person(0x301);
const CARLA: Principal = person(0x302);

const fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

fn caller(principal: Principal) -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(std::time::SystemTime::now()),
    }
}

/// Ana owns the root (with `policies`); Bruno and Carla exist with no role.
/// Returns the executor, a client and one order.
async fn root(db: &TestDb, policies: &str) -> Result<(Executor, Client, u128), Box<dyn Error>> {
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            ROOT_A,
            policies,
            ANA,
            "owner",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    let tx = begin_root(&mut client, ROOT_A).await?;
    for who in [BRUNO, CARLA] {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(who.id)],
        )
        .await?;
    }
    tx.commit().await?;
    let input = app::OrderPlaceInput {
        note: "first".into(),
    };
    let placed = executor
        .execute::<app::OrderPlace>(&mut client, ROOT_A, caller(ANA), None, &input)
        .await?;
    Ok((executor, client, placed.created.ok_or("no order")?))
}

async fn assign(
    executor: &Executor,
    client: &mut Client,
    order: u128,
    who: Principal,
) -> Result<(), ExecError> {
    let input = app::OrderAssignInput { who: Id(who.id) };
    executor
        .execute::<app::OrderAssign>(client, ROOT_A, caller(ANA), Some(order), &input)
        .await
        .map(|_| ())
}

async fn sellers(client: &mut Client, order: u128) -> Result<Vec<String>, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let rows = tx
        .query(
            "SELECT to_id::text FROM aprumo.links
             WHERE type = 'Seller' AND from_id = $1::text::uuid ORDER BY to_id",
            &[&common::uuid(order)],
        )
        .await?;
    tx.commit().await?;
    Ok(rows
        .iter()
        .map(|r| r.try_get(0))
        .collect::<Result<_, _>>()?)
}

#[test]
fn a_second_owner_link_is_the_generic_conflict() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, order) = root(&db, "").await?;
        assign(&executor, &mut client, order, BRUNO).await?;
        let second = assign(&executor, &mut client, order, CARLA).await;
        assert!(matches!(second, Err(ExecError::Conflict)), "{second:?}");
        assert_eq!(sellers(&mut client, order).await?, [common::uuid(BRUNO.id)]);
        db.drop().await
    })
}

#[test]
fn the_owner_changes_in_one_operation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, order) = root(&db, "").await?;
        assign(&executor, &mut client, order, BRUNO).await?;
        let input = app::OrderReassignInput {
            from: Id(BRUNO.id),
            to: Id(CARLA.id),
        };
        executor
            .execute::<app::OrderReassign>(&mut client, ROOT_A, caller(ANA), Some(order), &input)
            .await?;
        assert_eq!(sellers(&mut client, order).await?, [common::uuid(CARLA.id)]);
        db.drop().await
    })
}

#[test]
fn the_database_refuses_a_second_owner_slot() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, order) = root(&db, "").await?;
        assign(&executor, &mut client, order, BRUNO).await?;
        // Past the executor: the unique index still holds.
        let tx = begin_root(&mut client, ROOT_A).await?;
        let inserted = tx
            .execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid, true)",
                &[
                    &common::uuid(ROOT_A.raw()),
                    &common::uuid(aprumo_postgres::new_id()?),
                    &common::uuid(order),
                    &common::uuid(CARLA.id),
                ],
            )
            .await;
        let code = inserted
            .as_ref()
            .err()
            .and_then(|e| e.code())
            .map(|c| c.code().to_owned());
        assert_eq!(code.as_deref(), Some("23505"), "{inserted:?}");
        drop(tx);
        db.drop().await
    })
}

#[test]
fn two_owners_from_old_data_allow_nothing() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // The seller reads its order; nobody else (no role gives `reading`
        // to Bruno or Carla).
        let (executor, mut client, order) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"order.read", resource) when { resource has seller && resource.seller == principal };"#,
        )
        .await?;
        assign(&executor, &mut client, order, BRUNO).await?;
        assert!(
            executor
                .read(&mut client, ROOT_A, caller(BRUNO), "Order", order)
                .await
                .is_ok()
        );
        // A second owner from before the migration (no owner slot).
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(order),
                &common::uuid(CARLA.id),
            ],
        )
        .await?;
        tx.commit().await?;
        // Neither is the owner now: fail closed.
        for who in [BRUNO, CARLA] {
            let read = executor
                .read(&mut client, ROOT_A, caller(who), "Order", order)
                .await;
            assert!(matches!(read, Err(ExecError::NotFound)), "{read:?}");
        }
        // Nothing on the Object is allowed: no third owner joins them (the
        // generic 409 of a second owner is `a_second_owner_link_...`).
        let third = assign(&executor, &mut client, order, ANA).await;
        assert!(matches!(third, Err(ExecError::NotFound)), "{third:?}");
        db.drop().await
    })
}
