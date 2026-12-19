//! Grants on Postgres 17: a `grant(...)` Link gives its groups on the
//! subtree of its `from` (by `parent`), to whom it points; roles still count
//! in the whole root (design §3.2, plan M4c).

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, IdentityOf, MAX_DEPTH};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run, sqlstate};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Folder {
        attrs: { name: Text display, body: Text init "" },
        parent: Folder,
        permissions: { read: editing, reference: editing, create: editing },
        ops: [nest, write, share, unshare, peek, delegate, invite, look, enroll, tidy, ping, trace, stamp, mark, sweep, tag, hint, dust],
    }}
    define_link! { Share: Folder -> Person, grant(editing) }
    define_link! { Peek: Folder -> Person, grant(editing), reshare: false }
    define_link! { Tag: Folder -> Folder, ref }
    define_link! { Guest: Folder -> Contact, grant(viewing) }
    define_link! { Member: Folder -> Person, member_of }

    define_operation! { nest on Folder, group: editing, creates: true, agents: allow,
        input: { name: Text max 50, parent: Id },
        uses: { parent: input.parent => create },
    }
    define_operation! { write on Folder, group: editing,
        input: { body: Text max 200 },
        apply: |folder, input| folder.set_body(input.body.clone()),
    }
    // Creates a grant, structural: an agent's call waits for its person
    // (`agents: confirm`, plan 0.4); `execute` refuses it.
    define_operation! { share on Folder, group: editing, agents: confirm,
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
    // Gives `editing` by grant, being in `sharing` only (it must hold
    // `editing` where it gives it).
    define_operation! { delegate on Folder, group: sharing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Share) },
        apply: |_folder, _input, who| who.link_share(),
    }
    define_operation! { invite on Folder, group: editing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Guest) },
        apply: |_folder, _input, who| who.link_guest(),
    }
    define_operation! { look on Folder, group: viewing, callers: [Person, Contact] }
    // Only Contacts call it (and agents): an agent acting for a person may
    // not.
    define_operation! { ping on Folder, group: viewing, callers: [Contact], agents: allow }
    // Removes a Share grant, in a group of its own (for agents). Removing a
    // grant is structural: an agent's call waits for its person (plan 0.4).
    define_operation! { tidy on Folder, group: tidying, agents: confirm,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Share) },
        apply: |_folder, _input, who| who.unlink_share(),
    }
    define_operation! { enroll on Folder, group: teams, sensitive: true,
        input: { who: Id },
        uses: { who: input.who => reference + link(Member) },
        apply: |_folder, _input, who| who.link_member(),
    }
    // Goes through `other` (its children): `other` must be readable.
    define_operation! { trace on Folder, group: watching,
        input: { other: Id },
        uses: { kids: input.other.children(Folder) => reference },
    }
    // An integer root policies may read (and an agent may pick).
    define_operation! { stamp on Folder, group: editing, agents: allow,
        context: { n: Int },
        input: { n: Int },
    }
    // `sweep` writes through `mark` on each child: a nested Operation.
    define_operation! { mark on Folder, group: editing, agents: allow,
        apply: |folder, _input| folder.set_body("marked".to_owned()),
    }
    define_operation! { sweep on Folder, group: editing, agents: allow,
        uses: { kids: self.links(Tag).to => read + folder.mark },
        apply: |_folder, _input, kids| {
            for kid in kids.iter() {
                kid.mark(FolderMarkInput {});
            }
        },
    }
    define_operation! { tag on Folder, group: editing,
        input: { other: Id },
        uses: { other: input.other => reference + link(Tag) },
        apply: |_folder, _input, other| other.link_tag(),
    }
    // Plain Operations of `sharing` and `tidying` an agent may call (C1:
    // which groups a delegation holds).
    define_operation! { hint on Folder, group: sharing, agents: allow }
    define_operation! { dust on Folder, group: tidying, agents: allow }
    define_role! { owner: [editing, admin, sharing, viewing, teams, tidying, watching, aprumo.confirmations_own] }
    // Calls `trace` anywhere; reads no Folder.
    define_role! { watcher: [watching] }
    define_role! { tidier: [tidying] }
    define_role! { helper: [sharing] }

    catalog! {
        types: [Folder],
        links: [Share, Peek, Tag, Guest, Member],
        operations: [
            folder.nest,
            folder.write,
            folder.share,
            folder.unshare,
            folder.peek,
            folder.delegate,
            folder.invite,
            folder.look,
            folder.enroll,
            folder.tidy,
            folder.ping,
            folder.trace,
            folder.stamp,
            folder.mark,
            folder.sweep,
            folder.tag,
            folder.hint,
            folder.dust,
        ],
        roles: [owner, helper, tidier, watcher],
        role_admin: admin,
    }
}

/// The identity provider in tests.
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
        root: ROOT_A,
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
    folders_with(db, "").await
}

/// Like [`folders`], with root policies.
async fn folders_with(
    db: &TestDb,
    policies: &str,
) -> Result<(Executor, Client, u128), Box<dyn Error>> {
    folders_on(db, policies, app::catalog()).await
}

/// Like [`folders_with`], on a catalog given by hand.
async fn folders_on(
    db: &TestDb,
    policies: &str,
    catalog: aprumo::catalog::Catalog,
) -> Result<(Executor, Client, u128), Box<dyn Error>> {
    let executor = Executor::new(app::DECLARATIONS, catalog)?;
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
    // Bruno and Carla are people of the root, with no role.
    let tx = begin_root(&mut client, ROOT_A).await?;
    for who in [BRUNO, CARLA, AGENT] {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal',
                     jsonb_build_object('kind', $3::text))",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(who.id),
                &who.kind.as_str(),
            ],
        )
        .await?;
    }
    tx.commit().await?;
    // Bruno and Carla can sign in (their agents need it).
    for (who, sub) in [(BRUNO, "bruno-0"), (CARLA, "carla-0")] {
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity { iss: ISSUER, sub },
                IdentityOf::Existing(who),
            )
            .await?;
    }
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
        // Outside his subtree, a folder he may not use is answered like a
        // missing one.
        for outside in [b, top] {
            let refused = write(&executor, &mut client, BRUNO, outside).await;
            let missing = write(&executor, &mut client, BRUNO, outside ^ 0xffff).await;
            assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
            assert_eq!(format!("{refused:?}"), format!("{missing:?}"));
        }
        // Creating under a folder he cannot use looks like creating under
        // a missing one.
        let refused = nest(&executor, &mut client, BRUNO, b).await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        let missing = nest(&executor, &mut client, BRUNO, b ^ 0xffff).await;
        assert_eq!(format!("{refused:?}"), format!("{missing:?}"));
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
        assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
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
        // With no grant left anywhere, Bruno holds `editing` nowhere.
        let refused = write(&executor, &mut client, BRUNO, a).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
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
        assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");

        // Revoking Bruno does not cascade: Carla keeps what he gave her.
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        write(&executor, &mut client, CARLA, a1).await?;

        // Carla may renounce her own grant.
        unshare(&executor, &mut client, CARLA, a1, CARLA).await?;
        let refused = write(&executor, &mut client, CARLA, a1).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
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
        // Whoever may not create there learns nothing about the depth.
        let unknown = nest(&executor, &mut client, BRUNO, deepest).await;
        assert!(matches!(unknown, Err(ExecError::Denied)), "{unknown:?}");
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

#[test]
fn objects_are_not_deleted() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        let deleted = tx
            .execute(
                "DELETE FROM aprumo.objects WHERE id = $1::text::uuid",
                &[&common::uuid(a)],
            )
            .await;
        let error = deleted.err().ok_or("an Object was deleted")?;
        assert_eq!(sqlstate(&error), Some("AP006"));
        db.drop().await
    })
}

#[test]
fn a_grant_is_given_only_by_who_holds_its_groups_there() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "helper", BRUNO)
            .await?;
        // Bruno may run `delegate` (group `sharing`), but the Link gives
        // `editing`, which he does not hold on A.
        let input = app::FolderDelegateInput { who: Id(CARLA.id) };
        let refused = executor
            .execute::<app::FolderDelegate>(&mut client, ROOT_A, caller(BRUNO), Some(a), &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        // Holding `editing` on A (by a grant), he may.
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        executor
            .execute::<app::FolderDelegate>(&mut client, ROOT_A, caller(BRUNO), Some(a), &input)
            .await?;
        db.drop().await
    })
}

#[test]
fn a_contact_uses_what_it_was_granted() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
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
        let input = app::FolderInviteInput {
            who: Id(contact.id),
        };
        executor
            .execute::<app::FolderInvite>(&mut client, ROOT_A, caller(ANA), Some(a), &input)
            .await?;
        let look = app::FolderLookInput {};
        executor
            .execute::<app::FolderLook>(&mut client, ROOT_A, caller(contact), Some(a), &look)
            .await?;
        let refused = executor
            .execute::<app::FolderLook>(&mut client, ROOT_A, caller(contact), Some(b), &look)
            .await;
        assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn only_people_count_as_the_last_role_admin() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, _top) = folders(&db).await?;
        // An agent holding `owner` cannot give or take roles: with it as
        // the only other holder, Ana is still the last one.
        let agent = Principal {
            kind: PrincipalKind::Agent,
            id: 0x500,
        };
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "owner", agent)
            .await?;
        let renounced = executor
            .take_role(&mut client, ROOT_A, caller(ANA), "owner", ANA)
            .await;
        assert!(
            matches!(renounced, Err(ExecError::Conflict)),
            "{renounced:?}"
        );
        db.drop().await
    })
}

/// An agent of the root.
const AGENT: Principal = Principal {
    kind: PrincipalKind::Agent,
    id: 0x600,
};

fn for_person(person: Principal) -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal: AGENT,
            on_behalf_of: Some(Delegator::Person(person.id)),
        },
        step_up_at: None,
    }
}

fn soon() -> std::time::SystemTime {
    std::time::SystemTime::now() + std::time::Duration::from_secs(3600)
}

/// The id of the grant Link `link` from `from` to `to`.
async fn grant_id(
    client: &mut Client,
    link: &str,
    from: u128,
    to: Principal,
) -> Result<u128, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let id: String = tx
        .query_one(
            "SELECT id::text FROM aprumo.links WHERE type = $1 AND from_id = $2::text::uuid AND to_id = $3::text::uuid",
            &[&link, &common::uuid(from), &common::uuid(to.id)],
        )
        .await?
        .try_get(0)?;
    tx.commit().await?;
    Ok(u128::from_str_radix(&id.replace('-', ""), 16)?)
}

#[test]
fn identities_sign_in_once_and_can_be_removed() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, _top) = folders(&db).await?;
        let bruno = Identity {
            iss: ISSUER,
            sub: "bruno",
        };
        // Bruno loses his only identity; Ana (holding his groups) links a
        // new one to him (recovery).
        executor
            .remove_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "bruno-0",
                },
            )
            .await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                bruno,
                IdentityOf::Existing(BRUNO),
            )
            .await?;
        assert_eq!(
            executor.principal_for(&mut client, ROOT_A, bruno).await?,
            Some(BRUNO)
        );
        // The same identity again (for Ana herself): a conflict.
        let taken = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                bruno,
                IdentityOf::Existing(ANA),
            )
            .await;
        assert!(matches!(taken, Err(ExecError::Conflict)), "{taken:?}");
        // Only role_admin, stepped up.
        let not_admin = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                Identity {
                    iss: ISSUER,
                    sub: "x",
                },
                IdentityOf::Existing(CARLA),
            )
            .await;
        assert!(matches!(not_admin, Err(ExecError::Denied)), "{not_admin:?}");
        // Removing it: the next request does not sign in.
        executor
            .remove_identity(&mut client, ROOT_A, caller(ANA), bruno)
            .await?;
        assert_eq!(
            executor.principal_for(&mut client, ROOT_A, bruno).await?,
            None
        );
        // Ana is the last admin: her only identity stays.
        let ana = Identity {
            iss: ISSUER,
            sub: "ana",
        };
        let last = executor
            .remove_identity(&mut client, ROOT_A, caller(ANA), ana)
            .await;
        assert!(matches!(last, Err(ExecError::Conflict)), "{last:?}");
        assert_eq!(
            executor.principal_for(&mut client, ROOT_A, ana).await?,
            Some(ANA)
        );
        db.drop().await
    })
}

#[test]
fn an_agent_acts_with_the_delegated_part_of_its_persons_authority() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        let body = app::FolderWriteInput {
            body: "by agent".into(),
        };

        // Without a delegation, acting for Bruno is not authenticated.
        let unknown = executor
            .execute::<app::FolderWrite>(&mut client, ROOT_A, for_person(BRUNO), Some(a), &body)
            .await;
        assert!(
            matches!(unknown, Err(ExecError::Unauthenticated)),
            "{unknown:?}"
        );

        // Bruno cannot delegate a group he holds nowhere.
        let escalating = executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["sharing"],
                soon(),
            )
            .await;
        assert!(
            matches!(escalating, Err(ExecError::Denied)),
            "{escalating:?}"
        );
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        // `write` has no `agents: allow`: refused for any agent.
        let not_for_agents = executor
            .execute::<app::FolderWrite>(&mut client, ROOT_A, for_person(BRUNO), Some(a), &body)
            .await;
        assert!(
            matches!(not_for_agents, Err(ExecError::Denied)),
            "{not_for_agents:?}"
        );
        db.drop().await
    })
}

#[test]
fn an_agent_loses_what_its_person_loses_and_expires() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let input = app::FolderNestInput {
            name: "x".into(),
            parent: Id(a),
        };
        // With Bruno's grant on A, the agent creates under A for him.
        executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(BRUNO), None, &input)
            .await?;
        // Once Ana revokes Bruno, the agent's next call is refused.
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        let gone = executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(BRUNO), None, &input)
            .await;
        assert!(matches!(gone, Err(ExecError::Denied)), "{gone:?}");

        // An expired delegation does not authenticate.
        let brief = std::time::SystemTime::now() + std::time::Duration::from_millis(50);
        executor
            .delegate(&mut client, ROOT_A, caller(ANA), AGENT, &["editing"], brief)
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let expired = executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(ANA), None, &input)
            .await;
        assert!(
            matches!(expired, Err(ExecError::Unauthenticated)),
            "{expired:?}"
        );
        db.drop().await
    })
}

#[test]
fn an_agent_never_creates_structural_links() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "owner", AGENT)
            .await?;
        let for_role = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: AGENT,
                on_behalf_of: Some(Delegator::Role(aprumo_postgres::roles::role_id("owner"))),
            },
            step_up_at: Some(std::time::SystemTime::now()),
        };
        let input = app::FolderShareInput { who: Id(BRUNO.id) };
        let grant = executor
            .execute::<app::FolderShare>(&mut client, ROOT_A, for_role, Some(a), &input)
            .await;
        assert!(matches!(grant, Err(ExecError::Denied)), "{grant:?}");
        let input = app::FolderEnrollInput { who: Id(BRUNO.id) };
        let member = executor
            .execute::<app::FolderEnroll>(&mut client, ROOT_A, for_role, Some(a), &input)
            .await;
        assert!(matches!(member, Err(ExecError::Denied)), "{member:?}");
        // For a person who delegated `editing` (what `share` and its grant
        // need): still no, until human confirmation exists (design §4.1).
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let input = app::FolderShareInput { who: Id(BRUNO.id) };
        let grant = executor
            .execute::<app::FolderShare>(&mut client, ROOT_A, for_person(ANA), Some(a), &input)
            .await;
        assert!(matches!(grant, Err(ExecError::Denied)), "{grant:?}");
        db.drop().await
    })
}

/// How many `Share` grants the root holds.
async fn shares(client: &mut Client) -> Result<i64, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let row = tx
        .query_one(
            "SELECT count(*) FROM aprumo.links WHERE type = 'Share'",
            &[],
        )
        .await?;
    tx.commit().await?;
    Ok(row.try_get(0)?)
}

#[test]
fn an_agent_never_creates_structural_links_even_where_the_catalog_opens_them() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // `agents: allow` on a grant does not compile (plan 0.4), so
        // `callable` refuses `share` and `tidy` before the executor's own
        // barrier. A catalog written by hand opens both to agents: the
        // barrier (`structural_allowed`) alone must refuse them.
        let mut catalog = app::catalog();
        for op in &mut catalog.operations {
            if op.name == "folder.share" || op.name == "folder.tidy" {
                op.agents = aprumo::catalog::Agents::Allow;
            }
        }
        let (executor, mut client, top) = folders_on(&db, "", catalog).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "owner", AGENT)
            .await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing", "tidying"],
                soon(),
            )
            .await?;
        let for_role = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: AGENT,
                on_behalf_of: Some(Delegator::Role(aprumo_postgres::roles::role_id("owner"))),
            },
            step_up_at: Some(std::time::SystemTime::now()),
        };
        // A folder of its own for each agent, shared with Carla by Ana:
        // each call meets the same state.
        let mut folders = Vec::new();
        for _ in 0..2 {
            let folder = nest(&executor, &mut client, ANA, top).await?;
            share(&executor, &mut client, ANA, folder, CARLA).await?;
            folders.push(folder);
        }
        let before = shares(&mut client).await?;
        // Every call is made, then every answer checked: each one, alone,
        // proves the barrier.
        let mut answers = Vec::new();
        let agents = [("role", for_role), ("person", for_person(ANA))];
        for ((who, agent), a) in agents.into_iter().zip(folders) {
            let input = app::FolderShareInput { who: Id(BRUNO.id) };
            let grant = executor
                .execute::<app::FolderShare>(&mut client, ROOT_A, agent, Some(a), &input)
                .await;
            answers.push((who, "share", grant.map(|_| ())));
            let input = app::FolderTidyInput { who: Id(CARLA.id) };
            let removed = executor
                .execute::<app::FolderTidy>(&mut client, ROOT_A, agent, Some(a), &input)
                .await;
            answers.push((who, "tidy", removed.map(|_| ())));
        }
        let let_through = answers
            .iter()
            .filter(|a| !matches!(a.2, Err(ExecError::Denied)))
            .count();
        assert_eq!(let_through, 0, "{answers:?}");
        assert_eq!(shares(&mut client).await?, before, "no effect");
        db.drop().await
    })
}

#[test]
fn a_grant_is_renounced_without_the_apps_operation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        share(&executor, &mut client, ANA, a, CARLA).await?;
        let bruno_grant = grant_id(&mut client, "Share", a, BRUNO).await?;
        let carla_grant = grant_id(&mut client, "Share", a, CARLA).await?;

        // Not by an agent, for anyone.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let by_agent = executor
            .renounce_grant(&mut client, ROOT_A, for_person(BRUNO), bruno_grant)
            .await;
        assert!(matches!(by_agent, Err(ExecError::Denied)), "{by_agent:?}");
        // Someone else's grant looks like none.
        let others = executor
            .renounce_grant(&mut client, ROOT_A, caller(BRUNO), carla_grant)
            .await;
        let none = executor
            .renounce_grant(&mut client, ROOT_A, caller(BRUNO), bruno_grant ^ 0xffff)
            .await;
        assert!(matches!(others, Err(ExecError::NotFound)), "{others:?}");
        assert_eq!(format!("{others:?}"), format!("{none:?}"));

        // Bruno renounces his own, then holds `editing` nowhere.
        executor
            .renounce_grant(&mut client, ROOT_A, caller(BRUNO), bruno_grant)
            .await?;
        let refused = write(&executor, &mut client, BRUNO, a).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        write(&executor, &mut client, CARLA, a).await?;
        db.drop().await
    })
}

#[test]
fn identities_sign_in_as_existing_principals_or_new_ones_never_the_system() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let identity = Identity {
            iss: ISSUER,
            sub: "who",
        };
        let system = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                identity,
                IdentityOf::New(PrincipalKind::System),
            )
            .await;
        assert!(matches!(system, Err(ExecError::Denied)), "{system:?}");
        // A folder's id, or an id that is nothing: the same answer.
        let folder = Principal {
            kind: PrincipalKind::Person,
            id: top,
        };
        let nothing = Principal {
            kind: PrincipalKind::Person,
            id: top ^ 0xffff,
        };
        let as_folder = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                identity,
                IdentityOf::Existing(folder),
            )
            .await;
        let as_nothing = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                identity,
                IdentityOf::Existing(nothing),
            )
            .await;
        assert!(
            matches!(as_folder, Err(ExecError::NotFound)),
            "{as_folder:?}"
        );
        assert_eq!(format!("{as_folder:?}"), format!("{as_nothing:?}"));
        // A new person gets an id from the server.
        let (_, person) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                identity,
                IdentityOf::New(PrincipalKind::Person),
            )
            .await?;
        assert_eq!(
            executor
                .principal_for(&mut client, ROOT_A, identity)
                .await?,
            Some(person)
        );
        // Delegating to an agent that does not sign in: not found.
        let ghost = Principal {
            kind: PrincipalKind::Agent,
            id: 0x777,
        };
        let delegated = executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                ghost,
                &["editing"],
                soon(),
            )
            .await;
        assert!(
            matches!(delegated, Err(ExecError::NotFound)),
            "{delegated:?}"
        );
        db.drop().await
    })
}

#[test]
fn an_agent_uses_only_the_delegated_groups() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        // Ana holds `editing` (her role) but delegates only `viewing`.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["viewing"],
                soon(),
            )
            .await?;
        let input = app::FolderNestInput {
            name: "x".into(),
            parent: Id(top),
        };
        let refused = executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(ANA), None, &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(ANA), None, &input)
            .await?;
        db.drop().await
    })
}

#[test]
fn an_agent_does_not_renounce_for_its_person() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "tidier", BRUNO)
            .await?;
        // Bruno delegates `tidying` only: his agent may not take away his
        // `editing` grant (it would act beyond the delegation).
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["tidying"],
                soon(),
            )
            .await?;
        let input = app::FolderTidyInput { who: Id(BRUNO.id) };
        let refused = executor
            .execute::<app::FolderTidy>(&mut client, ROOT_A, for_person(BRUNO), Some(a), &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        write(&executor, &mut client, BRUNO, a).await?;
        db.drop().await
    })
}

#[test]
fn an_agents_key_is_its_persons_key() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        for who in [ANA, BRUNO] {
            executor
                .delegate(
                    &mut client,
                    ROOT_A,
                    caller(who),
                    AGENT,
                    &["editing"],
                    soon(),
                )
                .await?;
        }
        let input = app::FolderNestInput {
            name: "x".into(),
            parent: Id(a),
        };
        let once = aprumo_postgres::executor::Once {
            key: "same",
            body_hash: [7; 32],
        };
        let for_bruno = executor
            .execute_once::<app::FolderNest>(
                &mut client,
                ROOT_A,
                for_person(BRUNO),
                None,
                &input,
                once,
            )
            .await?;
        let for_ana = executor
            .execute_once::<app::FolderNest>(
                &mut client,
                ROOT_A,
                for_person(ANA),
                None,
                &input,
                once,
            )
            .await?;
        assert_ne!(for_bruno.created, for_ana.created);
        db.drop().await
    })
}

#[test]
fn a_root_forbid_on_agents_holds_for_a_persons_agent() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // The root closes `nest` to agents; Ana keeps it, her agent does not
        // (D-0037: the agent is weighed as itself against every forbid but
        // the base owner one).
        let policy = r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"folder.nest", resource);"#;
        let (executor, mut client, top) = folders_with(&db, policy).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let input = app::FolderNestInput {
            name: "x".into(),
            parent: Id(top),
        };
        let refused = executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(ANA), None, &input)
            .await;
        // Under a parent, a refusal is the generic conflict.
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, caller(ANA), None, &input)
            .await?;
        db.drop().await?;
        // The positive control: without the policy, the same agent nests.
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let input = app::FolderNestInput {
            name: "x".into(),
            parent: Id(top),
        };
        executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(ANA), None, &input)
            .await?;
        db.drop().await
    })
}

#[test]
fn a_root_forbid_that_fails_to_evaluate_holds_for_an_agent() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // For Ana the condition stops at `principal is Agent`; for her agent
        // it multiplies what the agent sent. An overflow is an evaluation
        // error, and an error counts as forbidden (D-0021), never as "no
        // forbid fired".
        let policy = r#"forbid(principal, action == Aprumo::Action::"folder.stamp", resource)
            when { principal is Aprumo::Agent && context.n * 1000000 > 5 };
            forbid(principal is Aprumo::Agent, action == Aprumo::Action::"folder.read", resource);"#;
        let (executor, mut client, top) = folders_with(&db, policy).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let stamp = |n: i64| app::FolderStampInput { n };
        // The positive control: the forbid does not hold, the agent may.
        executor
            .execute::<app::FolderStamp>(&mut client, ROOT_A, for_person(ANA), Some(top), &stamp(0))
            .await?;
        // The forbid holds: refused.
        let held = executor
            .execute::<app::FolderStamp>(&mut client, ROOT_A, for_person(ANA), Some(top), &stamp(1))
            .await;
        assert!(matches!(held, Err(ExecError::NotFound)), "{held:?}");
        // The forbid fails to evaluate: refused too.
        let overflow = executor
            .execute::<app::FolderStamp>(
                &mut client,
                ROOT_A,
                for_person(ANA),
                Some(top),
                &stamp(i64::MAX / 10),
            )
            .await;
        assert!(matches!(overflow, Err(ExecError::NotFound)), "{overflow:?}");
        // Ana herself, whatever she sends.
        executor
            .execute::<app::FolderStamp>(
                &mut client,
                ROOT_A,
                caller(ANA),
                Some(top),
                &stamp(i64::MAX / 10),
            )
            .await?;
        // A GET: the agent gets the same 404 as for nothing; Ana reads.
        let hidden = executor
            .read(&mut client, ROOT_A, for_person(ANA), "Folder", top)
            .await;
        assert!(matches!(hidden, Err(ExecError::NotFound)), "{hidden:?}");
        let missing = executor
            .read(&mut client, ROOT_A, for_person(ANA), "Folder", top + 1)
            .await;
        assert!(matches!(missing, Err(ExecError::NotFound)), "{missing:?}");
        executor
            .read(&mut client, ROOT_A, caller(ANA), "Folder", top)
            .await?;
        db.drop().await
    })
}

/// A root forbid closing `folder.mark` to agents, plainly.
const AGENTS_NEVER_MARK: &str =
    r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"folder.mark", resource);"#;
/// The same forbid failing to evaluate for an agent (an overflow): it counts
/// as forbidden (D-0021).
const AGENTS_MARK_FAILS: &str = r#"forbid(principal, action == Aprumo::Action::"folder.mark", resource)
    when { principal is Aprumo::Agent && 9223372036854775807 + 1 > 0 };"#;

/// With `policy`, Ana's agent and then Ana sweep a folder tagging another.
async fn sweeps(
    policy: &str,
) -> Result<(Result<(), ExecError>, Result<(), ExecError>), Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let (executor, mut client, top) = folders_with(&db, policy).await?;
    let kid = nest(&executor, &mut client, ANA, top).await?;
    executor
        .execute::<app::FolderTag>(
            &mut client,
            ROOT_A,
            caller(ANA),
            Some(top),
            &app::FolderTagInput { other: Id(kid) },
        )
        .await?;
    executor
        .delegate(
            &mut client,
            ROOT_A,
            caller(ANA),
            AGENT,
            &["editing"],
            soon(),
        )
        .await?;
    let mut sweep = async |who: Caller| {
        executor
            .execute::<app::FolderSweep>(
                &mut client,
                ROOT_A,
                who,
                Some(top),
                &app::FolderSweepInput {},
            )
            .await
            .map(|_| ())
    };
    let agent = sweep(for_person(ANA)).await;
    let ana = sweep(caller(ANA)).await;
    db.drop().await?;
    Ok((agent, ana))
}

#[test]
fn a_root_forbid_holds_for_an_agent_in_a_nested_operation() -> TestResult {
    run(async {
        // The positive control: no forbid, the agent sweeps.
        let (agent, ana) = sweeps("").await?;
        assert!(agent.is_ok(), "{agent:?}");
        assert!(ana.is_ok(), "{ana:?}");
        // The nested `mark` is forbidden to agents, plainly or by an error:
        // the agent's `sweep` is refused, Ana's is not.
        for policy in [AGENTS_NEVER_MARK, AGENTS_MARK_FAILS] {
            let (agent, ana) = sweeps(policy).await?;
            assert!(
                matches!(agent, Err(ExecError::Conflict)),
                "{policy}: {agent:?}"
            );
            assert!(ana.is_ok(), "{policy}: {ana:?}");
        }
        Ok(())
    })
}

#[test]
fn a_root_policy_never_names_a_group() -> TestResult {
    run(async {
        // What would let an agent's (or a person's) grants matter to a root
        // forbid: refused, so the agent holding no group as itself (D-0037)
        // changes no decision a root policy can make.
        let db = TestDb::fresh().await?;
        let policy = r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"folder.read", resource)
            unless { principal in Aprumo::Group::"editing" };"#;
        let refused = folders_with(&db, policy).await;
        let message = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(message.contains("Aprumo::Group"), "{message}");
        db.drop().await
    })
}

#[test]
fn a_root_permit_alone_can_allow() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let policy = r#"permit(principal, action == Aprumo::Action::"folder.look", resource);"#;
        let (executor, mut client, top) = folders_with(&db, policy).await?;
        // Carla has no role and no grant: only the root permit allows her.
        executor
            .execute::<app::FolderLook>(
                &mut client,
                ROOT_A,
                caller(CARLA),
                Some(top),
                &app::FolderLookInput {},
            )
            .await?;
        // Without such a permit, she holds `editing` nowhere: refused before
        // any Object.
        let input = app::FolderWriteInput { body: "x".into() };
        let refused = executor
            .execute::<app::FolderWrite>(&mut client, ROOT_A, caller(CARLA), Some(top), &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn an_agent_needs_its_person_among_the_callers() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["viewing"],
                soon(),
            )
            .await?;
        // `ping` allows agents, but only Contacts: not an agent for Ana.
        let refused = executor
            .execute::<app::FolderPing>(
                &mut client,
                ROOT_A,
                for_person(ANA),
                Some(top),
                &app::FolderPingInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn an_agent_signs_in_only_while_its_person_can() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        let input = app::FolderNestInput {
            name: "x".into(),
            parent: Id(a),
        };
        executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(BRUNO), None, &input)
            .await?;
        // Bruno's only identity is removed: his agent does not sign in.
        let bruno = Identity {
            iss: ISSUER,
            sub: "bruno-0",
        };
        executor
            .remove_identity(&mut client, ROOT_A, caller(ANA), bruno)
            .await?;
        let gone = executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(BRUNO), None, &input)
            .await;
        assert!(matches!(gone, Err(ExecError::Unauthenticated)), "{gone:?}");
        // Linked again, the same delegation counts again.
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                caller(ANA),
                bruno,
                IdentityOf::Existing(BRUNO),
            )
            .await?;
        executor
            .execute::<app::FolderNest>(&mut client, ROOT_A, for_person(BRUNO), None, &input)
            .await?;
        db.drop().await
    })
}

#[test]
fn a_delegation_lasts_at_most_the_written_ceiling() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, _top) = folders(&db).await?;
        let too_long = std::time::SystemTime::now()
            + aprumo_postgres::executor::MAX_DELEGATION
            + std::time::Duration::from_secs(60);
        let refused = executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(ANA),
                AGENT,
                &["editing"],
                too_long,
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}

// --- C1 (plan 0.4): the intersection of design §12.1 -----------------------

/// `who`'s agent reads folder `id`.
async fn agent_reads(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    id: u128,
) -> Result<(), ExecError> {
    executor
        .read(client, ROOT_A, for_person(who), "Folder", id)
        .await
        .map(|_| ())
}

/// `who`'s agent creates a folder under `parent`.
async fn agent_nests(
    executor: &Executor,
    client: &mut Client,
    who: Principal,
    parent: u128,
) -> Result<(), ExecError> {
    let input = app::FolderNestInput {
        name: "by agent".into(),
        parent: Id(parent),
    };
    executor
        .execute::<app::FolderNest>(client, ROOT_A, for_person(who), None, &input)
        .await
        .map(|_| ())
}

#[test]
fn an_agent_without_a_group_its_person_holds_by_grant_is_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        // Bruno holds `editing` by a grant on A only, and `tidying` by a
        // role. He delegates `tidying`, not `editing`.
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "tidier", BRUNO)
            .await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["tidying"],
                soon(),
            )
            .await?;
        // Bruno himself works in A.
        nest(&executor, &mut client, BRUNO, a).await?;
        executor
            .read(&mut client, ROOT_A, caller(BRUNO), "Folder", a)
            .await?;
        // His agent does not: not an Operation (refused before any Object)...
        let refused = agent_nests(&executor, &mut client, BRUNO, a).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        // ...and not a read (the same answer as a missing folder).
        let hidden = agent_reads(&executor, &mut client, BRUNO, a).await;
        let missing = agent_reads(&executor, &mut client, BRUNO, a ^ 0xffff).await;
        assert!(matches!(hidden, Err(ExecError::NotFound)), "{hidden:?}");
        assert!(matches!(missing, Err(ExecError::NotFound)), "{missing:?}");
        // The positive control: with `editing` delegated, the same agent
        // works in A, by the same grant.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        agent_nests(&executor, &mut client, BRUNO, a).await?;
        agent_reads(&executor, &mut client, BRUNO, a).await?;
        db.drop().await
    })
}

#[test]
fn an_agent_loses_a_grant_its_person_loses_at_the_next_call_reads_included() -> TestResult {
    run(async {
        // Reinforces `an_agent_loses_what_its_person_loses_and_expires`:
        // reads too, one grant of two, and the same delegation counting
        // again once the grant is back (nothing is copied at delegation).
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        share(&executor, &mut client, ANA, b, BRUNO).await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        agent_nests(&executor, &mut client, BRUNO, a).await?;
        agent_reads(&executor, &mut client, BRUNO, a).await?;
        // Ana takes back A: the agent's next calls on A are refused, on B
        // they still work.
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        let read = agent_reads(&executor, &mut client, BRUNO, a).await;
        assert!(matches!(read, Err(ExecError::NotFound)), "{read:?}");
        // Under a parent it may not use, the generic conflict (as for a
        // missing parent).
        let nested = agent_nests(&executor, &mut client, BRUNO, a).await;
        let missing = agent_nests(&executor, &mut client, BRUNO, a ^ 0xffff).await;
        assert!(matches!(nested, Err(ExecError::Conflict)), "{nested:?}");
        assert!(matches!(missing, Err(ExecError::Conflict)), "{missing:?}");
        agent_nests(&executor, &mut client, BRUNO, b).await?;
        agent_reads(&executor, &mut client, BRUNO, b).await?;
        // And B: Bruno holds `editing` nowhere, the agent neither.
        unshare(&executor, &mut client, ANA, b, BRUNO).await?;
        let nested = agent_nests(&executor, &mut client, BRUNO, b).await;
        assert!(matches!(nested, Err(ExecError::Denied)), "{nested:?}");
        let read = agent_reads(&executor, &mut client, BRUNO, b).await;
        assert!(matches!(read, Err(ExecError::NotFound)), "{read:?}");
        // The grant back: the same delegation counts again.
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        agent_nests(&executor, &mut client, BRUNO, a).await?;
        agent_reads(&executor, &mut client, BRUNO, a).await?;
        db.drop().await
    })
}

#[test]
fn a_delegation_with_a_group_its_person_lacks_is_refused_whole() -> TestResult {
    run(async {
        // Reinforces `an_agent_acts_with_the_delegated_part_of_its_persons_authority`
        // (a group held nowhere): one group lacking among held ones, refused
        // whole and writing nothing; a group held only by a grant; a group
        // lost since; an agent delegating.
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        // Bruno holds `editing` by a grant on A and `tidying` by a role; he
        // delegates `tidying` first.
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "tidier", BRUNO)
            .await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["tidying"],
                soon(),
            )
            .await?;
        // A declared group he lacks (`sharing`, `watching`) beside groups he
        // holds: refused whole.
        for groups in [
            &["editing", "sharing"][..],
            &["sharing", "editing", "tidying"][..],
            &["watching", "editing"][..],
        ] {
            let escalating = executor
                .delegate(&mut client, ROOT_A, caller(BRUNO), AGENT, groups, soon())
                .await;
            assert!(
                matches!(escalating, Err(ExecError::Denied)),
                "{groups:?}: {escalating:?}"
            );
        }
        // Nothing was written: the stored delegation is exactly the earlier one.
        assert_eq!(
            delegated_groups(&mut client, BRUNO).await?,
            Some(vec!["tidying".to_owned()])
        );
        // Bruno now gets `sharing` by a role: his agent still does not use it
        // (nothing of the refused delegation was kept), and still tidies.
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "helper", BRUNO)
            .await?;
        let refused = hint(&executor, &mut client, for_person(BRUNO), a).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        hint(&executor, &mut client, caller(BRUNO), a).await?;
        executor
            .execute::<app::FolderDust>(
                &mut client,
                ROOT_A,
                for_person(BRUNO),
                Some(a),
                &app::FolderDustInput {},
            )
            .await?;
        // A group held only by a grant (on A) may be delegated.
        executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await?;
        agent_nests(&executor, &mut client, BRUNO, a).await?;
        // Carla holds nothing: refused, and no delegation exists after it
        // (her agent does not sign in).
        let carla = executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(CARLA),
                AGENT,
                &["editing"],
                soon(),
            )
            .await;
        assert!(matches!(carla, Err(ExecError::Denied)), "{carla:?}");
        assert_eq!(delegated_groups(&mut client, CARLA).await?, None);
        let none = agent_nests(&executor, &mut client, CARLA, a).await;
        assert!(matches!(none, Err(ExecError::Unauthenticated)), "{none:?}");
        // The agent never delegates on, not even what its person holds.
        let by_agent = executor
            .delegate(
                &mut client,
                ROOT_A,
                for_person(BRUNO),
                AGENT,
                &["editing"],
                soon(),
            )
            .await;
        assert!(matches!(by_agent, Err(ExecError::Denied)), "{by_agent:?}");
        // "Held" is now: once the grant is gone, Bruno cannot delegate it.
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        let lost = executor
            .delegate(
                &mut client,
                ROOT_A,
                caller(BRUNO),
                AGENT,
                &["editing", "tidying"],
                soon(),
            )
            .await;
        assert!(matches!(lost, Err(ExecError::Denied)), "{lost:?}");
        assert_eq!(
            delegated_groups(&mut client, BRUNO).await?,
            Some(vec!["editing".to_owned()])
        );
        db.drop().await
    })
}

/// `who` runs `hint` (group `sharing`) on `folder`.
async fn hint(
    executor: &Executor,
    client: &mut Client,
    who: Caller,
    folder: u128,
) -> Result<(), ExecError> {
    executor
        .execute::<app::FolderHint>(client, ROOT_A, who, Some(folder), &app::FolderHintInput {})
        .await
        .map(|_| ())
}

/// The groups `person` delegated to [`AGENT`], as stored.
async fn delegated_groups(
    client: &mut Client,
    person: Principal,
) -> Result<Option<Vec<String>>, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let stored = aprumo_postgres::roles::delegation(&tx, ROOT_A, person, AGENT).await?;
    tx.commit().await?;
    Ok(stored.map(|d| d.groups.into_iter().collect()))
}

#[test]
fn a_path_never_tells_what_it_goes_through() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let here = nest(&executor, &mut client, ANA, top).await?;
        let empty = nest(&executor, &mut client, ANA, top).await?;
        let full = nest(&executor, &mut client, ANA, top).await?;
        nest(&executor, &mut client, ANA, full).await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "watcher", CARLA)
            .await?;
        // Carla reads no Folder: a missing one, one with no children and one
        // with children all look the same.
        let mut answers = Vec::new();
        for other in [0xdead_beef, empty, full] {
            let input = app::FolderTraceInput { other: Id(other) };
            let answer = executor
                .execute::<app::FolderTrace>(&mut client, ROOT_A, caller(CARLA), Some(here), &input)
                .await;
            answers.push(format!("{answer:?}"));
        }
        assert_eq!(
            answers[0],
            format!("{:?}", Err::<(), _>(ExecError::Conflict))
        );
        assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
        // Ana reads them: her path goes through.
        let input = app::FolderTraceInput { other: Id(empty) };
        executor
            .execute::<app::FolderTrace>(&mut client, ROOT_A, caller(ANA), Some(here), &input)
            .await?;
        db.drop().await
    })
}

#[test]
fn a_contact_reads_only_what_is_linked_to_it() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // Anyone may read a Folder by the root policy; a Contact still only
        // reaches what is linked to it (a base forbid).
        let (executor, mut client, top) = folders_with(
            &db,
            r#"permit(principal, action == Aprumo::Action::"folder.read", resource);"#,
        )
        .await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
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
        let input = app::FolderInviteInput {
            who: Id(contact.id),
        };
        executor
            .execute::<app::FolderInvite>(&mut client, ROOT_A, caller(ANA), Some(a), &input)
            .await?;
        executor
            .read(&mut client, ROOT_A, caller(contact), "Folder", a)
            .await?;
        let unlinked = executor
            .read(&mut client, ROOT_A, caller(contact), "Folder", b)
            .await;
        assert!(matches!(unlinked, Err(ExecError::NotFound)), "{unlinked:?}");
        db.drop().await
    })
}

#[test]
fn a_grant_reads_its_subtree_until_revoked() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let b = nest(&executor, &mut client, ANA, top).await?;
        let a1 = nest(&executor, &mut client, ANA, a).await?;
        share(&executor, &mut client, ANA, a, BRUNO).await?;
        // The grant on A reaches A and what is under it; not a sibling.
        executor
            .read(&mut client, ROOT_A, caller(BRUNO), "Folder", a)
            .await?;
        executor
            .read(&mut client, ROOT_A, caller(BRUNO), "Folder", a1)
            .await?;
        let sibling = executor
            .read(&mut client, ROOT_A, caller(BRUNO), "Folder", b)
            .await;
        assert!(matches!(sibling, Err(ExecError::NotFound)), "{sibling:?}");
        // Revoked: the next read is refused, under A too.
        unshare(&executor, &mut client, ANA, a, BRUNO).await?;
        for id in [a, a1] {
            let gone = executor
                .read(&mut client, ROOT_A, caller(BRUNO), "Folder", id)
                .await;
            assert!(matches!(gone, Err(ExecError::NotFound)), "{gone:?}");
        }
        db.drop().await
    })
}

/// Every Object's path, by id, as text (`a.b.c`, ids in hex).
async fn paths(client: &mut Client) -> Result<Vec<(u128, Option<u128>, String)>, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let rows = tx
        .query(
            "SELECT id::text, parent::text, path::text FROM aprumo.objects ORDER BY id",
            &[],
        )
        .await?;
    tx.commit().await?;
    let mut out = Vec::new();
    for row in rows {
        let id: String = row.try_get(0)?;
        let parent: Option<String> = row.try_get(1)?;
        let path: String = row.try_get(2)?;
        let id = aprumo::wire::parse_uuid(&id).ok_or("id")?;
        let parent = parent.and_then(|p| aprumo::wire::parse_uuid(&p));
        out.push((id, parent, path));
    }
    Ok(out)
}

/// Each path is the parent's plus the Object's own id in 32 hex digits.
fn coherent(rows: &[(u128, Option<u128>, String)]) -> Result<(), String> {
    for (id, parent, path) in rows {
        let own = format!("{id:032x}");
        let expected = match parent {
            None => own,
            Some(p) => {
                let parent_path = rows
                    .iter()
                    .find(|(i, _, _)| i == p)
                    .map(|(_, _, path)| path.clone())
                    .ok_or("parent missing")?;
                format!("{parent_path}.{own}")
            }
        };
        if *path != expected {
            return Err(format!("{id:032x}: {path} != {expected}"));
        }
    }
    Ok(())
}

#[test]
fn a_path_is_the_parents_plus_its_own_id_and_never_changes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        let a1 = nest(&executor, &mut client, ANA, a).await?;
        let rows = paths(&mut client).await?;
        coherent(&rows)?;
        let deep = rows.iter().find(|(id, _, _)| *id == a1).ok_or("a1")?;
        assert_eq!(deep.2, format!("{top:032x}.{a:032x}.{a1:032x}"));
        // The path never changes (it is the subtree of every grant above).
        let tx = begin_root(&mut client, ROOT_A).await?;
        let moved = tx
            .execute(
                "UPDATE aprumo.objects SET path = path WHERE id = $1::text::uuid",
                &[&common::uuid(a1)],
            )
            .await;
        assert!(moved.is_ok(), "an unchanged path may be written back");
        let changed = tx
            .execute(
                "UPDATE aprumo.objects SET path = 'x' WHERE id = $1::text::uuid",
                &[&common::uuid(a1)],
            )
            .await;
        let error = changed.err().ok_or("a path changed")?;
        assert_eq!(sqlstate(&error), Some("AP007"));
        db.drop().await
    })
}

#[test]
fn the_path_migration_fills_existing_objects() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let a = nest(&executor, &mut client, ANA, top).await?;
        nest(&executor, &mut client, ANA, a).await?;
        // As before migration 9: no path; then migrate again.
        let mut admin = db.connect_as(Role::Admin).await?;
        admin
            .batch_execute(
                "DROP TRIGGER object_path ON aprumo.objects;
                 DROP TRIGGER object_path_kept ON aprumo.objects;
                 DROP FUNCTION aprumo.object_path();
                 DROP FUNCTION aprumo.object_path_kept();
                 ALTER TABLE aprumo.objects DROP COLUMN path;
                 DELETE FROM aprumo.migrations WHERE version = 9;",
            )
            .await?;
        aprumo_postgres::migrate(&mut admin).await?;
        let rows = paths(&mut client).await?;
        assert!(rows.len() >= 3, "{rows:?}");
        coherent(&rows)?;
        db.drop().await
    })
}

#[test]
fn an_object_id_never_changes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client, top) = folders(&db).await?;
        let leaf = nest(&executor, &mut client, ANA, top).await?;
        // A leaf nothing points to: changing its id would leave its path
        // stale.
        let tx = begin_root(&mut client, ROOT_A).await?;
        let moved = tx
            .execute(
                "UPDATE aprumo.objects SET id = gen_random_uuid() WHERE id = $1::text::uuid",
                &[&common::uuid(leaf)],
            )
            .await;
        let error = moved.err().ok_or("an id changed")?;
        assert_eq!(sqlstate(&error), Some("AP007"));
        db.drop().await
    })
}

#[test]
fn ltree_elsewhere_stops_the_migration_with_a_clear_message() -> TestResult {
    run(async {
        let refused = TestDb::fresh_after("CREATE EXTENSION ltree SCHEMA public;").await;
        let message = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(message.contains("AP008"), "{message}");
        Ok(())
    })
}

#[test]
fn the_root_checks_are_on_after_the_migrations() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let client = db.connect_as(Role::Admin).await?;
        // 0009 turns them off for its backfill: they must be back on ('O').
        let rows = client
            .query(
                "SELECT tgname, tgenabled::text FROM pg_trigger
                 WHERE tgrelid = 'aprumo.objects'::regclass
                   AND tgname IN ('one_root_per_transaction', 'root_unchanged')
                 ORDER BY tgname",
                &[],
            )
            .await?;
        let found: Vec<(String, String)> = rows
            .iter()
            .map(|r| Ok((r.try_get(0)?, r.try_get(1)?)))
            .collect::<Result<_, tokio_postgres::Error>>()?;
        assert_eq!(
            found,
            [
                ("one_root_per_transaction".to_owned(), "O".to_owned()),
                ("root_unchanged".to_owned(), "O".to_owned()),
            ]
        );
        db.drop().await
    })
}
