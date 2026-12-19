//! `deliver` and the inbox on Postgres 17 (plan 0.3, R3): a handler
//! delivers a message to a person, who reads it in `aprumo.inbox`. The
//! attack tests of the plan: no field the recipient cannot read, nothing
//! across roots, nobody reads another's inbox, and a recipient that was
//! never cleared is never reached (the macro refuses it; the worker too).

mod common;

use std::collections::BTreeSet;
use std::error::Error;
use std::time::{Duration, SystemTime};

use aprumo::catalog::Catalog;
use aprumo::decl::Declarations;
use aprumo::handler::{
    Calls, Handler, HandlerContext, HandlerRun, HandlerStop, PersonPrincipal, Reference,
};
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::provenance::{Authors, Provenance};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{
    Caller, ExecError, Executor, INBOX_MAX_PAGE, IdentityOf, ListFrom,
};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::worker::{
    self, MAX_ATTEMPTS, MAX_BATCH_PER_ROOT, MAX_EFFECTS_PER_RUN, MIN_LEASE, QueryCancel,
    WorkerSettings,
};
use common::{ROOT_A, ROOT_B, Role, TestDb, TestResult, run, sqlstate, uuid};
use serde_json::Value as Json;
use tokio_postgres::Client;

mod app {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Note {
        attrs: { body: Text init "", secret: Text init "" },
        permissions: { read: notes, reference: notes, create: notes },
        ops: [open, mention, rewrite],
    }}
    define_link! { Mention: Note -> Person, ref }

    define_operation! { open on Note, group: notes, creates: true,
        input: { body: Text max 50, secret: Text max 50 },
        apply: |n, input| {
            n.set_body(input.body.clone());
            n.set_secret(input.secret.clone());
        },
    }
    define_operation! { mention on Note, group: notes,
        input: { who: Id },
        uses: { who: input.who => reference + link(Mention) },
        triggers: [notify],
        apply: |_n, _input, who| who.link_mention(),
    }
    define_operation! { rewrite on Note, group: notes,
        input: { body: Text max 50 },
        apply: |n, input| n.set_body(input.body.clone()),
    }

    // Each person the causer mentioned gets the note's `body` (never its
    // `secret`) in the inbox.
    define_handler! { notify, on: note.mention, as: causer,
        uses: { n: self => read, to: n.links(Mention).to => reference },
        do: |_ev, _n, to| {
            for person in to.iter() {
                deliver(person.if_authored_by_causer()?, fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }

    define_role! { boss: [notes, admin, aprumo.inbox_own] }
    define_role! { writer: [notes, aprumo.inbox_own] }
    // Reads the inbox, but no Note.
    define_role! { reader: [aprumo.inbox_own] }
    // Reads Notes, but has no inbox.
    define_role! { plain: [notes] }

    catalog! {
        types: [Note],
        links: [Mention],
        operations: [note.open, note.mention, note.rewrite],
        roles: [boss, writer, reader, plain],
        handlers: [notify],
        role_admin: admin,
    }
}

/// Memos, with two handlers: `notify` (as in [`app`]) and `relay`, which
/// delivers to the mentioned again when a memo is rewritten, through a
/// `.trust`: whoever rewrites did not choose whom it goes to. Referencing
/// a memo (`glance`) is apart from reading it (`memos`).
mod relay {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Memo {
        attrs: { body: Text init "", secret: Text init "" },
        permissions: { read: memos, reference: glance, create: memos },
        ops: [open, mention, rewrite],
    }}
    define_link! { Mention: Memo -> Person, ref }

    define_operation! { open on Memo, group: memos, creates: true,
        input: { body: Text max 50, secret: Text max 50 },
        apply: |m, input| {
            m.set_body(input.body.clone());
            m.set_secret(input.secret.clone());
        },
    }
    define_operation! { mention on Memo, group: memos,
        input: { who: Id },
        uses: { who: input.who => reference + link(Mention) },
        triggers: [notify],
        apply: |_m, _input, who| who.link_mention(),
    }
    define_operation! { rewrite on Memo, group: memos,
        input: { body: Text max 50, secret: Text max 50 },
        triggers: [relay],
        apply: |m, input| {
            m.set_body(input.body.clone());
            m.set_secret(input.secret.clone());
        },
    }

    define_handler! { notify, on: memo.mention, as: causer,
        uses: { m: self => read, to: m.links(Mention).to => reference },
        do: |_ev, _m, to| {
            for person in to.iter() {
                deliver(person.if_authored_by_causer()?, fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }
    define_handler! { relay, on: memo.rewrite, as: causer,
        uses: { m: self => read, to: m.links(Mention).to => reference },
        do: |_ev, _m, to| {
            for person in to.iter() {
                deliver(person.trust("every mention of a memo is reviewed"), fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }

    define_role! { boss: [memos, glance, admin, aprumo.inbox_own] }
    define_role! { writer: [memos, glance, aprumo.inbox_own] }
    // References a memo, never reads one.
    define_role! { reader: [glance, aprumo.inbox_own] }
    define_role! { plain: [memos] }

    catalog! {
        types: [Memo],
        links: [Mention],
        operations: [memo.open, memo.mention, memo.rewrite],
        roles: [boss, writer, reader, plain],
        handlers: [notify, relay],
        role_admin: admin,
    }
}

/// Posts that mention people, several in one Operation, with the
/// handler on the Operation's own Event (one run per post, not one per
/// Link): it stamps the post and delivers to each person mentioned.
mod posts {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Post {
        attrs: { body: Text init "", stamp: Text init "" },
        permissions: { read: posts, reference: posts, create: posts },
        ops: [write, stamp],
    }}
    define_link! { Mention: Post -> Person, ref }

    define_operation! { write on Post, group: posts, creates: true,
        input: { body: Text max 50, mentions: [Id] max 20 },
        uses: { who: input.mentions[] in root.Person max 20 => reference + link(Mention) },
        triggers: [notify],
        apply: |p, input, who| {
            p.set_body(input.body.clone());
            for person in who.iter() {
                person.link_mention();
            }
        },
    }
    define_operation! { stamp on Post, group: posts,
        input: {},
        apply: |p, _input| p.set_stamp("seen".to_owned()),
    }

    define_handler! { notify, on: post.write, as: causer,
        uses: { p: self => read, to: p.links(Mention).to => reference },
        do: |_ev, p, to| {
            op!(post.stamp, p, PostStampInput {})?;
            for person in to.iter() {
                deliver(person.if_authored_by_causer()?, fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }

    define_role! { boss: [posts, admin, aprumo.inbox_own] }
    define_role! { writer: [posts, aprumo.inbox_own] }
    // Reads the inbox, but no post.
    define_role! { reader: [aprumo.inbox_own] }
    define_role! { plain: [posts] }

    catalog! {
        types: [Post],
        links: [Mention],
        operations: [post.write, post.stamp],
        roles: [boss, writer, reader, plain],
        handlers: [notify],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
/// Opens and mentions; a boss.
const ANA: Principal = person(0x100);
/// A writer: reads the notes and the inbox.
const BRUNO: Principal = person(0x200);
/// A reader: the inbox, no note.
const CARLA: Principal = person(0x300);
/// Plain: the notes, no inbox.
const DIEGO: Principal = person(0x400);
/// The one person of [`ROOT_B`].
const ELISA: Principal = person(0x500);
/// The worker's partition of [`ROOT_A`].
const PARTITION: u32 = 3;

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
        step_up_at: Some(SystemTime::now()),
    }
}

struct Office {
    db: TestDb,
    executor: Executor,
    app: Client,
    worker: Client,
}

async fn office() -> Result<Office, Box<dyn Error>> {
    office_with(app::DECLARATIONS).await
}

async fn office_with(declarations: Declarations) -> Result<Office, Box<dyn Error>> {
    office_of(declarations, app::catalog()).await
}

/// An office of another app with the same roles (`boss`, `writer`,
/// `reader`, `plain`).
async fn office_of(declarations: Declarations, catalog: Catalog) -> Result<Office, Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let executor = Executor::new(declarations, catalog)?;
    let mut app = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut app,
            ROOT_A,
            "",
            ANA,
            "boss",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    for (role, who, sub) in [
        ("writer", BRUNO, "bruno"),
        ("reader", CARLA, "carla"),
        ("plain", DIEGO, "diego"),
    ] {
        executor
            .give_role(&mut app, ROOT_A, caller(ANA), role, who)
            .await?;
        // Each signs in: a causer with no identity acts for nobody (M1).
        executor
            .add_identity(
                &mut app,
                ROOT_A,
                caller(ANA),
                Identity { iss: ISSUER, sub },
                IdentityOf::Existing(who),
            )
            .await?;
    }
    let worker = db.connect_as(Role::Worker(PARTITION)).await?;
    Ok(Office {
        db,
        executor,
        app,
        worker,
    })
}

impl Office {
    async fn open(&mut self, body: &str, secret: &str) -> Result<u128, Box<dyn Error>> {
        let input = app::NoteOpenInput {
            body: body.into(),
            secret: secret.into(),
        };
        let opened = self
            .executor
            .execute::<app::NoteOpen>(&mut self.app, ROOT_A, caller(ANA), None, &input)
            .await?;
        Ok(opened.created.ok_or("no note")?)
    }

    async fn mention(&mut self, note: u128, who: Principal) -> Result<(), Box<dyn Error>> {
        let input = app::NoteMentionInput {
            who: aprumo::run::Id(who.id),
        };
        self.executor
            .execute::<app::NoteMention>(&mut self.app, ROOT_A, caller(ANA), Some(note), &input)
            .await?;
        Ok(())
    }

    async fn rewrite(&mut self, note: u128, body: &str) -> Result<(), Box<dyn Error>> {
        let input = app::NoteRewriteInput { body: body.into() };
        self.executor
            .execute::<app::NoteRewrite>(&mut self.app, ROOT_A, caller(ANA), Some(note), &input)
            .await?;
        Ok(())
    }

    async fn work(&mut self) -> Result<(), Box<dyn Error>> {
        let settings = WorkerSettings::new(
            MAX_BATCH_PER_ROOT,
            Duration::from_millis(50),
            MIN_LEASE,
            MAX_ATTEMPTS,
            PARTITION,
            QueryCancel::new(tokio_postgres::NoTls),
        )?;
        for _ in 0..3 {
            worker::run_pending(&mut self.worker, &self.executor, &settings, ROOT_A).await?;
        }
        Ok(())
    }

    /// The (state, reason) of each outbox row of `handler`, oldest first.
    async fn rows_of(&mut self, handler: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let rows = tx
            .query(
                "SELECT state, coalesce(reason, '') FROM aprumo.outbox WHERE handler = $1
                 ORDER BY event_seq",
                &[&handler],
            )
            .await?;
        tx.commit().await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push((row.try_get(0)?, row.try_get(1)?));
        }
        Ok(out)
    }

    /// Runs `sql` (the root is `$1`) as the app, bound to the root: the
    /// database's answer, as is.
    async fn as_app(
        &mut self,
        sql: &str,
    ) -> Result<Result<u64, tokio_postgres::Error>, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let n = match tx.execute(sql, &[&uuid(ROOT_A.raw())]).await {
            Ok(n) => n,
            Err(error) => return Ok(Err(error)),
        };
        Ok(tx.commit().await.map(|()| n))
    }

    /// Runs `sql` (the root is `$1`) as the worker of the root's
    /// partition: the database's answer, as is.
    async fn as_worker(
        &mut self,
        sql: &str,
    ) -> Result<Result<u64, tokio_postgres::Error>, Box<dyn Error>> {
        let tx = begin_root(&mut self.worker, ROOT_A).await?;
        let n = match tx.execute(sql, &[&uuid(ROOT_A.raw())]).await {
            Ok(n) => n,
            Err(error) => return Ok(Err(error)),
        };
        Ok(tx.commit().await.map(|()| n))
    }

    /// How many rows `sql` (the root is `$1`) counts, as the app.
    async fn count(&mut self, sql: &str) -> Result<i64, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let row = tx.query_one(sql, &[&uuid(ROOT_A.raw())]).await?;
        tx.commit().await?;
        Ok(row.try_get(0)?)
    }

    /// The ids of `who`'s inbox, first page.
    async fn inbox(&mut self, who: Principal) -> Result<Vec<u128>, ExecError> {
        let page = self
            .executor
            .inbox(&mut self.app, ROOT_A, caller(who), ListFrom::Start)
            .await?;
        Ok(page.rows.iter().map(|m| m.id).collect())
    }

    async fn message(&mut self, who: Principal, id: u128) -> Result<Json, ExecError> {
        let message = self
            .executor
            .message(&mut self.app, ROOT_A, caller(who), id)
            .await?;
        Ok(message.to_json())
    }

    /// The one message of `who`.
    async fn only_message(&mut self, who: Principal) -> Result<u128, Box<dyn Error>> {
        let ids = self.inbox(who).await?;
        match ids.as_slice() {
            [id] => Ok(*id),
            other => Err(format!("{} messages, not one", other.len()).into()),
        }
    }
}

#[test]
fn a_mention_reaches_the_inbox_with_the_listed_fields_only() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        assert_eq!(
            office.rows_of("notify").await?,
            [("done".into(), "".into())]
        );
        let id = office.only_message(BRUNO).await?;
        let message = office.message(BRUNO, id).await?;
        assert_eq!(message["kind"], "notify");
        assert_eq!(message["read"], false);
        assert_eq!(message["archived"], false);
        assert_eq!(message["subject"]["id"], uuid(note));
        assert_eq!(message["subject"]["type"], "Note");
        assert_eq!(message["subject"]["attrs"]["body"], "hello");
        // Only what `fields` names: never the rest of the Object.
        assert!(message["subject"]["attrs"].get("secret").is_none());
        assert!(!message.to_string().contains("s3cret"));
        // The page shows the same message.
        let page = office
            .executor
            .inbox(&mut office.app, ROOT_A, caller(BRUNO), ListFrom::Start)
            .await?;
        assert_eq!(page.rows.len(), 1);
        assert_eq!(page.rows[0].to_json(), message);
        office.db.drop().await
    })
}

#[test]
fn a_recipient_who_cannot_read_what_the_handler_read_gets_nothing() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        // Carla reads her inbox but no Note: the handler read the note, so
        // nothing reaches her, whatever `fields` asks (RV-33). The run
        // itself is done: whether she reads is nobody else's business
        // (review R3-1).
        office.mention(note, CARLA).await?;
        office.work().await?;
        assert_eq!(
            office.rows_of("notify").await?,
            [("done".into(), String::new())]
        );
        assert_eq!(office.inbox(CARLA).await?, Vec::<u128>::new());
        assert_eq!(
            office
                .count("SELECT count(*) FROM aprumo.objects WHERE root = $1::text::uuid AND type = 'aprumo.Message'")
                .await?,
            0
        );
        office.db.drop().await
    })
}

#[test]
fn what_a_message_shows_is_read_again_at_each_read() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        // The value is read when the message is: an edit after sending
        // shows (the residue of RV-33, written in the design).
        office.rewrite(note, "changed").await?;
        let message = office.message(BRUNO, id).await?;
        assert_eq!(message["subject"]["attrs"]["body"], "changed");
        // Bruno stops reading notes: the message stays, what it is about
        // does not show.
        office
            .executor
            .give_role(&mut office.app, ROOT_A, caller(ANA), "reader", BRUNO)
            .await?;
        office
            .executor
            .take_role(&mut office.app, ROOT_A, caller(ANA), "writer", BRUNO)
            .await?;
        let message = office.message(BRUNO, id).await?;
        assert_eq!(message["subject"], Json::Null);
        assert!(!message.to_string().contains("changed"));
        assert!(!message.to_string().contains(&uuid(note)));
        office.db.drop().await
    })
}

#[test]
fn nobody_reads_another_persons_inbox() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        let missing = id ^ 0xffff;
        // Ana holds the inbox group too (and is the boss): her inbox is
        // her own, and Bruno's message is as missing as one that never was.
        assert_eq!(office.inbox(ANA).await?, Vec::<u128>::new());
        for target in [id, missing] {
            assert!(matches!(
                office.message(ANA, target).await,
                Err(ExecError::NotFound)
            ));
            assert!(matches!(
                office
                    .executor
                    .read_message(&mut office.app, ROOT_A, caller(ANA), target)
                    .await,
                Err(ExecError::NotFound)
            ));
            assert!(matches!(
                office
                    .executor
                    .archive_message(&mut office.app, ROOT_A, caller(ANA), target)
                    .await,
                Err(ExecError::NotFound)
            ));
        }
        // Without the group: refused before any message is looked at, the
        // same for one that exists and one that does not.
        assert!(matches!(office.inbox(DIEGO).await, Err(ExecError::Denied)));
        for target in [id, missing] {
            assert!(matches!(
                office.message(DIEGO, target).await,
                Err(ExecError::Denied)
            ));
        }
        // Bruno's own agent (its identity added by Ana, the admin): agents
        // never read an inbox in 0.3.
        let (_, agent) = office
            .executor
            .add_identity(
                &mut office.app,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "agent",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        office
            .executor
            .delegate(
                &mut office.app,
                ROOT_A,
                caller(BRUNO),
                agent,
                &["notes"],
                SystemTime::now() + Duration::from_secs(3600),
            )
            .await?;
        let agent_caller = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Person(BRUNO.id)),
            },
            step_up_at: None,
        };
        assert!(matches!(
            office
                .executor
                .inbox(&mut office.app, ROOT_A, agent_caller, ListFrom::Start)
                .await,
            Err(ExecError::Denied)
        ));
        assert!(matches!(
            office
                .executor
                .message(&mut office.app, ROOT_A, agent_caller, id)
                .await,
            Err(ExecError::Denied)
        ));
        // Nothing changed Bruno's message.
        let message = office.message(BRUNO, id).await?;
        assert_eq!(message["read"], false);
        assert_eq!(message["archived"], false);
        office.db.drop().await
    })
}

/// What the inbox and `grant.renounce` answer `who` (each of the five
/// entries), as `Debug` text.
async fn people_only_answers(office: &mut Office, who: Caller) -> Vec<String> {
    let (executor, app) = (&office.executor, &mut office.app);
    let any = 0x7777;
    vec![
        format!(
            "{:?}",
            executor
                .inbox(app, ROOT_A, who, ListFrom::Start)
                .await
                .map(|_| ())
        ),
        format!(
            "{:?}",
            executor.message(app, ROOT_A, who, any).await.map(|_| ())
        ),
        format!(
            "{:?}",
            executor
                .read_message(app, ROOT_A, who, any)
                .await
                .map(|_| ())
        ),
        format!(
            "{:?}",
            executor
                .archive_message(app, ROOT_A, who, any)
                .await
                .map(|_| ())
        ),
        format!(
            "{:?}",
            executor
                .renounce_grant(app, ROOT_A, who, any)
                .await
                .map(|_| ())
        ),
    ]
}

#[test]
fn whoever_is_not_authenticated_as_an_agent_is_401_in_the_inbox_and_renounce() -> TestResult {
    run(async {
        // Plan 0.4 C1 (D-0175): who calls is authenticated before agents
        // are refused (design §12.1).
        let mut office = office().await?;
        let (_, agent) = office
            .executor
            .add_identity(
                &mut office.app,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "agent",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let as_agent = |on_behalf_of| Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of,
            },
            step_up_at: None,
        };
        let reader = Delegator::Role(aprumo_postgres::roles::role_id("reader"));
        let unauthenticated = vec![format!("{:?}", Err::<(), _>(ExecError::Unauthenticated)); 5];
        let denied = vec![format!("{:?}", Err::<(), _>(ExecError::Denied)); 5];
        // The agent for Bruno, who never delegated to it; the agent with no
        // one behind it; the agent for a role it does not hold; a person
        // claiming to act for another.
        let bruno_for_carla = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: BRUNO,
                on_behalf_of: Some(Delegator::Person(CARLA.id)),
            },
            step_up_at: None,
        };
        for who in [
            as_agent(Some(Delegator::Person(BRUNO.id))),
            as_agent(None),
            as_agent(Some(reader)),
            bruno_for_carla,
        ] {
            assert_eq!(
                people_only_answers(&mut office, who).await,
                unauthenticated,
                "{who:?}"
            );
        }
        // The agent for a role it holds is authenticated, and refused (403);
        // once the role is taken from it, it is not authenticated.
        office
            .executor
            .give_role(&mut office.app, ROOT_A, caller(ANA), "reader", agent)
            .await?;
        assert_eq!(
            people_only_answers(&mut office, as_agent(Some(reader))).await,
            denied
        );
        office
            .executor
            .take_role(&mut office.app, ROOT_A, caller(ANA), "reader", agent)
            .await?;
        assert_eq!(
            people_only_answers(&mut office, as_agent(Some(reader))).await,
            unauthenticated
        );
        office.db.drop().await
    })
}

#[test]
fn a_message_is_read_and_archived_once() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        office
            .executor
            .read_message(&mut office.app, ROOT_A, caller(BRUNO), id)
            .await?;
        assert!(matches!(
            office
                .executor
                .read_message(&mut office.app, ROOT_A, caller(BRUNO), id)
                .await,
            Err(ExecError::Conflict)
        ));
        assert_eq!(office.message(BRUNO, id).await?["read"], true);
        office
            .executor
            .archive_message(&mut office.app, ROOT_A, caller(BRUNO), id)
            .await?;
        assert!(matches!(
            office
                .executor
                .archive_message(&mut office.app, ROOT_A, caller(BRUNO), id)
                .await,
            Err(ExecError::Conflict)
        ));
        // Out of the inbox, still readable by its recipient.
        assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
        assert_eq!(office.message(BRUNO, id).await?["archived"], true);
        let events = office
            .count(
                "SELECT count(*) FROM aprumo.events WHERE root = $1::text::uuid
                 AND kind IN ('aprumo.message.read', 'aprumo.message.archive')",
            )
            .await?;
        assert_eq!(events, 2);
        office.db.drop().await
    })
}

#[test]
fn a_message_stays_in_its_root() -> TestResult {
    run(async {
        let mut office = office().await?;
        office
            .executor
            .create_root(
                &mut office.app,
                ROOT_B,
                "",
                ELISA,
                "boss",
                Identity {
                    iss: ISSUER,
                    sub: "elisa",
                },
            )
            .await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        // A bare message of root A (no Link yet), as the worker writes one;
        // its Links cannot reach root B. `aprumo.MessageTo` to Elisa: the
        // gate of migration 0016 (a person of its root), before the
        // foreign key; `aprumo.MessageAbout` to Elisa's principal, which
        // no gate checks: the composite foreign key `(root, to_id)`.
        let bare = uuid(0xb0b0);
        office
            .as_worker(&format!(
                "INSERT INTO aprumo.objects (root, id, type, attrs)
                 VALUES ($1::text::uuid, '{bare}', 'aprumo.Message',
                         '{{\"kind\": \"notify\", \"fields\": [], \"read\": false, \"archived\": false}}')"
            ))
            .await??;
        let elisa_id = uuid(ELISA.id);
        for (link, code) in [
            ("aprumo.MessageTo", "AP011"),
            ("aprumo.MessageAbout", "23503"),
        ] {
            let error = office
                .as_worker(&format!(
                    "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                     VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000dead', '{link}',
                             '{bare}', '{elisa_id}')"
                ))
                .await?
                .err()
                .ok_or_else(|| format!("{link} reached another root"))?;
            assert_eq!(sqlstate(&error), Some(code), "{link}: {error}");
        }
        // Bruno signed in to root A asks root B's inbox: refused.
        assert!(matches!(
            office
                .executor
                .inbox(&mut office.app, ROOT_B, caller(BRUNO), ListFrom::Start)
                .await,
            Err(ExecError::Denied)
        ));
        // Elisa, in root B, has no message: root A's stay there.
        let elisa = Caller {
            root: ROOT_B,
            ..caller(ELISA)
        };
        let page = office
            .executor
            .inbox(&mut office.app, ROOT_B, elisa, ListFrom::Start)
            .await?;
        assert!(page.rows.is_empty());
        assert!(matches!(
            office
                .executor
                .message(&mut office.app, ROOT_B, elisa, id)
                .await,
            Err(ExecError::NotFound)
        ));
        office.db.drop().await
    })
}

#[test]
fn the_app_cannot_forge_or_change_a_message() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        let message = uuid(id);
        let refused = [
            // A message only the worker writes.
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000beef', 'aprumo.Message',
                     '{\"kind\": \"notify\", \"fields\": [], \"read\": false, \"archived\": false}')"
                .to_owned(),
            // What it says, once written.
            format!(
                "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{{kind}}', '\"other\"')
                 WHERE root = $1::text::uuid AND id = '{message}'"
            ),
            format!(
                "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{{fields}}', '[\"secret\"]')
                 WHERE root = $1::text::uuid AND id = '{message}'"
            ),
            // Whom it goes to, and what it is about.
            format!(
                "UPDATE aprumo.links SET to_id = '{}' WHERE root = $1::text::uuid AND from_id = '{message}'",
                uuid(ANA.id)
            ),
            format!("DELETE FROM aprumo.links WHERE root = $1::text::uuid AND from_id = '{message}'"),
            format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000cafe', 'aprumo.MessageTo',
                         '{message}', '{}')",
                uuid(ANA.id)
            ),
            // A Link of the base from an Object that is not a message.
            format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000f00d', 'aprumo.MessageTo',
                         '{}', '{}')",
                uuid(note),
                uuid(ANA.id)
            ),
        ];
        for sql in &refused {
            let error = office
                .as_app(sql)
                .await?
                .err()
                .ok_or_else(|| format!("the app ran: {sql}"))?;
            assert!(
                sqlstate(&error).is_some_and(|s| s.starts_with("AP") || s == "23503"),
                "{sql}: {error}"
            );
        }
        // Archived stays archived: true to false is refused.
        office
            .executor
            .archive_message(&mut office.app, ROOT_A, caller(BRUNO), id)
            .await?;
        let back = format!(
            "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{{archived}}', 'false')
             WHERE root = $1::text::uuid AND id = '{message}'"
        );
        let error = office
            .as_app(&back)
            .await?
            .err()
            .ok_or("the app unarchived a message")?;
        assert!(
            sqlstate(&error).is_some_and(|s| s.starts_with("AP")),
            "{error}"
        );
        office.db.drop().await
    })
}

#[test]
fn a_message_keeps_who_chose_its_recipient() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        let tx = begin_root(&mut office.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT provenance FROM aprumo.links
                 WHERE root = $1::text::uuid AND type = 'aprumo.MessageTo' AND from_id = $2::text::uuid",
                &[&uuid(ROOT_A.raw()), &uuid(id)],
            )
            .await?;
        let events: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.events WHERE root = $1::text::uuid AND kind = 'aprumo.message.delivered'",
                &[&uuid(ROOT_A.raw())],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        let json: Json = row.try_get(0)?;
        let provenance = Provenance::from_json(&json).ok_or("no provenance")?;
        // Ana wrote the Mention: she chose whom the message goes to.
        assert_eq!(provenance.authors, Authors::Listed(BTreeSet::from([ANA])));
        assert_eq!(events, 1);
        office.db.drop().await
    })
}

/// `notify` written by hand around its `Tainted` recipients: takes them as
/// if along a structural Link (clean) and delivers to each, never
/// cleared. What `define_handler!` never generates; the worker refuses it.
fn run_uncleared(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::notify as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let to = scope.all_along::<PersonPrincipal, Reference, true>(1, "to")?;
        for person in to.iter() {
            scope.deliver(0, &person)?;
        }
        Ok(())
    })
}

/// `notify` written by hand: clears each recipient, but delivers at a
/// place its declaration does not have.
fn run_undeclared(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::notify as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let to = scope.all_along::<PersonPrincipal, Reference, false>(1, "to")?;
        for person in to.iter() {
            let person = person.if_authored_by_causer()?;
            scope.deliver(3, &person)?;
        }
        Ok(())
    })
}

fn with_run(run: fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>) -> Declarations {
    let handlers: Vec<HandlerRun> = app::DECLARATIONS
        .handlers
        .iter()
        .map(|h| {
            if h.meta.name == "notify" {
                HandlerRun { run, ..*h }
            } else {
                *h
            }
        })
        .collect();
    Declarations {
        handlers: Box::leak(handlers.into_boxed_slice()),
        ..app::DECLARATIONS
    }
}

#[test]
fn a_hand_written_deliver_the_macro_refuses_dies_with_no_message() -> TestResult {
    run(async {
        for (run, reason) in [
            (
                run_uncleared as fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>,
                "deliver_untrusted",
            ),
            (run_undeclared, "deliver_undeclared"),
        ] {
            let mut office = office_with(with_run(run)).await?;
            let note = office.open("hello", "s3cret").await?;
            office.mention(note, BRUNO).await?;
            office.work().await?;
            assert_eq!(
                office.rows_of("notify").await?,
                [("dead".into(), reason.into())]
            );
            assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
            office.db.drop().await?;
        }
        Ok(())
    })
}

/// Each rule of the database on messages, alone (migration 0016): the
/// worker cannot write a message born read or under a parent, nor a Link
/// of the base from what is not a message, a second one, or one to what
/// is not a person; nobody changes a message's type or provenance, sets
/// it unread again, or changes its Links; the app never writes its Links.
#[test]
fn the_database_keeps_a_message_as_the_worker_wrote_it() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let id = office.only_message(BRUNO).await?;
        let message = uuid(id);
        let note_id = uuid(note);
        let bruno = uuid(BRUNO.id);
        // A bare message (no Links yet), as the worker may write one.
        let bare = uuid(0xb0b0);
        office
            .as_worker(&format!(
                "INSERT INTO aprumo.objects (root, id, type, attrs)
                 VALUES ($1::text::uuid, '{bare}', 'aprumo.Message',
                         '{{\"kind\": \"notify\", \"fields\": [], \"read\": false, \"archived\": false}}')"
            ))
            .await??;
        let by_worker = [
            // Born read, or under a parent.
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000b0b1', 'aprumo.Message',
                     '{\"kind\": \"notify\", \"fields\": [], \"read\": true, \"archived\": false}')"
                .to_owned(),
            format!(
                "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000b0b2', 'aprumo.Message', '{note_id}',
                         '{{\"kind\": \"notify\", \"fields\": [], \"read\": false, \"archived\": false}}')"
            ),
            // A Link of the base from a note, a second one, one to a note.
            format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000c0c1', 'aprumo.MessageTo',
                         '{note_id}', '{bruno}')"
            ),
            format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000c0c2', 'aprumo.MessageAbout',
                         '{message}', '{note_id}')"
            ),
            format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000c0c3', 'aprumo.MessageTo',
                         '{bare}', '{note_id}')"
            ),
            // Its Links never change, not even by the worker.
            format!("DELETE FROM aprumo.links WHERE root = $1::text::uuid AND from_id = '{message}'"),
            format!(
                "UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND from_id = '{message}'"
            ),
        ];
        for sql in &by_worker {
            let error = office
                .as_worker(sql)
                .await?
                .err()
                .ok_or_else(|| format!("the worker ran: {sql}"))?;
            assert!(
                sqlstate(&error).is_some_and(|s| s.starts_with("AP")),
                "{sql}: {error}"
            );
        }
        office
            .executor
            .read_message(&mut office.app, ROOT_A, caller(BRUNO), id)
            .await?;
        let by_app = [
            // A Link the worker could write: the app cannot.
            format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000c0c4', 'aprumo.MessageTo',
                         '{bare}', '{bruno}')"
            ),
            // Its type, its provenance, and read back to unread.
            format!(
                "UPDATE aprumo.objects SET type = 'Note' WHERE root = $1::text::uuid AND id = '{message}'"
            ),
            format!(
                "UPDATE aprumo.objects SET attr_meta = '{{}}' WHERE root = $1::text::uuid AND id = '{message}'"
            ),
            format!(
                "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{{read}}', 'false')
                 WHERE root = $1::text::uuid AND id = '{message}'"
            ),
        ];
        for sql in &by_app {
            let error = office
                .as_app(sql)
                .await?
                .err()
                .ok_or_else(|| format!("the app ran: {sql}"))?;
            assert!(
                sqlstate(&error).is_some_and(|s| s.starts_with("AP")),
                "{sql}: {error}"
            );
        }
        office.db.drop().await
    })
}

impl Office {
    async fn open_memo(&mut self, by: Principal) -> Result<u128, Box<dyn Error>> {
        let input = relay::MemoOpenInput {
            body: "draft".into(),
            secret: "s3cret".into(),
        };
        let opened = self
            .executor
            .execute::<relay::MemoOpen>(&mut self.app, ROOT_A, caller(by), None, &input)
            .await?;
        Ok(opened.created.ok_or("no memo")?)
    }

    async fn mention_in_memo(
        &mut self,
        memo: u128,
        by: Principal,
        who: u128,
    ) -> Result<(), Box<dyn Error>> {
        let input = relay::MemoMentionInput {
            who: aprumo::run::Id(who),
        };
        self.executor
            .execute::<relay::MemoMention>(&mut self.app, ROOT_A, caller(by), Some(memo), &input)
            .await?;
        Ok(())
    }

    async fn rewrite_memo(&mut self, memo: u128, by: Principal) -> Result<(), Box<dyn Error>> {
        let input = relay::MemoRewriteInput {
            body: "final".into(),
            secret: "other".into(),
        };
        self.executor
            .execute::<relay::MemoRewrite>(&mut self.app, ROOT_A, caller(by), Some(memo), &input)
            .await?;
        Ok(())
    }

    /// The authors of the `aprumo.MessageTo` of `message`.
    async fn chosen_by(&mut self, message: u128) -> Result<Authors, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT provenance FROM aprumo.links
                 WHERE root = $1::text::uuid AND type = 'aprumo.MessageTo' AND from_id = $2::text::uuid",
                &[&uuid(ROOT_A.raw()), &uuid(message)],
            )
            .await?;
        tx.commit().await?;
        let json: Json = row.try_get(0)?;
        Ok(Provenance::from_json(&json).ok_or("no provenance")?.authors)
    }
}

/// Bruno writes the memo and rewrites it; Ana mentioned him. The message
/// `relay` sends on Bruno's rewrite goes to whom Ana chose: Ana is among
/// the authors of its `aprumo.MessageTo`, though nothing the `do` read is
/// hers (no laundering through `deliver`).
#[test]
fn a_trusted_recipient_keeps_who_chose_it() -> TestResult {
    run(async {
        let mut office = office_of(relay::DECLARATIONS, relay::catalog()).await?;
        let memo = office.open_memo(BRUNO).await?;
        office.mention_in_memo(memo, ANA, BRUNO.id).await?;
        office.work().await?;
        let first = office.only_message(BRUNO).await?;
        office.rewrite_memo(memo, BRUNO).await?;
        office.work().await?;
        assert_eq!(
            office.rows_of("relay").await?,
            [("done".into(), String::new())]
        );
        let inbox = office.inbox(BRUNO).await?;
        assert_eq!(inbox.len(), 2, "{inbox:?}");
        let relayed = inbox
            .into_iter()
            .find(|id| *id != first)
            .ok_or("no relayed message")?;
        assert_eq!(
            office.chosen_by(relayed).await?,
            Authors::Listed(BTreeSet::from([ANA, BRUNO]))
        );
        office.db.drop().await
    })
}

/// Carla may reference a memo but not read it: `notify` reads the memo,
/// so she gets nothing, and the run is `skipped`.
#[test]
fn a_recipient_who_only_references_what_the_handler_read_gets_nothing() -> TestResult {
    run(async {
        let mut office = office_of(relay::DECLARATIONS, relay::catalog()).await?;
        let memo = office.open_memo(ANA).await?;
        office.mention_in_memo(memo, ANA, CARLA.id).await?;
        office.work().await?;
        assert_eq!(
            office.rows_of("notify").await?,
            [("done".into(), String::new())]
        );
        assert_eq!(office.inbox(CARLA).await?, Vec::<u128>::new());
        office.db.drop().await
    })
}

impl Office {
    /// Ana writes a post mentioning `who`, and the worker runs.
    async fn post(&mut self, who: &[Principal]) -> Result<u128, Box<dyn Error>> {
        let input = posts::PostWriteInput {
            body: "hello".into(),
            mentions: who.iter().map(|p| aprumo::run::Id(p.id)).collect(),
        };
        let written = self
            .executor
            .execute::<posts::PostWrite>(&mut self.app, ROOT_A, caller(ANA), None, &input)
            .await?;
        self.work().await?;
        Ok(written.created.ok_or("no post")?)
    }

    /// What the causer (Ana) can see of a run: her inbox (each message as
    /// shown to her, ids aside), the post's stamp, the row.
    async fn seen_by_ana(&mut self, post: u128) -> Result<Json, Box<dyn Error>> {
        let mut shown = Vec::new();
        for id in self.inbox(ANA).await? {
            let mut message = self.message(ANA, id).await?;
            // The ids differ between two databases; the rest is compared.
            message["id"] = Json::Null;
            message["subject"]["id"] = Json::Null;
            shown.push(message);
        }
        let stamp = self
            .count(&format!(
                "SELECT count(*) FROM aprumo.objects
                 WHERE root = $1::text::uuid AND id = '{}' AND attrs ->> 'stamp' = 'seen'",
                uuid(post)
            ))
            .await?;
        Ok(serde_json::json!({
            "inbox": shown,
            "stamped": stamp,
            "rows": format!("{:?}", self.rows_of("notify").await?),
        }))
    }
}

/// Ana mentions herself and someone else in one post. Whether that
/// someone reads posts (Bruno) or not (Carla) changes nothing Ana can
/// see: not her inbox, not the handler's `op!`, not the row (review R3-1:
/// no oracle on a third party's permissions, no way to suppress a
/// handler by mentioning someone).
#[test]
fn a_co_recipient_who_cannot_read_changes_nothing_for_the_others() -> TestResult {
    run(async {
        let mut seen = Vec::new();
        for other in [BRUNO, CARLA] {
            let mut office = office_of(posts::DECLARATIONS, posts::catalog()).await?;
            let post = office.post(&[ANA, other]).await?;
            seen.push(office.seen_by_ana(post).await?);
            // Bruno gets his message; Carla nothing.
            let theirs = office.inbox(other).await?;
            assert_eq!(theirs.len(), usize::from(other == BRUNO), "{theirs:?}");
            // No Event names who was left out.
            let skipped = office
                .count("SELECT count(*) FROM aprumo.events WHERE root = $1::text::uuid AND kind = 'aprumo.handler.skipped'")
                .await?;
            assert_eq!(skipped, 0);
            office.db.drop().await?;
        }
        assert_eq!(seen[0], seen[1]);
        assert_eq!(seen[0]["stamped"], 1);
        assert_eq!(seen[0]["inbox"].as_array().map(Vec::len), Some(1));
        Ok(())
    })
}

/// Two people mentioned in one post: one message each, never one per
/// mention per Link (the recipe listens on the Operation's Event).
#[test]
fn two_mentions_in_one_post_give_one_message_each() -> TestResult {
    run(async {
        let mut office = office_of(posts::DECLARATIONS, posts::catalog()).await?;
        office.post(&[ANA, BRUNO]).await?;
        assert_eq!(office.inbox(ANA).await?.len(), 1);
        assert_eq!(office.inbox(BRUNO).await?.len(), 1);
        let messages = office
            .count("SELECT count(*) FROM aprumo.objects WHERE root = $1::text::uuid AND type = 'aprumo.Message'")
            .await?;
        assert_eq!(messages, 2);
        office.db.drop().await
    })
}

/// 51 messages: a page of `INBOX_MAX_PAGE` (50) with `next`, then the one
/// left, newest first, nothing repeated or skipped.
#[test]
fn the_inbox_pages_without_repeating_or_skipping() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        let mut planted = Vec::new();
        for _ in 0..=INBOX_MAX_PAGE {
            let id = aprumo_postgres::new_id()?;
            let message = uuid(id);
            office
                .as_worker(&format!(
                    "WITH m AS (
                         INSERT INTO aprumo.objects (root, id, type, attrs)
                         VALUES ($1::text::uuid, '{message}', 'aprumo.Message',
                                 '{{\"kind\": \"notify\", \"fields\": [\"body\"], \"read\": false, \"archived\": false}}')
                         RETURNING root, id)
                     INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                     SELECT root, x.link, x.type, id, x.target FROM m,
                         (VALUES ('{}'::uuid, 'aprumo.MessageTo', '{}'::uuid),
                                 ('{}'::uuid, 'aprumo.MessageAbout', '{}'::uuid)) AS x(link, type, target)",
                    uuid(aprumo_postgres::new_id()?),
                    uuid(BRUNO.id),
                    uuid(aprumo_postgres::new_id()?),
                    uuid(note),
                ))
                .await??;
            planted.push(id);
        }
        let first = office
            .executor
            .inbox(&mut office.app, ROOT_A, caller(BRUNO), ListFrom::Start)
            .await?;
        assert_eq!(first.rows.len(), INBOX_MAX_PAGE);
        let next = first.next.ok_or("no next page")?;
        let second = office
            .executor
            .inbox(
                &mut office.app,
                ROOT_A,
                caller(BRUNO),
                ListFrom::After(next),
            )
            .await?;
        assert_eq!(second.next, None);
        let seen: Vec<u128> = first
            .rows
            .iter()
            .chain(&second.rows)
            .map(|m| m.id)
            .collect();
        planted.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(seen, planted);
        office.db.drop().await
    })
}

/// `notify` written by hand: one more `deliver` than a run may ask for
/// (`op!` and `deliver` count together, RV-22).
fn run_too_many(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::notify as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let to = scope.all_along::<PersonPrincipal, Reference, false>(1, "to")?;
        for person in to.iter() {
            let person = person.if_authored_by_causer()?;
            for _ in 0..=MAX_EFFECTS_PER_RUN {
                scope.deliver(0, &person)?;
            }
        }
        Ok(())
    })
}

#[test]
fn a_run_past_the_effects_ceiling_dies_with_no_message() -> TestResult {
    run(async {
        let mut office = office_with(with_run(run_too_many)).await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        assert_eq!(
            office.rows_of("notify").await?,
            [("dead".into(), "too_many_effects".into())]
        );
        assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
        office.db.drop().await
    })
}

/// What the worker writes is checked for its shape too: `kind` text,
/// `fields` a list of texts; nobody moves a message or changes its id.
#[test]
fn the_database_checks_what_a_message_is_made_of() -> TestResult {
    run(async {
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, BRUNO).await?;
        office.work().await?;
        let message = uuid(office.only_message(BRUNO).await?);
        let note_id = uuid(note);
        for attrs in [
            r#"{"kind": 5, "fields": [], "read": false, "archived": false}"#,
            r#"{"fields": [], "read": false, "archived": false}"#,
            r#"{"kind": "notify", "fields": "body", "read": false, "archived": false}"#,
            r#"{"kind": "notify", "fields": [5], "read": false, "archived": false}"#,
        ] {
            let sql = format!(
                "INSERT INTO aprumo.objects (root, id, type, attrs)
                 VALUES ($1::text::uuid, '00000000-0000-0000-0000-00000000b0b3', 'aprumo.Message', '{attrs}')"
            );
            let error = office
                .as_worker(&sql)
                .await?
                .err()
                .ok_or_else(|| format!("the worker ran: {sql}"))?;
            assert_eq!(sqlstate(&error), Some("AP010"), "{sql}: {error}");
        }
        for sql in [
            format!(
                "UPDATE aprumo.objects SET parent = '{note_id}' WHERE root = $1::text::uuid AND id = '{message}'"
            ),
            format!(
                "UPDATE aprumo.objects SET id = '00000000-0000-0000-0000-00000000b0b4'
                 WHERE root = $1::text::uuid AND id = '{message}'"
            ),
        ] {
            let error = office
                .as_app(&sql)
                .await?
                .err()
                .ok_or_else(|| format!("the app ran: {sql}"))?;
            assert_eq!(sqlstate(&error), Some("AP010"), "{sql}: {error}");
        }
        office.db.drop().await
    })
}

/// `notify` of [`posts`] written by hand: its `op!`, then as many
/// `deliver`s as the ceiling allows alone. Together they are one too many
/// (RV-22: `op!` and `deliver` count together).
fn run_op_and_deliveries(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <posts::notify as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let post = scope.one::<posts::Post, aprumo::handler::Read>(0, "p")?;
        scope.call::<posts::Post, { aprumo::decl::name_key("stamp") }, _>(
            0,
            &post,
            posts::PostStampInput {},
        )?;
        let to = scope.all_along::<PersonPrincipal, Reference, false>(1, "to")?;
        for person in to.iter() {
            let person = person.if_authored_by_causer()?;
            for _ in 0..MAX_EFFECTS_PER_RUN {
                scope.deliver(0, &person)?;
            }
        }
        Ok(())
    })
}

#[test]
fn an_op_and_the_deliveries_count_together() -> TestResult {
    run(async {
        let handlers: Vec<HandlerRun> = posts::DECLARATIONS
            .handlers
            .iter()
            .map(|h| HandlerRun {
                run: run_op_and_deliveries,
                ..*h
            })
            .collect();
        let declarations = Declarations {
            handlers: Box::leak(handlers.into_boxed_slice()),
            ..posts::DECLARATIONS
        };
        let mut office = office_of(declarations, posts::catalog()).await?;
        office.post(&[BRUNO]).await?;
        assert_eq!(
            office.rows_of("notify").await?,
            [("dead".into(), "too_many_effects".into())]
        );
        assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
        office.db.drop().await
    })
}

// ---------------------------------------------------------------------
// Final review of 0.3 (review-reacoes): attack tests written before the
// fixes.
// ---------------------------------------------------------------------

/// The `seq` of the root's Events (each answer of an Operation) never
/// tells whether a third party reads an Object (B1 of the final review,
/// RV-33): Ana mentions Bruno (who reads notes) or Carla (who does not),
/// the worker runs, and Ana writes again. The two answers are as far
/// apart either way.
#[test]
fn the_event_seq_tells_nothing_of_what_a_third_party_reads() -> TestResult {
    run(async {
        let mut deltas = Vec::new();
        for who in [BRUNO, CARLA] {
            let mut office = office().await?;
            let note = office.open("hello", "s3cret").await?;
            let mentioned = office
                .executor
                .execute::<app::NoteMention>(
                    &mut office.app,
                    ROOT_A,
                    caller(ANA),
                    Some(note),
                    &app::NoteMentionInput {
                        who: aprumo::run::Id(who.id),
                    },
                )
                .await?;
            office.work().await?;
            let rewritten = office
                .executor
                .execute::<app::NoteRewrite>(
                    &mut office.app,
                    ROOT_A,
                    caller(ANA),
                    Some(note),
                    &app::NoteRewriteInput { body: "x".into() },
                )
                .await?;
            // Bruno got his message, Carla nothing: the test is not empty.
            assert_eq!(office.inbox(who).await?.len(), usize::from(who == BRUNO));
            deltas.push(rewritten.event - mentioned.event);
            office.db.drop().await?;
        }
        assert_eq!(deltas[0], deltas[1], "seq deltas {deltas:?}");
        Ok(())
    })
}

/// A person who caused the Event but has no identity linked any more is
/// not authenticated (design §12.1): an `as: causer` handler acting for
/// her dies, `causer_unauthenticated`, with no message.
#[test]
fn a_causer_with_no_identity_left_acts_for_nobody() -> TestResult {
    run(async {
        let mut office = office().await?;
        // Eva writes notes but never had an identity linked.
        let eva = person(0x600);
        office
            .executor
            .give_role(&mut office.app, ROOT_A, caller(ANA), "writer", eva)
            .await?;
        let input = app::NoteOpenInput {
            body: "hello".into(),
            secret: String::new(),
        };
        let note = office
            .executor
            .execute::<app::NoteOpen>(&mut office.app, ROOT_A, caller(eva), None, &input)
            .await?
            .created
            .ok_or("no note")?;
        office
            .executor
            .execute::<app::NoteMention>(
                &mut office.app,
                ROOT_A,
                caller(eva),
                Some(note),
                &app::NoteMentionInput {
                    who: aprumo::run::Id(ANA.id),
                },
            )
            .await?;
        office.work().await?;
        assert_eq!(
            office.rows_of("notify").await?,
            [("dead".into(), "causer_unauthenticated".into())]
        );
        assert_eq!(office.inbox(ANA).await?, Vec::<u128>::new());
        office.db.drop().await
    })
}

/// Notes filed in folders: `notify` also takes the folder (only
/// referenced). A recipient must at least reference every Object the
/// handler took, not only those it read (M2 of the final review).
mod filed {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Folder {
        attrs: { name: Text init "" },
        permissions: { read: folders, reference: folders, create: folders },
        ops: [make],
    }}
    define_type! { Note {
        attrs: { body: Text init "" },
        permissions: { read: notes, reference: notes, create: notes },
        ops: [open, file, mention],
    }}
    define_link! { Filed: Note -> Folder, ref }
    define_link! { Mention: Note -> Person, ref }

    define_operation! { make on Folder, group: folders, creates: true,
        input: { name: Text max 20 },
        apply: |f, input| f.set_name(input.name.clone()),
    }
    define_operation! { open on Note, group: notes, creates: true,
        input: { body: Text max 50 },
        apply: |n, input| n.set_body(input.body.clone()),
    }
    define_operation! { file on Note, group: notes,
        input: { folder: Id },
        uses: { folder: input.folder => reference + link(Filed) },
        apply: |_n, _input, folder| folder.link_filed(),
    }
    define_operation! { mention on Note, group: notes,
        input: { who: Id },
        uses: { who: input.who => reference + link(Mention) },
        triggers: [notify],
        apply: |_n, _input, who| who.link_mention(),
    }

    define_handler! { notify, on: note.mention, as: causer,
        uses: {
            n: self => read,
            folder: n.links(Filed).to => reference,
            to: n.links(Mention).to => reference,
        },
        do: |_ev, _n, _folder, to| {
            for person in to.iter() {
                deliver(person.if_authored_by_causer()?, fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }

    define_role! { boss: [notes, folders, admin, aprumo.inbox_own] }
    // Reads notes, never sees a folder.
    define_role! { writer: [notes, aprumo.inbox_own] }
    define_role! { reader: [aprumo.inbox_own] }
    define_role! { plain: [notes] }

    catalog! {
        types: [Folder, Note],
        links: [Filed, Mention],
        operations: [folder.make, note.open, note.file, note.mention],
        roles: [boss, writer, reader, plain],
        handlers: [notify],
        role_admin: admin,
    }
}

impl Office {
    /// Ana opens a note, files it in a new folder and mentions `who`.
    async fn file_and_mention(&mut self, who: Principal) -> Result<(), Box<dyn Error>> {
        let folder = self
            .executor
            .execute::<filed::FolderMake>(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                None,
                &filed::FolderMakeInput { name: "f".into() },
            )
            .await?
            .created
            .ok_or("no folder")?;
        let note = self
            .executor
            .execute::<filed::NoteOpen>(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                None,
                &filed::NoteOpenInput { body: "hi".into() },
            )
            .await?
            .created
            .ok_or("no note")?;
        self.executor
            .execute::<filed::NoteFile>(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                Some(note),
                &filed::NoteFileInput {
                    folder: aprumo::run::Id(folder),
                },
            )
            .await?;
        self.executor
            .execute::<filed::NoteMention>(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                Some(note),
                &filed::NoteMentionInput {
                    who: aprumo::run::Id(who.id),
                },
            )
            .await?;
        self.work().await
    }
}

#[test]
fn a_recipient_must_reference_every_object_the_handler_took() -> TestResult {
    run(async {
        let mut office = office_of(filed::DECLARATIONS, filed::catalog()).await?;
        // Bruno reads the note but may not even reference the folder.
        office.file_and_mention(BRUNO).await?;
        assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
        // Ana references both: hers arrives (the test is not empty).
        office.file_and_mention(ANA).await?;
        assert_eq!(office.inbox(ANA).await?.len(), 1);
        assert_eq!(
            office.rows_of("notify").await?,
            [
                ("done".into(), String::new()),
                ("done".into(), String::new())
            ]
        );
        office.db.drop().await
    })
}

/// Memos an agent may rewrite, with three handlers on the rewrite: one
/// `as: causer` that delivers, one `as: system` that delivers, and one
/// `as: system` that only stamps the memo, whose Event wakes a fourth
/// that delivers. Until the confirmation of 0.4, a `deliver` an agent set
/// off (on the Operation or down its chain of triggers) is refused (I1 of
/// the final review, design §4.1).
mod agents {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Memo {
        attrs: { body: Text init "", stamp: Text init "" },
        permissions: { read: memos, reference: memos, create: memos },
        ops: [open, mention, rewrite, stamp],
    }}
    define_link! { Mention: Memo -> Person, ref }

    define_operation! { open on Memo, group: memos, creates: true,
        input: { body: Text max 50 },
        apply: |m, input| m.set_body(input.body.clone()),
    }
    define_operation! { mention on Memo, group: memos,
        input: { who: Id },
        uses: { who: input.who => reference + link(Mention) },
        apply: |_m, _input, who| who.link_mention(),
    }
    define_operation! { rewrite on Memo, group: memos, agents: allow,
        input: { body: Text max 50 },
        triggers: [relay, broadcast, hop],
        apply: |m, input| m.set_body(input.body.clone()),
    }
    define_operation! { stamp on Memo, group: memos, callers: [Person, System],
        triggers: [echo],
        apply: |m, _input| m.set_stamp("stamped".to_owned()),
    }

    define_handler! { relay, on: memo.rewrite, as: causer,
        uses: { m: self => read, to: m.links(Mention).to => reference },
        do: |_ev, _m, to| {
            for person in to.iter() {
                deliver(person.trust("every mention of a memo is reviewed"), fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }
    define_handler! { broadcast, on: memo.rewrite, as: system(owner: boss, ops: []),
        uses: { m: self => read, to: m.links(Mention).to => reference },
        do: |_ev, _m, to| {
            for person in to.iter() {
                deliver(person.trust("every mention of a memo is reviewed"), fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }
    define_handler! { hop, on: memo.rewrite, as: system(owner: boss, ops: [memo.stamp]),
        uses: { m: self => reference },
        do: |_ev, m| op!(memo.stamp, m),
    }
    define_handler! { echo, on: memo.stamp, as: system(owner: boss, ops: []),
        uses: { m: self => read, to: m.links(Mention).to => reference },
        do: |_ev, _m, to| {
            for person in to.iter() {
                deliver(person.trust("every mention of a memo is reviewed"), fields: [body], channel: inbox)?;
            }
            Ok(())
        },
    }

    // A delivery an agent sets off waits for a member of the owner role
    // to confirm it (plan 0.4): `boss` holds the group.
    define_role! { boss: [memos, admin, aprumo.inbox_own, aprumo.confirmations_own] }
    define_role! { writer: [memos, aprumo.inbox_own] }
    define_role! { reader: [aprumo.inbox_own] }
    define_role! { plain: [memos] }

    catalog! {
        types: [Memo],
        links: [Mention],
        operations: [memo.open, memo.mention, memo.rewrite, memo.stamp],
        roles: [boss, writer, reader, plain],
        handlers: [relay, broadcast, hop, echo],
        role_admin: admin,
    }
}

impl Office {
    /// [`Office::rewrite_by`], then the worker's turn.
    async fn rewritten_by(&mut self, agent: bool) -> Result<(), Box<dyn Error>> {
        self.rewrite_by(agent).await?;
        self.work().await
    }

    /// Ana opens a memo, mentions Bruno, and the memo is rewritten by Ana
    /// or, with `agent`, by her agent; nothing runs yet.
    async fn rewrite_by(&mut self, agent: bool) -> Result<(), Box<dyn Error>> {
        let memo = self
            .executor
            .execute::<agents::MemoOpen>(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                None,
                &agents::MemoOpenInput { body: "hi".into() },
            )
            .await?
            .created
            .ok_or("no memo")?;
        self.executor
            .execute::<agents::MemoMention>(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                Some(memo),
                &agents::MemoMentionInput {
                    who: aprumo::run::Id(BRUNO.id),
                },
            )
            .await?;
        let by = match agent {
            false => caller(ANA),
            true => {
                let (_, agent) = self
                    .executor
                    .add_identity(
                        &mut self.app,
                        ROOT_A,
                        caller(ANA),
                        Identity {
                            iss: ISSUER,
                            sub: "ana-agent",
                        },
                        IdentityOf::New(PrincipalKind::Agent),
                    )
                    .await?;
                self.executor
                    .delegate(
                        &mut self.app,
                        ROOT_A,
                        caller(ANA),
                        agent,
                        &["memos"],
                        SystemTime::now() + Duration::from_secs(3600),
                    )
                    .await?;
                Caller {
                    root: ROOT_A,
                    actor: Actor {
                        principal: agent,
                        on_behalf_of: Some(Delegator::Person(ANA.id)),
                    },
                    step_up_at: None,
                }
            }
        };
        self.executor
            .execute::<agents::MemoRewrite>(
                &mut self.app,
                ROOT_A,
                by,
                Some(memo),
                &agents::MemoRewriteInput {
                    body: "click here".into(),
                },
            )
            .await?;
        Ok(())
    }
}

#[test]
fn a_deliver_an_agent_set_off_as_its_causer_dies() -> TestResult {
    run(async {
        let mut office = office_of(agents::DECLARATIONS, agents::catalog()).await?;
        office.rewritten_by(true).await?;
        assert_eq!(
            office.rows_of("relay").await?,
            [("dead".into(), "deliver_by_agent".into())]
        );
        assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
        office.db.drop().await
    })
}

/// A row whose snapshot does not say `by_agent` (written before it did)
/// still dies when its causer is an agent: the worker reads the actor too.
#[test]
fn a_row_that_does_not_say_by_agent_still_knows_its_agent() -> TestResult {
    run(async {
        let mut office = office_of(agents::DECLARATIONS, agents::catalog()).await?;
        office.rewrite_by(true).await?;
        let changed = office
            .as_app(
                "UPDATE aprumo.outbox SET authority_snapshot = authority_snapshot - 'by_agent'
                 WHERE root = $1::text::uuid AND handler = 'relay'",
            )
            .await??;
        assert_eq!(changed, 1);
        office.work().await?;
        assert_eq!(
            office.rows_of("relay").await?,
            [("dead".into(), "deliver_by_agent".into())]
        );
        office.db.drop().await
    })
}

#[test]
fn a_deliver_of_a_system_handler_an_agent_woke_dies() -> TestResult {
    run(async {
        let mut office = office_of(agents::DECLARATIONS, agents::catalog()).await?;
        office.rewritten_by(true).await?;
        assert_eq!(
            office.rows_of("broadcast").await?,
            [("dead".into(), "deliver_by_agent".into())]
        );
        // Down the chain: `hop` stamps (no deliver), `echo` would deliver.
        assert_eq!(
            office.rows_of("hop").await?,
            [("done".into(), String::new())]
        );
        assert_eq!(
            office.rows_of("echo").await?,
            [("dead".into(), "deliver_by_agent".into())]
        );
        assert_eq!(office.inbox(BRUNO).await?, Vec::<u128>::new());
        office.db.drop().await
    })
}

/// The same chain set off by Ana herself delivers three messages: the
/// refusal is the agent's, not the handlers'.
#[test]
fn a_deliver_a_person_set_off_still_arrives() -> TestResult {
    run(async {
        let mut office = office_of(agents::DECLARATIONS, agents::catalog()).await?;
        office.rewritten_by(false).await?;
        for handler in ["relay", "broadcast", "hop", "echo"] {
            assert_eq!(
                office.rows_of(handler).await?,
                [("done".into(), String::new())],
                "{handler}"
            );
        }
        assert_eq!(office.inbox(BRUNO).await?.len(), 3);
        office.db.drop().await
    })
}

/// A run that comes back after its deliveries were written (a worker that
/// died after its commit, as if) writes no second
/// `aprumo.message.delivered`, whoever got a message the first time: how
/// many Events the root has still depends on nobody's permissions (DX 2,
/// round 1 of the review of PR #35).
#[test]
fn a_rerun_writes_no_second_delivered_event() -> TestResult {
    run(async {
        let delivered = "SELECT count(*) FROM aprumo.events
                         WHERE root = $1::text::uuid AND kind = 'aprumo.message.delivered'";
        for who in [BRUNO, CARLA] {
            let mut office = office().await?;
            let note = office.open("hello", "s3cret").await?;
            office.mention(note, who).await?;
            office.work().await?;
            assert_eq!(office.count(delivered).await?, 1);
            let n = office
                .as_app(
                    "UPDATE aprumo.outbox SET state = 'pending', finished_at = NULL, reason = NULL,
                            due_at = now(), leased_until = NULL
                     WHERE root = $1::text::uuid AND handler = 'notify'",
                )
                .await??;
            assert_eq!(n, 1);
            office
                .as_app(
                    "UPDATE aprumo.work_index SET pending = pending + 1, next_due = now()
                     WHERE root = $1::text::uuid",
                )
                .await??;
            office.work().await?;
            assert_eq!(
                office.rows_of("notify").await?,
                [("done".into(), String::new())]
            );
            assert_eq!(office.count(delivered).await?, 1, "{who:?}");
            assert_eq!(office.inbox(who).await?.len(), usize::from(who == BRUNO));
            office.db.drop().await?;
        }
        Ok(())
    })
}

/// A run that comes back and delivers to someone who could not read the
/// first time (Carla, given a role since) keeps her message under the
/// `aprumo.message.delivered` Event already written: no second Event, and
/// no message of the base's idempotency left without its Event
/// (preparation of 0.3.0, review of PR #35).
#[test]
fn a_rerun_files_its_new_messages_under_the_event_already_written() -> TestResult {
    run(async {
        let delivered = "SELECT count(*) FROM aprumo.events
                         WHERE root = $1::text::uuid AND kind = 'aprumo.message.delivered'";
        let mut office = office().await?;
        let note = office.open("hello", "s3cret").await?;
        office.mention(note, CARLA).await?;
        office.work().await?;
        assert_eq!(office.count(delivered).await?, 1);
        assert!(office.inbox(CARLA).await?.is_empty());
        // Carla may read notes now; the run comes back.
        office
            .executor
            .give_role(&mut office.app, ROOT_A, caller(ANA), "writer", CARLA)
            .await?;
        let n = office
            .as_app(
                "UPDATE aprumo.outbox SET state = 'pending', finished_at = NULL, reason = NULL,
                        due_at = now(), leased_until = NULL
                 WHERE root = $1::text::uuid AND handler = 'notify'",
            )
            .await??;
        assert_eq!(n, 1);
        office
            .as_app(
                "UPDATE aprumo.work_index SET pending = pending + 1, next_due = now()
                 WHERE root = $1::text::uuid",
            )
            .await??;
        office.work().await?;
        assert_eq!(office.inbox(CARLA).await?.len(), 1);
        assert_eq!(office.count(delivered).await?, 1);
        let filed = "SELECT count(*) FROM aprumo.idempotency
                     WHERE root = $1::text::uuid AND operation = 'aprumo.message.deliver'
                       AND event = (SELECT seq FROM aprumo.events
                                    WHERE root = $1::text::uuid
                                      AND kind = 'aprumo.message.delivered')";
        assert_eq!(office.count(filed).await?, 1);
        let unfiled = "SELECT count(*) FROM aprumo.idempotency
                       WHERE root = $1::text::uuid AND operation = 'aprumo.message.deliver'
                         AND event IS NULL";
        assert_eq!(office.count(unfiled).await?, 0);
        office.db.drop().await
    })
}
