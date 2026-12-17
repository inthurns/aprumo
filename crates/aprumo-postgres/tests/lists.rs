//! Lists of a read model on Postgres 17 (plan-leitura L2): calling needs
//! `<name>.view`, each row `<type>.read`; a `view` from a grant lists the
//! grant's subtree only; pages never pass their ceilings.

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::{Id, Value};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, ListFrom, Page};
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
    // A `cedar_attr` Link: every row authorized reads it (the scan-ceiling
    // perf test).
    define_link! { Keeper: Folder -> Person, ref, cedar_attr: owner("keeper"), requires: [] }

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
    define_read_model! { folders on Folder, scope: read, order: id_asc, callers: [Person], agents: allow, group: listing,
    fields: [name], filters: [name], max_page: 3, max_scan: 6 }
    // Newest first, never for agents; the same group of views (G3).
    define_read_model! { newest on Folder, scope: read, order: id_desc, callers: [Person], agents: never, group: listing,
    fields: [name], filters: [], max_page: 3, max_scan: 6 }
    // At the scan ceiling (the perf test).
    define_read_model! { crowd on Folder, scope: read, order: id_asc, callers: [Person], agents: never, group: crowding,
    fields: [name], filters: [], max_page: 200, max_scan: 2000 }

    define_role! { owner: [making, granting, listing, reading, admin, crowding] }
    define_role! { lister: [listing, crowding] }
    define_role! { reader: [reading] }

    catalog! {
        types: [Folder],
        links: [Viewer, Reader, Keeper],
        operations: [folder.nest, folder.show, folder.lend, folder.recall],
        roles: [owner, lister, reader],
        read_models: [folders, crowd, newest],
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
    caller_in(ROOT_A, principal)
}

/// `principal` signed in to `root`.
fn caller_in(root: aprumo::id::RootId, principal: Principal) -> Caller {
    Caller {
        root,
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
    let from = after.map_or(ListFrom::Start, ListFrom::After);
    executor
        .list(client, ROOT_A, caller(who), "folders", &filters, from)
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
            executor
                .list(
                    &mut client,
                    ROOT_A,
                    caller(BRUNO),
                    "folders",
                    &[],
                    ListFrom::BadCursor,
                )
                .await,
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
        // The rows carry the read model's `fields`, nothing else (`open`
        // is an attribute of Folder, not a field of `folders`): the
        // executor's answer is the same rules without HTTP.
        let first = page(&executor, &mut client, ANA, &[("name", "b")], None).await?;
        assert_eq!(
            first.rows[0].attrs.get("name"),
            Some(&Value::Text("b".into()))
        );
        let keys: Vec<&str> = first.rows[0].attrs.keys().map(String::as_str).collect();
        assert_eq!(keys, vec!["name"]);
        db.drop().await
    })
}

// --- Equivalence: the list is exactly what the rules allow -----------------

/// Cases of the equivalence property in every test run.
const QUICK_CASES: u32 = 200;

/// Cases in the `perf` CI job (plan-leitura L2: at least 2,000).
const FULL_CASES: u32 = 2_000;

/// A random root: folders (each under an earlier one or at the top, open or
/// not, kept by Bruno, Carla or nobody), grants of `view` (Viewer) and
/// `read` (Reader) to Bruno or Carla, their roles, which root policies hold,
/// what each person delegates to an agent, and a filter on one name.
#[derive(Clone, Debug)]
struct Case {
    folders: Vec<(Option<usize>, bool)>,
    /// Per folder: its keeper (a `cedar_attr: owner` Link), if any.
    keepers: Vec<Option<usize>>,
    viewers: Vec<(usize, usize)>,
    readers: Vec<(usize, usize)>,
    /// Per person: (lister, reader).
    roles: [(bool, bool); 2],
    /// (permit read when open, permit view when open, forbid read when open).
    policies: (bool, bool, bool),
    /// (permit read to the keeper, forbid view to the keeper).
    keeper_policies: (bool, bool),
    /// Per person: which of its role groups (listing, reading) it delegates
    /// to its agent; none delegated, no agent.
    delegations: [(bool, bool); 2],
    /// A filter `name = f<i>`, if any.
    filter: Option<usize>,
}

fn case() -> impl proptest::strategy::Strategy<Value = Case> {
    use proptest::prelude::*;
    use proptest::sample::Index;
    let folders = prop::collection::vec((any::<Index>(), any::<bool>(), 0..3usize), 1..=10);
    let grants = || prop::collection::vec((any::<Index>(), 0..2usize), 0..4);
    (
        folders,
        grants(),
        grants(),
        any::<[(bool, bool); 2]>(),
        any::<(bool, bool, bool)>(),
        (
            any::<(bool, bool)>(),
            any::<[(bool, bool); 2]>(),
            prop::option::of(any::<Index>()),
        ),
    )
        .prop_map(
            |(raw, viewers, readers, roles, policies, (keeper_policies, wanted, filter))| {
                let folders: Vec<(Option<usize>, bool)> = raw
                    .iter()
                    .enumerate()
                    .map(|(i, (parent, open, _))| {
                        let k = parent.index(i + 1);
                        ((k > 0).then(|| k - 1), *open)
                    })
                    .collect();
                let keepers = raw.iter().map(|(_, _, k)| (*k < 2).then_some(*k)).collect();
                let n = folders.len();
                // Only groups the person holds by a role can be delegated.
                let delegations = [0, 1].map(|p| {
                    let (lister, reader) = roles[p];
                    (wanted[p].0 && lister, wanted[p].1 && reader)
                });
                let pick =
                    |g: Vec<(Index, usize)>| g.into_iter().map(|(f, p)| (f.index(n), p)).collect();
                Case {
                    folders,
                    keepers,
                    viewers: pick(viewers),
                    readers: pick(readers),
                    roles,
                    policies,
                    keeper_policies,
                    delegations,
                    filter: filter.map(|f| f.index(n)),
                }
            },
        )
}

impl Case {
    fn policies_text(&self) -> String {
        let (read, view, forbid) = self.policies;
        let mut text = String::new();
        if read {
            text.push_str(r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#);
        }
        if view {
            text.push_str(r#"permit(principal, action == Aprumo::Action::"folders.view", resource) when { resource.open };"#);
        }
        if forbid {
            text.push_str(r#"forbid(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#);
        }
        let (keeper_reads, keeper_blind) = self.keeper_policies;
        if keeper_reads {
            text.push_str(r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource has keeper && resource.keeper == principal };"#);
        }
        if keeper_blind {
            text.push_str(r#"forbid(principal, action == Aprumo::Action::"folders.view", resource) when { resource has keeper && resource.keeper == principal };"#);
        }
        text
    }

    /// Folder `i` and its ancestors.
    fn chain(&self, mut i: usize) -> Vec<usize> {
        let mut out = vec![i];
        while let Some(parent) = self.folders[i].0 {
            out.push(parent);
            i = parent;
        }
        out
    }

    fn granted(&self, grants: &[(usize, usize)], person: usize, folder: usize) -> bool {
        let chain = self.chain(folder);
        grants
            .iter()
            .any(|(f, p)| *p == person && chain.contains(f))
    }

    /// The rules, written out: what may `person` read / view on `folder`.
    fn reads(&self, person: usize, folder: usize) -> bool {
        let open = self.folders[folder].1;
        let kept = self.keepers[folder] == Some(person);
        let (_, by_role) = self.roles[person];
        let allowed = by_role
            || self.granted(&self.readers, person, folder)
            || (self.policies.0 && open)
            || (self.keeper_policies.0 && kept);
        allowed && !(self.policies.2 && open)
    }

    fn views(&self, person: usize, folder: usize) -> bool {
        let open = self.folders[folder].1;
        let kept = self.keepers[folder] == Some(person);
        let (by_role, _) = self.roles[person];
        let allowed =
            by_role || self.granted(&self.viewers, person, folder) || (self.policies.1 && open);
        allowed && !(self.keeper_policies.1 && kept)
    }

    /// For `person`'s agent: the same rules, with only the delegated groups
    /// (design §7, R4: a root policy does not reach past the delegation).
    fn agent_reads(&self, person: usize, folder: usize) -> bool {
        self.delegations[person].1 && self.reads(person, folder)
    }

    fn agent_views(&self, person: usize, folder: usize) -> bool {
        self.delegations[person].0 && self.views(person, folder)
    }

    fn agent_may_list(&self, person: usize) -> bool {
        self.delegations[person].0 && self.may_list(person)
    }

    fn has_agent(&self, person: usize) -> bool {
        let (listing, reading) = self.delegations[person];
        listing || reading
    }

    /// Whether folder `i` passes the filter.
    fn matches(&self, folder: usize) -> bool {
        self.filter.is_none_or(|f| f == folder)
    }

    /// Whether `person` may view the list at all (else: refused, 403).
    fn may_list(&self, person: usize) -> bool {
        self.roles[person].0 || self.viewers.iter().any(|(_, p)| *p == person) || self.policies.1
    }
}

/// The root of a case, built straight in storage; returns the folders' ids.
async fn build(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    case: &Case,
) -> Result<Vec<u128>, Box<dyn Error>> {
    executor
        .create_root(
            client,
            root,
            &case.policies_text(),
            ANA,
            "owner",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    let tx = begin_root(client, root).await?;
    let root_text = common::uuid(root.raw());
    for who in [BRUNO, CARLA] {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&root_text, &common::uuid(who.id)],
        )
        .await?;
    }
    let mut ids: Vec<u128> = Vec::new();
    for (i, (parent, open)) in case.folders.iter().enumerate() {
        let id = aprumo_postgres::new_id()?;
        let attrs = serde_json::json!({ "name": format!("f{i}"), "open": open });
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Folder', $3::text::uuid, $4)",
            &[
                &root_text,
                &common::uuid(id),
                &parent.map(|p| common::uuid(ids[p])),
                &attrs,
            ],
        )
        .await?;
        ids.push(id);
    }
    let people = [BRUNO, CARLA];
    for (folder, keeper) in case.keepers.iter().enumerate() {
        let Some(person) = keeper else { continue };
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Keeper', $3::text::uuid, $4::text::uuid)",
            &[
                &root_text,
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(ids[folder]),
                &common::uuid(people[*person].id),
            ],
        )
        .await?;
    }
    for (link, grants) in [("Viewer", &case.viewers), ("Reader", &case.readers)] {
        for (folder, person) in grants {
            tx.execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid)
                 ON CONFLICT DO NOTHING",
                &[
                    &root_text,
                    &common::uuid(aprumo_postgres::new_id()?),
                    &link,
                    &common::uuid(ids[*folder]),
                    &common::uuid(people[*person].id),
                ],
            )
            .await?;
        }
    }
    tx.commit().await?;
    for (person, (lister, reader)) in case.roles.iter().enumerate() {
        for (holds, role) in [(*lister, "lister"), (*reader, "reader")] {
            if holds {
                executor
                    .give_role(client, root, caller_in(root, ANA), role, people[person])
                    .await?;
            }
        }
    }
    Ok(ids)
}

/// Each person's agent, signed in, with the case's delegation (`None` when
/// the person delegates nothing).
async fn agents(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    case: &Case,
) -> Result<[Option<Caller>; 2], Box<dyn Error>> {
    let mut out = [None, None];
    for (person, who) in [BRUNO, CARLA].into_iter().enumerate() {
        if !case.has_agent(person) {
            continue;
        }
        let sub = format!("{:x}-{person}", root.raw());
        executor
            .add_identity(
                client,
                root,
                caller_in(root, ANA),
                Identity {
                    iss: ISSUER,
                    sub: &sub,
                },
                aprumo_postgres::executor::IdentityOf::Existing(who),
            )
            .await?;
        let agent_sub = format!("{sub}-agent");
        let (_, agent) = executor
            .add_identity(
                client,
                root,
                caller_in(root, ANA),
                Identity {
                    iss: ISSUER,
                    sub: &agent_sub,
                },
                aprumo_postgres::executor::IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let (listing, reading) = case.delegations[person];
        let groups: Vec<&str> = [(listing, "listing"), (reading, "reading")]
            .into_iter()
            .filter_map(|(on, g)| on.then_some(g))
            .collect();
        let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        executor
            .delegate(client, root, caller_in(root, who), agent, &groups, soon)
            .await?;
        out[person] = Some(Caller {
            root,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(aprumo::principal::Delegator::Person(who.id)),
            },
            step_up_at: None,
        });
    }
    Ok(out)
}

/// Every page of the list for `who` in `root`, or the refusal.
async fn listed(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    who: Caller,
    filter: Option<usize>,
) -> Result<Vec<u128>, ExecError> {
    let filters: Vec<(String, String)> = filter
        .map(|f| ("name".to_owned(), format!("f{f}")))
        .into_iter()
        .collect();
    let mut ids = Vec::new();
    let mut after = None;
    loop {
        let from = after.map_or(ListFrom::Start, ListFrom::After);
        let got = executor
            .list(client, root, who, "folders", &filters, from)
            .await?;
        ids.extend(got.rows.iter().map(|r| r.id));
        match got.next {
            Some(next) => after = Some(next),
            None => return Ok(ids),
        }
    }
}

#[test]
fn a_list_is_exactly_what_the_rules_allow() -> TestResult {
    equivalence(QUICK_CASES)
}

#[test]
#[ignore = "perf job: the full equivalence run"]
fn a_list_is_exactly_what_the_rules_allow_in_2000_cases() -> TestResult {
    equivalence(FULL_CASES)
}

fn equivalence(cases: u32) -> TestResult {
    use proptest::test_runner::{Config, TestCaseError, TestRunner};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let db = runtime.block_on(TestDb::fresh())?;
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let next_root = std::cell::Cell::new(0x10_000u128);
    let mut runner = TestRunner::new(Config::with_cases(cases));
    let outcome = runner.run(&case(), |case| {
        next_root.set(next_root.get() + 1);
        let root = aprumo::id::RootId::from_raw(next_root.get());
        let checked: TestResult = runtime.block_on(async {
            let mut client = db.connect_as(Role::App).await?;
            let client = &mut client;
            let ids = build(&executor, client, root, &case).await?;
            let agents = agents(&executor, client, root, &case).await?;
            for (person, who) in [BRUNO, CARLA].into_iter().enumerate() {
                // The person, then its agent (when it has one).
                let mut askers: Vec<(&str, Caller)> = vec![("person", caller_in(root, who))];
                if let Some(agent) = agents[person] {
                    askers.push(("agent", agent));
                }
                for (kind, asker) in askers {
                    let agent = kind == "agent";
                    let may_list = if agent {
                        case.agent_may_list(person)
                    } else {
                        case.may_list(person)
                    };
                    let views = |i: usize| {
                        if agent {
                            case.agent_views(person, i)
                        } else {
                            case.views(person, i)
                        }
                    };
                    let reads = |i: usize| {
                        if agent {
                            case.agent_reads(person, i)
                        } else {
                            case.reads(person, i)
                        }
                    };
                    let got = listed(&executor, client, root, asker, case.filter).await;
                    if !may_list {
                        if !matches!(got, Err(ExecError::Denied)) {
                            return Err(
                                format!("{kind} of {person}: expected 403, got {got:?}").into()
                            );
                        }
                        continue;
                    }
                    let mut expected: Vec<u128> = (0..ids.len())
                        .filter(|i| case.matches(*i) && views(*i) && reads(*i))
                        .map(|i| ids[i])
                        .collect();
                    expected.sort_unstable();
                    let got = got?;
                    if got != expected {
                        return Err(format!(
                            "{kind} of {person}: listed {got:?}, expected {expected:?}"
                        )
                        .into());
                    }
                    // The GET of each folder agrees with the rules too.
                    for (i, id) in ids.iter().enumerate() {
                        let read = executor.read(client, root, asker, "Folder", *id).await;
                        if read.is_ok() != reads(i) {
                            return Err(
                                format!("{kind} of {person}, folder {i}: read {read:?}").into()
                            );
                        }
                    }
                }
            }
            Ok(())
        });
        checked.map_err(|error| TestCaseError::fail(error.to_string()))
    });
    runtime.block_on(db.drop())?;
    outcome.map_err(|error| error.to_string().into())
}

// --- Performance (perf CI job) ----------------------------------------------

/// Objects in the performance root.
const PERF_OBJECTS: usize = 100_000;

/// Objects inserted per transaction (each well inside the 5 s limit).
const PERF_BATCH: usize = 10_000;

/// What a page at `MAX_SCAN_CEILING` may take: half the 5 s transaction
/// timeout (plan-leitura L2: never past it).
const SCAN_BUDGET: std::time::Duration = std::time::Duration::from_millis(2_500);

/// The ceiling the whole list (every page) must stay under: well below the
/// 5 s transaction timeout.
const PERF_CEILING: std::time::Duration = std::time::Duration::from_millis(1_500);

#[test]
#[ignore = "perf job: 100,000 Objects"]
fn a_list_of_ten_among_a_hundred_thousand_stays_fast() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, _top) = root(&db, "").await?;
        // Z and its 9 children: the 10 Carla reads (a Reader grant on Z).
        let z = nest(&executor, &mut client, _top, "z").await?;
        for n in 0..9 {
            nest(&executor, &mut client, z, &format!("z{n}")).await?;
        }
        give(&executor, &mut client, "lister", CARLA).await?;
        grant_read(&executor, &mut client, z, CARLA).await?;
        // The crowd: top-level folders nobody but Ana reads, by SQL.
        let root_text = common::uuid(ROOT_A.raw());
        let mut inserted = 0;
        while inserted < PERF_OBJECTS {
            let tx = begin_root(&mut client, ROOT_A).await?;
            let count = PERF_BATCH.min(PERF_OBJECTS - inserted) as i64;
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type, attrs)
                 SELECT $1::text::uuid, gen_random_uuid(), 'Folder',
                        jsonb_build_object('name', 'crowd' || n, 'open', false)
                 FROM generate_series(1, $2::bigint) AS n",
                &[&root_text, &count],
            )
            .await?;
            tx.commit().await?;
            inserted += count as usize;
        }
        // Coherent before measuring: the crowd is there, Z's subtree is
        // under Z's path, and the grant is on Z.
        let tx = begin_root(&mut client, ROOT_A).await?;
        let total: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.objects WHERE type = 'Folder'",
                &[],
            )
            .await?
            .try_get(0)?;
        let under_z: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.objects
                 WHERE path OPERATOR(aprumo.<@) (SELECT path FROM aprumo.objects WHERE id = $1::text::uuid)",
                &[&common::uuid(z)],
            )
            .await?
            .try_get(0)?;
        let grants: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.links WHERE type = 'Reader' AND from_id = $1::text::uuid",
                &[&common::uuid(z)],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert!(total as usize >= PERF_OBJECTS + 10, "{total}");
        assert_eq!((under_z, grants), (10, 1));

        let started = std::time::Instant::now();
        let (ids, pages) = all(&executor, &mut client, CARLA, &[]).await?;
        let took = started.elapsed();
        println!(
            "perf: a list of {} among {total} Objects, {pages} pages, in {} ms",
            ids.len(),
            took.as_millis()
        );
        assert_eq!(ids.len(), 10);
        assert!(took < PERF_CEILING, "the list took {took:?}");
        db.drop().await
    })
}

// --- From the review of L2 ---------------------------------------------------

#[test]
fn hidden_rows_after_a_full_page_do_not_show_in_next() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#,
        )
        .await?;
        let mut open = Vec::new();
        for _ in 0..3 {
            open.push(nest(&executor, &mut client, top, "x").await?);
        }
        // A fourth `x`, closed: Bruno cannot read it.
        nest(&executor, &mut client, top, "x").await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        for id in &open {
            tx.execute(
                "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{open}', 'true') WHERE id = $1::text::uuid",
                &[&common::uuid(*id)],
            )
            .await?;
        }
        tx.commit().await?;
        give(&executor, &mut client, "lister", BRUNO).await?;
        // The page is full (3); what follows is unreadable: no `next`, the
        // same answer as if the closed `x` did not exist.
        let first = page(&executor, &mut client, BRUNO, &[("name", "x")], None).await?;
        assert_eq!(first.rows.len(), 3);
        assert_eq!(first.next, None, "the next cursor reveals a hidden `x`");
        db.drop().await
    })
}

async fn agent_list(
    executor: &Executor,
    client: &mut Client,
    who: Caller,
) -> Result<Page, ExecError> {
    executor
        .list(client, ROOT_A, who, "folders", &[], ListFrom::Start)
        .await
}

/// With `policy`, how many rows Bruno's agent (`listing` and `reading`
/// delegated) and Bruno himself see in `folders` (the top and one child).
async fn agent_and_person_rows(policy: &str) -> Result<(usize, usize), Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let (executor, mut client, top) = root(&db, policy).await?;
    nest(&executor, &mut client, top, "a").await?;
    give(&executor, &mut client, "lister", BRUNO).await?;
    give(&executor, &mut client, "reader", BRUNO).await?;
    for (sub, of) in [
        (
            "bruno",
            aprumo_postgres::executor::IdentityOf::Existing(BRUNO),
        ),
        (
            "bruno-agent",
            aprumo_postgres::executor::IdentityOf::New(PrincipalKind::Agent),
        ),
    ] {
        let (_, who) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity { iss: ISSUER, sub },
                of,
            )
            .await?;
        if who.kind != PrincipalKind::Agent {
            continue;
        }
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                who,
                &["listing", "reading"],
                std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
            )
            .await?;
        let for_bruno = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: who,
                on_behalf_of: Some(aprumo::principal::Delegator::Person(BRUNO.id)),
            },
            step_up_at: None,
        };
        let agent = agent_list(&executor, &mut client, for_bruno)
            .await?
            .rows
            .len();
        let person = agent_list(&executor, &mut client, caller(BRUNO))
            .await?
            .rows
            .len();
        db.drop().await?;
        return Ok((agent, person));
    }
    Err("no agent".into())
}

#[test]
fn a_root_forbid_hides_rows_from_an_agent_in_a_read_list() -> TestResult {
    run(async {
        // The positive control: no forbid, the agent sees what Bruno sees.
        assert_eq!(agent_and_person_rows("").await?, (2, 2));
        // A forbid on `folder.read` for agents, plainly or failing to
        // evaluate (D-0021): the rows hide from the agent alone, with no
        // refusal (the same answer as no rows).
        for policy in [
            r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"folder.read", resource);"#,
            r#"forbid(principal, action == Aprumo::Action::"folder.read", resource)
               when { principal is Aprumo::Agent && 9223372036854775807 + 1 > 0 };"#,
        ] {
            assert_eq!(agent_and_person_rows(policy).await?, (0, 2), "{policy}");
        }
        Ok(())
    })
}

#[test]
fn an_agent_lists_only_within_its_delegation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        nest(&executor, &mut client, top, "a").await?;
        // Bruno views and reads everything by his roles, and signs in.
        give(&executor, &mut client, "lister", BRUNO).await?;
        give(&executor, &mut client, "reader", BRUNO).await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "bruno",
                },
                aprumo_postgres::executor::IdentityOf::Existing(BRUNO),
            )
            .await?;
        let (_, agent) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "bruno-agent",
                },
                aprumo_postgres::executor::IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let for_bruno = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(aprumo::principal::Delegator::Person(BRUNO.id)),
            },
            step_up_at: None,
        };
        let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        // `reading` not delegated: the agent views the list, reads no row.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                agent,
                &["listing"],
                soon,
            )
            .await?;
        let rows = agent_list(&executor, &mut client, for_bruno).await?.rows;
        assert!(rows.is_empty(), "{rows:?}");
        // `listing` not delegated: refused, before any row.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                agent,
                &["reading"],
                soon,
            )
            .await?;
        let refused = agent_list(&executor, &mut client, for_bruno).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        // Both: the rows Bruno sees.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                agent,
                &["listing", "reading"],
                soon,
            )
            .await?;
        assert_eq!(
            agent_list(&executor, &mut client, for_bruno)
                .await?
                .rows
                .len(),
            2
        );
        db.drop().await
    })
}

#[test]
fn a_list_never_shows_another_roots_rows() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        nest(&executor, &mut client, top, "here").await?;
        // Another root, with its own folder, built straight in storage.
        let other = aprumo::id::RootId::from_raw(0xb);
        let case = Case {
            folders: vec![(None, true)],
            keepers: vec![None],
            viewers: vec![],
            readers: vec![],
            roles: [(true, true), (true, true)],
            policies: (false, false, false),
            keeper_policies: (false, false),
            delegations: [(false, false), (false, false)],
            filter: None,
        };
        let there = build(&executor, &mut client, other, &case).await?;
        // The list's query names the root itself: with row-level security
        // opened on the tables it reads (this database only), the other
        // root's folders still never come.
        let admin = db.connect_as(Role::Admin).await?;
        for table in ["objects", "links"] {
            admin
                .execute(
                    &format!(
                        "ALTER POLICY root_isolation ON aprumo.{table} USING (true) WITH CHECK (true)"
                    ),
                    &[],
                )
                .await?;
        }
        let (ids, _) = all(&executor, &mut client, ANA, &[]).await?;
        assert!(!ids.iter().any(|id| there.contains(id)), "{ids:?}");
        assert_eq!(ids.len(), 2);
        db.drop().await
    })
}

#[test]
#[ignore = "perf job: a page at the scan ceiling"]
fn a_page_at_the_scan_ceiling_stays_fast() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // Anyone reads an open folder: every row is a candidate; none is
        // open, so Cedar refuses each, after reading its Keeper Link.
        let (executor, mut client, _top) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#,
        )
        .await?;
        give(&executor, &mut client, "lister", BRUNO).await?;
        let root_text = common::uuid(ROOT_A.raw());
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             SELECT $1::text::uuid, gen_random_uuid(), 'Folder',
                    jsonb_build_object('name', 'closed' || n, 'open', false)
             FROM generate_series(1, 2100) AS n",
            &[&root_text],
        )
        .await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             SELECT root, gen_random_uuid(), 'Keeper', id, $1::text::uuid
             FROM aprumo.objects WHERE type = 'Folder'",
            &[&common::uuid(ANA.id)],
        )
        .await?;
        tx.commit().await?;
        let started = std::time::Instant::now();
        let page = executor
            .list(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                "crowd",
                &[],
                ListFrom::Start,
            )
            .await?;
        let took = started.elapsed();
        println!(
            "perf: a page examining 2000 rows (each with a cedar_attr Link), {} shown, in {} ms",
            page.rows.len(),
            took.as_millis()
        );
        assert!(page.rows.is_empty());
        assert!(page.next.is_some(), "more rows remain past the ceiling");
        assert!(took < SCAN_BUDGET, "the page took {took:?}");
        db.drop().await
    })
}

#[test]
fn id_desc_lists_the_newest_first_page_by_page() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        let mut made = vec![top];
        for n in 0..7 {
            made.push(nest(&executor, &mut client, top, &format!("f{n}")).await?);
        }
        made.sort_unstable();
        made.reverse();
        let mut ids = Vec::new();
        let mut from = ListFrom::Start;
        loop {
            let got = executor
                .list(&mut client, ROOT_A, caller(ANA), "newest", &[], from)
                .await?;
            ids.extend(got.rows.iter().map(|r| r.id));
            match got.next {
                Some(next) => from = ListFrom::After(next),
                None => break,
            }
        }
        assert_eq!(ids, made);
        db.drop().await
    })
}

#[test]
fn callers_and_agents_decide_who_calls_a_list() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // A root permit would let anyone view the list: only `callers`
        // stops the Contact.
        let (executor, mut client, top) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folders.view", resource);"#,
        )
        .await?;
        nest(&executor, &mut client, top, "a").await?;
        // A Contact, outside `callers: [Person]`: refused, before any row.
        let contact = Principal {
            kind: PrincipalKind::Contact,
            id: 0x400,
        };
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"contact\"}')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(contact.id)],
        )
        .await?;
        tx.commit().await?;
        let outside = executor
            .list(
                &mut client,
                ROOT_A,
                caller(contact),
                "folders",
                &[],
                ListFrom::Start,
            )
            .await;
        assert!(matches!(outside, Err(ExecError::Denied)), "{outside:?}");
        // An agent with every group delegated: `newest` says `agents: never`.
        give(&executor, &mut client, "lister", BRUNO).await?;
        give(&executor, &mut client, "reader", BRUNO).await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "bruno",
                },
                aprumo_postgres::executor::IdentityOf::Existing(BRUNO),
            )
            .await?;
        let (_, agent) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "bruno-agent",
                },
                aprumo_postgres::executor::IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                agent,
                &["listing", "reading"],
                soon,
            )
            .await?;
        let for_bruno = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(aprumo::principal::Delegator::Person(BRUNO.id)),
            },
            step_up_at: None,
        };
        let never = executor
            .list(
                &mut client,
                ROOT_A,
                for_bruno,
                "newest",
                &[],
                ListFrom::Start,
            )
            .await;
        assert!(matches!(never, Err(ExecError::Denied)), "{never:?}");
        // `folders` allows agents: the same agent lists.
        let allowed = executor
            .list(
                &mut client,
                ROOT_A,
                for_bruno,
                "folders",
                &[],
                ListFrom::Start,
            )
            .await?;
        assert_eq!(allowed.rows.len(), 2);
        db.drop().await
    })
}

/// Every row of the root's tables, to tell that reading wrote nothing (G7).
async fn every_row(client: &mut Client) -> Result<Vec<i64>, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let mut counts = Vec::new();
    for table in [
        "objects",
        "links",
        "events",
        "event_values",
        "idempotency",
        "identities",
    ] {
        let row = tx
            .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
            .await?;
        counts.push(row.try_get(0)?);
    }
    tx.commit().await?;
    Ok(counts)
}

#[test]
fn listing_writes_nothing() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(&db, "").await?;
        for n in 0..5 {
            nest(&executor, &mut client, top, &format!("f{n}")).await?;
        }
        give(&executor, &mut client, "lister", BRUNO).await?;
        let before = every_row(&mut client).await?;
        let mut from = ListFrom::Start;
        loop {
            let page = executor
                .list(&mut client, ROOT_A, caller(ANA), "folders", &[], from)
                .await?;
            match page.next {
                Some(next) => from = ListFrom::After(next),
                None => break,
            }
        }
        // Refusals too: no view, a bad filter, a bad cursor.
        let _ = executor
            .list(
                &mut client,
                ROOT_A,
                caller(CARLA),
                "folders",
                &[],
                ListFrom::Start,
            )
            .await;
        let bad = [("nope".to_owned(), "x".to_owned())];
        let _ = executor
            .list(
                &mut client,
                ROOT_A,
                caller(ANA),
                "folders",
                &bad,
                ListFrom::Start,
            )
            .await;
        let _ = executor
            .list(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                "folders",
                &[],
                ListFrom::BadCursor,
            )
            .await;
        assert_eq!(every_row(&mut client).await?, before);
        db.drop().await
    })
}

#[test]
fn a_filter_matching_only_hidden_rows_answers_like_one_matching_nothing() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // A root permit on `read` makes every folder a candidate: the hidden
        // ones (closed) are examined and refused row by row.
        let (executor, mut client, top) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#,
        )
        .await?;
        let mine = nest(&executor, &mut client, top, "mine").await?;
        nest(&executor, &mut client, mine, "open").await?;
        // Every folder fits in one scan (`max_scan` 6: top, mine, open and
        // three hidden matches): no residue at all. Past the scan, the next
        // test.
        for _ in 0..3 {
            nest(&executor, &mut client, top, "secret").await?;
        }
        give(&executor, &mut client, "lister", CARLA).await?;
        grant_read(&executor, &mut client, mine, CARLA).await?;
        let hidden = page(&executor, &mut client, CARLA, &[("name", "secret")], None).await?;
        let nothing = page(&executor, &mut client, CARLA, &[("name", "nowhere")], None).await?;
        assert!(hidden.rows.is_empty(), "{:?}", hidden.rows);
        assert_eq!(hidden.next, None);
        assert_eq!(hidden.next, nothing.next);
        assert_eq!(hidden.rows.len(), nothing.rows.len());
        let open = page(&executor, &mut client, CARLA, &[("name", "open")], None).await?;
        assert_eq!(open.rows.len(), 1);
        db.drop().await
    })
}

/// The filter runs after the row-by-row decision: more hidden matches than
/// `max_scan` still answer like a filter matching nothing (else a page with
/// `next` would count hidden rows holding that value).
#[test]
fn more_hidden_matches_than_the_scan_still_answer_like_none() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = root(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folder.read", resource) when { resource.open };"#,
        )
        .await?;
        let mine = nest(&executor, &mut client, top, "mine").await?;
        nest(&executor, &mut client, mine, "open").await?;
        // More hidden matches than `max_scan` (6).
        for _ in 0..8 {
            nest(&executor, &mut client, top, "secret").await?;
        }
        give(&executor, &mut client, "lister", CARLA).await?;
        grant_read(&executor, &mut client, mine, CARLA).await?;
        let mut hidden = page(&executor, &mut client, CARLA, &[("name", "secret")], None).await?;
        let mut nothing = page(&executor, &mut client, CARLA, &[("name", "nowhere")], None).await?;
        loop {
            assert!(hidden.rows.is_empty(), "{:?}", hidden.rows);
            assert_eq!(hidden.rows.len(), nothing.rows.len());
            assert_eq!(hidden.next, nothing.next);
            let Some(after) = hidden.next else { break };
            hidden = page(
                &executor,
                &mut client,
                CARLA,
                &[("name", "secret")],
                Some(after),
            )
            .await?;
            nothing = page(
                &executor,
                &mut client,
                CARLA,
                &[("name", "nowhere")],
                Some(after),
            )
            .await?;
        }
        db.drop().await
    })
}

#[test]
fn a_filter_value_past_its_ceiling_is_a_bad_filter() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, _) = root(&db, "").await?;
        let at = "a".repeat(aprumo::decl::MAX_FILTER_VALUE_BYTES);
        let past = "a".repeat(aprumo::decl::MAX_FILTER_VALUE_BYTES + 1);
        let fits = page(&executor, &mut client, ANA, &[("name", &at)], None).await;
        assert!(fits.is_ok(), "{fits:?}");
        let refused = page(&executor, &mut client, ANA, &[("name", &past)], None).await;
        assert!(matches!(refused, Err(ExecError::BadFilter)), "{refused:?}");
        db.drop().await
    })
}
