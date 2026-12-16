//! Lists of a read model on Postgres 17 (plan-leitura L2): calling needs
//! `<name>.view`, each row `<type>.read`; a `view` from a grant lists the
//! grant's subtree only; pages never pass their ceilings.

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::{Id, Value};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, Page};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

mod app {
    use aprumo::{
        catalog, define_link, define_operation, define_read_model, define_role, define_type,
    };

    define_type! { Folder {
        attrs: { name: Text, open: Bool access init false },
        parent: Folder,
        permissions: { read: reading, reference: reading, create: making },
        ops: [nest, show, lend, recall],
    }}
    // A `view` of the list on a subtree; a `read` on a subtree.
    define_link! { Viewer: Folder -> Person, grant(listing), requires: [] }
    define_link! { Reader: Folder -> Person, grant(reading), requires: [] }

    define_operation! { nest on Folder, group: making, creates: true,
        input: { name: Text max 50, parent: Id },
        uses: { parent: input.parent => create },
    }
    define_operation! { show on Folder, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Viewer) },
        apply: |_folder, _input, who| who.link_viewer(),
    }
    define_operation! { lend on Folder, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Reader) },
        apply: |_folder, _input, who| who.link_reader(),
    }
    define_operation! { recall on Folder, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Reader) },
        apply: |_folder, _input, who| who.unlink_reader(),
    }
    define_read_model! { folders on Folder, group: listing,
    fields: [name], filters: [name], max_page: 3, max_scan: 6 }

    define_role! { owner: [making, granting, listing, reading, admin] }
    define_role! { lister: [listing] }
    define_role! { reader: [reading] }

    catalog! {
        types: [Folder],
        links: [Viewer, Reader],
        operations: [folder.nest, folder.show, folder.lend, folder.recall],
        roles: [owner, lister, reader],
        read_models: [folders],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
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

/// Ana owns the root (with `policies`); Bruno and Carla exist with no role.
/// Returns the executor, a client and a top folder.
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
    let top = aprumo_postgres::new_id()?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'Folder', '{\"name\": \"top\", \"open\": false}')",
        &[&common::uuid(ROOT_A.raw()), &common::uuid(top)],
    )
    .await?;
    tx.commit().await?;
    Ok((executor, client, top))
}

async fn nest(
    executor: &Executor,
    client: &mut Client,
    parent: u128,
    name: &str,
) -> Result<u128, Box<dyn Error>> {
    let input = app::FolderNestInput {
        name: name.into(),
        parent: Id(parent),
    };
    let made = executor
        .execute::<app::FolderNest>(client, ROOT_A, caller(ANA), None, &input)
        .await?;
    Ok(made.created.ok_or("no folder")?)
}

async fn grant_view(
    executor: &Executor,
    client: &mut Client,
    on: u128,
    who: Principal,
) -> TestResult {
    let input = app::FolderShowInput { who: Id(who.id) };
    executor
        .execute::<app::FolderShow>(client, ROOT_A, caller(ANA), Some(on), &input)
        .await?;
    Ok(())
}

async fn grant_read(
    executor: &Executor,
    client: &mut Client,
    on: u128,
    who: Principal,
) -> TestResult {
    let input = app::FolderLendInput { who: Id(who.id) };
    executor
        .execute::<app::FolderLend>(client, ROOT_A, caller(ANA), Some(on), &input)
        .await?;
    Ok(())
}

async fn give(executor: &Executor, client: &mut Client, role: &str, who: Principal) -> TestResult {
    executor
        .give_role(client, ROOT_A, caller(ANA), role, who)
        .await?;
    Ok(())
}

/// One page, as `who`.
async fn page(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    filters: &[(&str, &str)],
    after: Option<u128>,
) -> Result<Page, ExecError> {
    let filters: Vec<(String, String)> = filters
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    executor
        .list(client, ROOT_A, caller(who), "folders", &filters, after)
        .await
}

/// Every page, as `who`: the ids of the rows, in order.
async fn all(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    filters: &[(&str, &str)],
) -> Result<(Vec<u128>, usize), Box<dyn Error>> {
    let mut ids = Vec::new();
    let mut pages = 0;
    let mut after = None;
    loop {
        let got = page(executor, client, who, filters, after).await?;
        pages += 1;
        assert!(got.rows.len() <= 3, "a page passed max_page");
        ids.extend(got.rows.iter().map(|r| r.id));
        match got.next {
            Some(next) => after = Some(next),
            None => return Ok((ids, pages)),
        }
    }
}

#[test]
fn without_view_a_list_is_refused_the_same_way_whatever_is_asked() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        nest(&executor, &mut client, top, "a").await?;
        // Bruno reads every folder but may not view the list.
        give(&executor, &mut client, "reader", BRUNO).await?;
        let refusals = [
            page(&executor, &mut client, BRUNO, &[], None).await,
            page(&executor, &mut client, BRUNO, &[("name", "a")], None).await,
            page(&executor, &mut client, BRUNO, &[("nope", "x")], None).await,
            page(&executor, &mut client, BRUNO, &[], Some(top)).await,
            page(&executor, &mut client, CARLA, &[], None).await,
        ];
        for refused in &refusals {
            assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        }
        db.drop().await
    })
}

#[test]
fn with_view_and_no_read_a_list_is_empty() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        nest(&executor, &mut client, top, "a").await?;
        give(&executor, &mut client, "lister", BRUNO).await?;
        let (ids, _) = all(&executor, &mut client, BRUNO, &[]).await?;
        assert!(ids.is_empty(), "{ids:?}");
        db.drop().await
    })
}

#[test]
fn a_view_granted_on_a_subtree_lists_that_subtree_only() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        let a = nest(&executor, &mut client, top, "a").await?;
        let a1 = nest(&executor, &mut client, a, "a1").await?;
        let b = nest(&executor, &mut client, top, "b").await?;
        nest(&executor, &mut client, b, "b1").await?;
        // Bruno reads everything by his role; his `view` is on A only.
        give(&executor, &mut client, "reader", BRUNO).await?;
        grant_view(&executor, &mut client, a, BRUNO).await?;
        let (ids, _) = all(&executor, &mut client, BRUNO, &[]).await?;
        let mut expected = vec![a, a1];
        expected.sort_unstable();
        assert_eq!(ids, expected);
        db.drop().await
    })
}

#[test]
fn pages_cover_every_readable_row_once_in_order() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        let mut made = vec![top];
        for n in 0..8 {
            made.push(nest(&executor, &mut client, top, &format!("f{n}")).await?);
        }
        made.sort_unstable();
        let (ids, pages) = all(&executor, &mut client, ANA, &[]).await?;
        assert_eq!(ids, made);
        assert!(pages >= 3, "{pages}");
        db.drop().await
    })
}

#[test]
fn a_read_revoked_between_pages_drops_the_rest() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        let a = nest(&executor, &mut client, top, "a").await?;
        for n in 0..5 {
            nest(&executor, &mut client, a, &format!("a{n}")).await?;
        }
        give(&executor, &mut client, "lister", CARLA).await?;
        grant_read(&executor, &mut client, a, CARLA).await?;
        let first = page(&executor, &mut client, CARLA, &[], None).await?;
        assert_eq!(first.rows.len(), 3);
        let input = app::FolderRecallInput { who: Id(CARLA.id) };
        executor
            .execute::<app::FolderRecall>(&mut client, ROOT_A, caller(ANA), Some(a), &input)
            .await?;
        let second = page(&executor, &mut client, CARLA, &[], first.next).await?;
        assert!(second.rows.is_empty(), "{:?}", second.rows);
        db.drop().await
    })
}

#[test]
fn an_unreadable_crowd_never_passes_the_scan_ceiling() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // Anyone reads an open folder: the policy makes every row a
        // candidate, and Cedar refuses the closed ones row by row.
        let (executor, mut client, top) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#,
        )
        .await?;
        for n in 0..20 {
            nest(&executor, &mut client, top, &format!("closed{n}")).await?;
        }
        let open = nest(&executor, &mut client, top, "open").await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{open}', 'true') WHERE id = $1::text::uuid",
            &[&common::uuid(open)],
        )
        .await?;
        tx.commit().await?;
        give(&executor, &mut client, "lister", BRUNO).await?;
        // Each page examines at most 6 rows: 22 rows take at least 4 pages,
        // and only the open folder comes out.
        let (ids, pages) = all(&executor, &mut client, BRUNO, &[]).await?;
        assert_eq!(ids, vec![open]);
        assert!(pages >= 4, "{pages}");
        db.drop().await
    })
}

#[test]
fn filters_are_equalities_on_declared_attributes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        let b = nest(&executor, &mut client, top, "b").await?;
        nest(&executor, &mut client, top, "c").await?;
        let (ids, _) = all(&executor, &mut client, ANA, &[("name", "b")]).await?;
        assert_eq!(ids, vec![b]);
        // Not a declared filter, or twice: refused as input.
        let undeclared = page(&executor, &mut client, ANA, &[("open", "true")], None).await;
        assert!(
            matches!(undeclared, Err(ExecError::BadFilter)),
            "{undeclared:?}"
        );
        let twice = page(
            &executor,
            &mut client,
            ANA,
            &[("name", "b"), ("name", "c")],
            None,
        )
        .await;
        assert!(matches!(twice, Err(ExecError::BadFilter)), "{twice:?}");
        // The rows carry their attributes.
        let first = page(&executor, &mut client, ANA, &[("name", "b")], None).await?;
        assert_eq!(
            first.rows[0].attrs.get("name"),
            Some(&Value::Text("b".into()))
        );
        db.drop().await
    })
}
