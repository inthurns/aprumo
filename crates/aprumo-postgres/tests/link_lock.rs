//! The executor locks the `from` of every Link it writes for writing
//! (plan 0.4, C2a1; D-0178, D-0206, D-0218): creating or removing a Link
//! bumps the `from`'s `objects.version`, and two executions that held it
//! in share mode would each wait for the other to bump it.
//!
//! Deterministic: a third connection holds the two `to`s, so both
//! executions reach the lock on their `to` before either writes; only then
//! is it released. With the `from` locked in share mode both get there
//! holding it, and one of them dies of a deadlock (40P01); locked for
//! writing, the second one waits on the `from` and both finish.

mod common;

use std::error::Error;
use std::time::Duration;

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, Executor};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run, uuid};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Doc {
        attrs: { name: Text },
        permissions: { read: editing, reference: editing },
        ops: [tag],
    }}
    define_link! { Tag: Doc -> Doc, ref }

    define_operation! { tag on Doc, group: editing,
        input: { other: Id },
        uses: { other: input.other => reference + link(Tag) },
        apply: |_doc, _input, other| other.link_tag(),
    }
    define_role! { owner: [editing, admin] }

    catalog! {
        types: [Doc],
        links: [Tag],
        operations: [doc.tag],
        roles: [owner],
        role_admin: admin,
    }
}

const ANA: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x300,
};

fn caller() -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal: ANA,
            on_behalf_of: None,
        },
        step_up_at: None,
    }
}

/// A Doc written straight to storage; ids grow with time (UUIDv7), so
/// each one made later locks after the earlier ones.
async fn seed_doc(client: &mut Client) -> Result<u128, Box<dyn Error>> {
    let id = aprumo_postgres::new_id()?;
    let tx = begin_root(client, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'Doc', '{\"name\": \"doc\"}')",
        &[&uuid(ROOT_A.raw()), &uuid(id)],
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

async fn backend(client: &Client) -> Result<i32, Box<dyn Error>> {
    Ok(client
        .query_one("SELECT pg_backend_pid()", &[])
        .await?
        .try_get(0)?)
}

/// Polls until every backend in `pids` waits on a lock (at most two
/// seconds; no fixed sleep stands in for the order).
async fn until_waiting(admin: &Client, pids: &[i32]) -> Result<(), String> {
    for _ in 0..400 {
        let waiting: i64 = admin
            .query_one(
                "SELECT count(DISTINCT pid) FROM pg_locks WHERE pid = ANY($1) AND NOT granted",
                &[&pids],
            )
            .await
            .map_err(|e| e.to_string())?
            .try_get(0)
            .map_err(|e| e.to_string())?;
        if usize::try_from(waiting).ok() == Some(pids.len()) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err(format!("{pids:?} never all waited"))
}

#[test]
fn link_from_lock_two_links_from_one_object_never_deadlock() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
        let mut client = db.connect_as(Role::App).await?;
        executor
            .create_root(
                &mut client,
                ROOT_A,
                "",
                ANA,
                "owner",
                Identity {
                    iss: "https://idp.example",
                    sub: "ana",
                },
            )
            .await?;
        let from = seed_doc(&mut client).await?;
        let first_to = seed_doc(&mut client).await?;
        let second_to = seed_doc(&mut client).await?;
        let mut a = db.connect_as(Role::App).await?;
        let mut b = db.connect_as(Role::App).await?;
        let pids = [backend(&a).await?, backend(&b).await?];
        // The third connection holds both `to`s for writing.
        let mut admin = db.connect_as(Role::Admin).await?;
        let watcher = db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE id = ANY($1::text[]::uuid[]) FOR UPDATE",
            &[&vec![uuid(first_to), uuid(second_to)]],
        )
        .await?;
        let tag = |to: u128| app::DocTagInput { other: Id(to) };
        let (first_input, second_input) = (tag(first_to), tag(second_to));
        let first =
            executor.execute::<app::DocTag>(&mut a, ROOT_A, caller(), Some(from), &first_input);
        let second =
            executor.execute::<app::DocTag>(&mut b, ROOT_A, caller(), Some(from), &second_input);
        let release = async {
            let waited = until_waiting(&watcher, &pids).await;
            let released = hold.commit().await.map_err(|e| e.to_string());
            waited.and(released)
        };
        let (first, second, released) = tokio::join!(first, second, release);
        released?;
        assert!(first.is_ok(), "{first:?}");
        assert!(second.is_ok(), "{second:?}");
        // Both Links count at the `from`.
        let tx = begin_root(&mut client, ROOT_A).await?;
        let version: Option<i64> = tx
            .query_one(
                "SELECT version FROM aprumo.objects WHERE id = $1::text::uuid",
                &[&uuid(from)],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(version, Some(2));
        db.drop().await
    })
}
