//! Grants on Postgres 17: a `grant(...)` Link gives its groups on the
//! subtree of its `from` (by `parent`), to whom it points; roles still count
//! in the whole root (design §3.2, plan M4c).

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, MAX_DEPTH};
use common::{ROOT_A, Role, TestDb, TestResult, run, sqlstate};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Folder {
        attrs: { name: Text, body: Text init "" },
        parent: Folder,
        permissions: { read: editing, reference: editing, create: editing },
        ops: [nest, write, share, unshare, peek],
    }}
    define_link! { Share: Folder -> Person, grant(editing) }
    define_link! { Peek: Folder -> Person, grant(editing), reshare: false }
    define_link! { Tag: Folder -> Folder, ref }

    define_operation! { nest on Folder, group: editing, creates: true,
        input: { name: Text max 50, parent: Id },
        uses: { parent: input.parent => create },
    }
    define_operation! { write on Folder, group: editing,
        input: { body: Text max 200 },
        apply: |folder, input| folder.set_body(input.body.clone()),
    }
    define_operation! { share on Folder, group: editing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Share) },
        apply: |_folder, _input, who| who.link_share(),
    }
    define_operation! { unshare on Folder, group: editing,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Share) },
        apply: |_folder, _input, who| who.unlink_share(),
    }
    define_operation! { peek on Folder, group: editing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Peek) },
        apply: |_folder, _input, who| who.link_peek(),
    }
    define_role! { owner: [editing, admin] }

    catalog! {
        types: [Folder],
        links: [Share, Peek, Tag],
        operations: [folder.nest, folder.write, folder.share, folder.unshare, folder.peek],
        roles: [owner],
        role_admin: admin,
    }
}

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
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(std::time::SystemTime::now()),
    }
}

/// Ana owns the root; Bruno and Carla are people of it with no role.
/// Returns the executor, a client and a top folder.
async fn folders(db: &TestDb) -> Result<(Executor, Client, u128), Box<dyn Error>> {
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(&mut client, ROOT_A, "", ANA, "owner")
        .await?;
    // Bruno and Carla are people of the root, with no role.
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
    let top = seed_folder(&mut client, None).await?;
    Ok((executor, client, top))
}

/// A folder written straight to storage (a top folder has no parent to
/// create it under).
async fn seed_folder(client: &mut Client, parent: Option<u128>) -> Result<u128, Box<dyn Error>> {
    let id = aprumo_postgres::new_id()?;
    let tx = begin_root(client, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'Folder', $3::text::uuid,
                 '{\"name\": \"seeded\", \"body\": \"\"}')",
        &[
            &common::uuid(ROOT_A.raw()),
            &common::uuid(id),
            &parent.map(common::uuid),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

async fn nest(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    parent: u128,
) -> Result<u128, ExecError> {
    let input = app::FolderNestInput {
        name: "folder".into(),
        parent: Id(parent),
    };
    let nested = executor
        .execute::<app::FolderNest>(client, ROOT_A, caller(who), None, &input)
        .await?;
    nested.created.ok_or(ExecError::Conflict)
}

async fn write(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    folder: u128,
) -> Result<(), ExecError> {
    let input = app::FolderWriteInput { body: "hi".into() };
    executor
        .execute::<app::FolderWrite>(client, ROOT_A, caller(who), Some(folder), &input)
        .await
        .map(|_| ())
}

async fn share(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    folder: u128,
    to: Principal,
) -> Result<(), ExecError> {
    let input = app::FolderShareInput { who: Id(to.id) };
    executor
        .execute::<app::FolderShare>(client, ROOT_A, caller(who), Some(folder), &input)
        .await
        .map(|_| ())
}

async fn unshare(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    folder: u128,
    to: Principal,
) -> Result<(), ExecError> {
    let input = app::FolderUnshareInput { who: Id(to.id) };
    executor
        .execute::<app::FolderUnshare>(client, ROOT_A, caller(who), Some(folder), &input)
        .await
        .map(|_| ())
}

#[test]
fn a_grant_counts_in_its_subtree_only() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
        let a1 = nest(&executor, &mut client, ANA, a).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;

        // On A, below A, and on a folder Bruno creates under A.
        write(&executor, &mut client, BRUNO, a).await?;
        write(&executor, &mut client, BRUNO, a1).await?;
        let mine = nest(&executor, &mut client, BRUNO, a1).await?;
        write(&executor, &mut client, BRUNO, mine).await?;
        // Not on a sibling, not above, not creating outside.
        for outside in [b, top] {
            let refused = write(&executor, &mut client, BRUNO, outside).await;
            assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        }
        let refused = nest(&executor, &mut client, BRUNO, b).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn a_ref_link_does_not_carry_a_grant() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, gen_random_uuid(), 'Tag', $2::text::uuid, $3::text::uuid)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(a),
                &common::uuid(b),
            ],
        )
        .await?;
        tx.commit().await?;
        let refused = write(&executor, &mut client, BRUNO, b).await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn a_revoked_grant_stops_at_the_next_operation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        write(&executor, &mut client, BRUNO, a).await?;
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        let refused = write(&executor, &mut client, BRUNO, a).await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn grants_are_given_on_only_where_held() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
        let a1 = nest(&executor, &mut client, ANA, a).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;

        // Inside his subtree Bruno shares on; outside he cannot.
        share(&executor, &mut client, BRUNO, a1, CARLA).await?;
        write(&executor, &mut client, CARLA, a1).await?;
        let refused = share(&executor, &mut client, BRUNO, b, CARLA).await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");

        // Revoking Bruno does not cascade: Carla keeps what he gave her.
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        write(&executor, &mut client, CARLA, a1).await?;

        // Carla may renounce her own grant.
        unshare(&executor, &mut client, CARLA, a1, CARLA).await?;
        let refused = write(&executor, &mut client, CARLA, a1).await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn reshare_false_stops_giving_on() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let a1 = nest(&executor, &mut client, ANA, a).await?;
        let input = app::FolderPeekInput { who: Id(BRUNO.id) };
        executor
            .execute::<app::FolderPeek>(&mut client, ROOT_A, caller(ANA), Some(a), &input)
            .await?;
        // Bruno may work in A (the Peek grant gives `editing`)...
        write(&executor, &mut client, BRUNO, a1).await?;
        // ...but not give `editing` on: Peek is `reshare: false`.
        let refused = share(&executor, &mut client, BRUNO, a1, CARLA).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn a_child_deeper_than_the_ceiling_is_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        // A chain of MAX_DEPTH folders, the top one included.
        let mut deepest = top;
        for _ in 1..MAX_DEPTH {
            deepest = seed_folder(&mut client, Some(deepest)).await?;
        }
        let refused = nest(&executor, &mut client, ANA, deepest).await;
        assert!(matches!(refused, Err(ExecError::TooDeep)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn a_parent_never_changes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        let moved = tx
            .execute(
                "UPDATE aprumo.objects SET parent = $2::text::uuid WHERE id = $1::text::uuid",
                &[&common::uuid(b), &common::uuid(a)],
            )
            .await;
        let error = moved.err().ok_or("an Object moved")?;
        assert_eq!(sqlstate(&error), Some("AP005"));
        db.drop().await
    })
}
