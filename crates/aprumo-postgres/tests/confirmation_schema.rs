//! Migration 0018 on Postgres 17 (plan 0.4, C2a1; `docs/c2a-proposta.md`
//! §1): `objects.version`, the confirmation tables and the AP012 rules,
//! checked by every role that can reach them.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::time::Duration;

use aprumo::event::{Draft, DraftField, Origin};
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{
    CONFIRM_TTL, CONFIRMATION_RETENTION, CONFIRMATION_SWEEP_BATCH, sweep_confirmations,
};
use common::{ROOT_A, Role, TestDb, TestResult, run, sqlstate, uuid};
use tokio_postgres::Client;

const AP012: &str = "AP012";
const INSUFFICIENT_PRIVILEGE: &str = "42501";
const CHECK_VIOLATION: &str = "23514";
const DEADLOCK: &str = "40P01";

const OBJECT: u128 = 0x101;
const OTHER: u128 = 0x102;
const THIRD: u128 = 0x103;
const AGENT: u128 = 0x110;
const PERSON: u128 = 0x111;
const SECOND_PERSON: u128 = 0x112;
const ROLE: u128 = 0x113;
const INTEGRATION: u128 = 0x114;
const SYSTEM: u128 = 0x115;
const DELEGATION: u128 = 0x120;
const CONFIRMATION: u128 = 0x130;

fn root() -> String {
    uuid(ROOT_A.raw())
}

/// What a statement ended with: `None` when it ran and its transaction
/// committed, else the SQLSTATE.
type Outcome = Option<String>;

fn code(error: &tokio_postgres::Error) -> Outcome {
    Some(sqlstate(error).unwrap_or("no sqlstate").to_owned())
}

/// Runs `sql` in a root transaction of `client` and commits it.
async fn try_sql(client: &mut Client, sql: &str) -> Result<Outcome, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    if let Err(error) = tx.execute(sql, &[]).await {
        return Ok(code(&error));
    }
    Ok(tx.commit().await.err().as_ref().and_then(code))
}

/// Runs `sql` as the superuser and always rolls back. In these tests the
/// owner side is the superuser: it skips RLS (no `app.root` is needed to
/// reach the row), and triggers fire for it as for any role, the owner
/// included, so a rule of a trigger that holds for it holds for
/// `aprumo_owner` too. Returns the SQLSTATE of the refusal; a statement
/// that runs fails the test.
async fn refused_as_admin(admin: &mut Client, sql: &str) -> Result<String, Box<dyn Error>> {
    let tx = admin.transaction().await?;
    let outcome = tx.execute(sql, &[]).await;
    tx.rollback().await?;
    match outcome {
        Ok(_) => Err(format!("ran as the superuser: {sql}").into()),
        Err(error) => Ok(sqlstate(&error).unwrap_or("no sqlstate").to_owned()),
    }
}

/// Runs `sql` and expects it to work.
async fn ok(client: &mut Client, sql: &str) -> TestResult {
    match try_sql(client, sql).await? {
        None => Ok(()),
        Some(code) => Err(format!("{code}: {sql}").into()),
    }
}

/// A root with three plain Objects (`Doc`), an agent, two people, a role
/// and one Event (seq 1), written straight to storage.
async fn base(db: &TestDb) -> Result<Client, Box<dyn Error>> {
    let mut app = db.connect_as(Role::App).await?;
    let tx = begin_root(&mut app, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, '')",
        &[&root()],
    )
    .await?;
    for id in [OBJECT, OTHER, THIRD] {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'Doc')",
            &[&root(), &uuid(id)],
        )
        .await?;
    }
    for (id, kind) in [
        (AGENT, "agent"),
        (PERSON, "person"),
        (SECOND_PERSON, "person"),
        (INTEGRATION, "integration"),
        (SYSTEM, "system"),
    ] {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal',
                     jsonb_build_object('kind', $3::text))",
            &[&root(), &uuid(id), &kind],
        )
        .await?;
    }
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Role')",
        &[&root(), &uuid(ROLE)],
    )
    .await?;
    let person = Principal {
        kind: PrincipalKind::Person,
        id: PERSON,
    };
    let draft = Draft {
        kind: "doc.tagged".into(),
        actor: Actor {
            principal: person,
            on_behalf_of: None,
        },
        origin: Origin::Direct,
        cause: None,
        fields: BTreeMap::from([(
            "n".to_string(),
            DraftField {
                value: b"1".to_vec(),
                authors: BTreeSet::from([person]),
            },
        )]),
    };
    aprumo_postgres::chain::append(&tx, ROOT_A, draft).await?;
    tx.commit().await?;
    Ok(app)
}

/// The INSERT of a pending confirmation of the agent for `PERSON`,
/// created `age` ago (the app may date one back, never forward: D-0153),
/// with `extra` columns and values.
fn insert(id: u128, age: &str, extra: &[(&str, &str)]) -> String {
    let columns: String = extra.iter().map(|(c, _)| format!(", {c}")).collect();
    let values: String = extra.iter().map(|(_, v)| format!(", {v}")).collect();
    format!(
        "INSERT INTO aprumo.confirmations
           (root, id, kind, op, input, op_hash, target_versions, read_versions, effects,
            agent, behalf_kind, behalf, delegation, created_at, expires_at{columns})
         VALUES ('{r}', '{id}', 'sync', 'doc.tag', '{{}}', '\\x{h}', '{{}}', '{{}}',
                 '{{\"v\": 1}}', '{a}', 'person', '{p}', '{d}',
                 now() - interval '{age}', now() - interval '{age}' + interval '24 hours'{values})",
        r = root(),
        id = uuid(id),
        h = "07".repeat(32),
        a = uuid(AGENT),
        p = uuid(PERSON),
        d = uuid(DELEGATION),
    )
}

fn pending(id: u128, age: &str) -> String {
    insert(id, age, &[("state", "'pending'")])
}

async fn version_of(app: &mut Client, id: u128) -> Result<Option<i64>, Box<dyn Error>> {
    let tx = begin_root(app, ROOT_A).await?;
    let row = tx
        .query_one(
            "SELECT version FROM aprumo.objects WHERE root = $1::text::uuid AND id = $2::text::uuid",
            &[&root(), &uuid(id)],
        )
        .await?;
    tx.commit().await?;
    Ok(row.try_get(0)?)
}

fn update(id: u128, set: &str) -> String {
    format!(
        "UPDATE aprumo.confirmations SET {set} WHERE root = '{}' AND id = '{}'",
        root(),
        uuid(id)
    )
}

// ---------------------------------------------------------------------------
// objects.version
// ---------------------------------------------------------------------------

#[test]
fn objects_version_is_null_at_creation_and_counts_each_update() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        assert_eq!(version_of(&mut app, OBJECT).await?, None);
        for expected in 1..=3_i64 {
            ok(
                &mut app,
                &format!(
                    "UPDATE aprumo.objects SET attrs = jsonb_build_object('n', {expected})
                     WHERE id = '{}'",
                    uuid(OBJECT)
                ),
            )
            .await?;
            assert_eq!(version_of(&mut app, OBJECT).await?, Some(expected));
        }
        db.drop().await
    })
}

#[test]
fn objects_version_ignores_what_the_app_writes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.objects (root, id, type, version) VALUES ('{}', '{}', 'Doc', 99)",
                root(),
                uuid(0x150)
            ),
        )
        .await?;
        assert_eq!(version_of(&mut app, 0x150).await?, None);
        for set in ["version = 1000", "version = NULL", "version = 0"] {
            ok(
                &mut app,
                &format!(
                    "UPDATE aprumo.objects SET {set} WHERE id = '{}'",
                    uuid(OBJECT)
                ),
            )
            .await?;
        }
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(3));
        db.drop().await
    })
}

#[test]
fn objects_version_never_changes_on_base_types() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        ok(
            &mut app,
            &format!(
                "UPDATE aprumo.objects SET attrs = attrs || '{{\"x\": 1}}'
                 WHERE id IN ('{}', '{}')",
                uuid(PERSON),
                uuid(ROLE)
            ),
        )
        .await?;
        // A Link of the app to a principal: its `to` does not change.
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ('{}', '{}', 'Owner', '{}', '{}')",
                root(),
                uuid(0x160),
                uuid(OBJECT),
                uuid(PERSON)
            ),
        )
        .await?;
        // A Link of the base, from a base Object: nothing changes.
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ('{}', '{}', 'aprumo.MemberOf', '{}', '{}')",
                root(),
                uuid(0x161),
                uuid(ROLE),
                uuid(PERSON)
            ),
        )
        .await?;
        // A Link of the base from an app Object: its `from` does not
        // change either (Links `aprumo.*` count nowhere).
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ('{}', '{}', 'aprumo.Note', '{}', '{}')",
                root(),
                uuid(0x162),
                uuid(OTHER),
                uuid(PERSON)
            ),
        )
        .await?;
        // A Link of the app from a base Object: the base Object is not
        // even written (its row keeps its xmin).
        let xmin = "SELECT xmin::text FROM aprumo.objects WHERE id = $1::text::uuid";
        let tx = begin_root(&mut app, ROOT_A).await?;
        let before: String = tx
            .query_one(xmin, &[&uuid(SECOND_PERSON)])
            .await?
            .try_get(0)?;
        tx.commit().await?;
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ('{}', '{}', 'Owner', '{}', '{}')",
                root(),
                uuid(0x163),
                uuid(SECOND_PERSON),
                uuid(OBJECT)
            ),
        )
        .await?;
        let tx = begin_root(&mut app, ROOT_A).await?;
        let after: String = tx
            .query_one(xmin, &[&uuid(SECOND_PERSON)])
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(before, after);
        assert_eq!(version_of(&mut app, PERSON).await?, None);
        assert_eq!(version_of(&mut app, ROLE).await?, None);
        assert_eq!(version_of(&mut app, OTHER).await?, None);
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(1));
        db.drop().await
    })
}

#[test]
fn objects_version_counts_a_link_at_its_from_only() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let link = uuid(0x170);
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                 VALUES ('{}', '{link}', 'Tag', '{}', '{}')",
                root(),
                uuid(OBJECT),
                uuid(OTHER)
            ),
        )
        .await?;
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(1));
        assert_eq!(version_of(&mut app, OTHER).await?, None);
        // The `from` moves: the old and the new one both count.
        ok(
            &mut app,
            &format!(
                "UPDATE aprumo.links SET from_id = '{}' WHERE id = '{link}'",
                uuid(THIRD)
            ),
        )
        .await?;
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(2));
        assert_eq!(version_of(&mut app, THIRD).await?, Some(1));
        // The `to` moves: only the `from` counts.
        ok(
            &mut app,
            &format!(
                "UPDATE aprumo.links SET to_id = '{}' WHERE id = '{link}'",
                uuid(OBJECT)
            ),
        )
        .await?;
        assert_eq!(version_of(&mut app, THIRD).await?, Some(2));
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(2));
        assert_eq!(version_of(&mut app, OTHER).await?, None);
        // Its type changes: the `from` counts, the `to` does not.
        ok(
            &mut app,
            &format!("UPDATE aprumo.links SET type = 'Note' WHERE id = '{link}'"),
        )
        .await?;
        assert_eq!(version_of(&mut app, THIRD).await?, Some(3));
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(2));
        // Removed: the `from` counts.
        ok(
            &mut app,
            &format!("DELETE FROM aprumo.links WHERE id = '{link}'"),
        )
        .await?;
        assert_eq!(version_of(&mut app, THIRD).await?, Some(4));
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(2));
        db.drop().await
    })
}

/// The CHECK of 0018 on `objects` is added `NOT VALID` and validated by
/// `migrate()` after the migrations commit (D-0107).
#[test]
fn objects_version_check_is_validated_after_the_migration() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let validated: bool = admin
            .query_one(
                "SELECT convalidated FROM pg_constraint WHERE conname = 'objects_version_check'",
                &[],
            )
            .await?
            .try_get(0)?;
        assert!(validated);
        db.drop().await
    })
}

// ---------------------------------------------------------------------------
// The lock on a Link's `from` (D-0178, D-0206)
// ---------------------------------------------------------------------------

fn lock_object(strength: &str) -> String {
    format!(
        "SELECT 1 FROM aprumo.objects WHERE root = '{}' AND id = '{}' {strength}",
        root(),
        uuid(OBJECT)
    )
}

fn link_from_object(id: u128, to: u128) -> String {
    format!(
        "INSERT INTO aprumo.links (root, id, type, from_id, to_id) VALUES ('{}', '{}', 'Tag', '{}', '{}')",
        root(),
        uuid(id),
        uuid(OBJECT),
        uuid(to)
    )
}

async fn backend(client: &Client) -> Result<i32, Box<dyn Error>> {
    Ok(client
        .query_one("SELECT pg_backend_pid()", &[])
        .await?
        .try_get(0)?)
}

/// Polls until backend `pid` waits on a lock (at most two seconds, no
/// fixed sleep standing in for the order).
async fn until_waiting(admin: &Client, pid: i32) -> Result<(), Box<dyn Error>> {
    for _ in 0..400 {
        let waiting: bool = admin
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE pid = $1 AND NOT granted)",
                &[&pid],
            )
            .await?
            .try_get(0)?;
        if waiting {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Err(format!("backend {pid} never waited").into())
}

/// Control: A and B take the `from` in share mode; A creates a Link from
/// it (and waits for B, to bump the version); then B does too. One of the
/// two gets 40P01: the test sees the deadlock the guard prevents.
#[test]
fn link_from_lock_in_share_mode_deadlocks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let _app = base(&db).await?;
        let admin = db.connect_as(Role::Admin).await?;
        let mut a = db.connect_as(Role::App).await?;
        let mut b = db.connect_as(Role::App).await?;
        let pid_a = backend(&a).await?;
        let ta = begin_root(&mut a, ROOT_A).await?;
        let tb = begin_root(&mut b, ROOT_A).await?;
        ta.execute(&lock_object("FOR SHARE"), &[]).await?;
        tb.execute(&lock_object("FOR SHARE"), &[]).await?;
        let first = async {
            match ta.execute(&link_from_object(0x180, OTHER), &[]).await {
                Ok(_) => ta.commit().await.err().as_ref().and_then(code),
                Err(error) => code(&error),
            }
        };
        let second = async {
            if until_waiting(&admin, pid_a).await.is_err() {
                return Some("A never waited".to_owned());
            }
            match tb.execute(&link_from_object(0x181, THIRD), &[]).await {
                Ok(_) => tb.commit().await.err().as_ref().and_then(code),
                Err(error) => code(&error),
            }
        };
        let (first, second) = tokio::join!(first, second);
        let outcomes = [first, second];
        assert_eq!(
            outcomes
                .iter()
                .filter(|o| o.as_deref() == Some(DEADLOCK))
                .count(),
            1,
            "{outcomes:?}"
        );
        assert!(outcomes.iter().any(Option::is_none), "{outcomes:?}");
        db.drop().await
    })
}

/// Guard: A takes the `from` for writing first (what the executor does
/// with `self`, the `from` of every Link it writes); B waits for it; both
/// create their Link and commit.
#[test]
fn link_from_lock_for_update_does_not_deadlock() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let admin = db.connect_as(Role::Admin).await?;
        let mut a = db.connect_as(Role::App).await?;
        let mut b = db.connect_as(Role::App).await?;
        let pid_b = backend(&b).await?;
        let ta = begin_root(&mut a, ROOT_A).await?;
        let tb = begin_root(&mut b, ROOT_A).await?;
        ta.execute(&lock_object("FOR NO KEY UPDATE"), &[]).await?;
        let second = async {
            if let Err(error) = tb.execute(&lock_object("FOR NO KEY UPDATE"), &[]).await {
                return code(&error);
            }
            match tb.execute(&link_from_object(0x181, THIRD), &[]).await {
                Ok(_) => tb.commit().await.err().as_ref().and_then(code),
                Err(error) => code(&error),
            }
        };
        let first = async {
            if until_waiting(&admin, pid_b).await.is_err() {
                return Some("B never waited".to_owned());
            }
            match ta.execute(&link_from_object(0x180, OTHER), &[]).await {
                Ok(_) => ta.commit().await.err().as_ref().and_then(code),
                Err(error) => code(&error),
            }
        };
        let (first, second) = tokio::join!(first, second);
        assert_eq!([first, second], [None, None]);
        assert_eq!(version_of(&mut app, OBJECT).await?, Some(2));
        db.drop().await
    })
}

// ---------------------------------------------------------------------------
// aprumo.confirmations: AP012
// ---------------------------------------------------------------------------

#[test]
fn ap012_a_confirmation_is_born_pending_and_never_in_the_future() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let person = format!("'{}'", uuid(PERSON));
        let hash = format!("'\\x{}'", "07".repeat(32));
        let closed: [&[(&str, &str)]; 8] = [
            &[("state", "'confirmed'")],
            &[("state", "'pending'"), ("confirmed_by", &person)],
            &[("state", "'pending'"), ("confirmed_at", "now()")],
            &[("state", "'pending'"), ("rejected_by", &person)],
            &[("state", "'pending'"), ("display_hash", &hash)],
            &[("state", "'pending'"), ("event", "1")],
            &[("state", "'pending'"), ("reason", "'stale'")],
            &[("state", "'pending'"), ("closed_at", "now()")],
        ];
        for extra in closed {
            let outcome = try_sql(&mut app, &insert(CONFIRMATION, "0 seconds", extra)).await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "{extra:?}");
        }
        // Created in the future: the trigger.
        let future = try_sql(&mut app, &pending(CONFIRMATION, "-1 hour")).await?;
        assert_eq!(future.as_deref(), Some(AP012));
        // A longer life than CONFIRM_TTL: the CHECK.
        let longer = try_sql(
            &mut app,
            &insert(CONFIRMATION, "0 seconds", &[("state", "'pending'")])
                .replace("+ interval '24 hours'", "+ interval '25 hours'"),
        )
        .await?;
        assert_eq!(longer.as_deref(), Some(CHECK_VIOLATION));
        // The agent is an agent; whom it acts for is what `behalf_kind`
        // says (U-5 of the review of C2a1).
        let born = pending(CONFIRMATION, "0 seconds");
        let (agent, person, role) = (uuid(AGENT), uuid(PERSON), uuid(ROLE));
        let mismatched = [
            born.replacen(&format!("'{agent}'"), &format!("'{person}'"), 1),
            born.replacen(&format!("'{agent}'"), &format!("'{}'", uuid(OBJECT)), 1),
            born.replacen(
                &format!("'{person}'"),
                &format!("'{}'", uuid(INTEGRATION)),
                1,
            ),
            born.replacen(&format!("'{person}'"), &format!("'{role}'"), 1),
            insert(
                CONFIRMATION,
                "0 seconds",
                &[
                    ("state", "'pending'"),
                    ("owner_role", &format!("'{person}'")),
                ],
            )
            .replace("'person', ", "'role', ")
            .replace(&format!("'{}'", uuid(DELEGATION)), "NULL"),
        ];
        for sql in &mismatched {
            assert_eq!(
                try_sql(&mut app, sql).await?.as_deref(),
                Some(AP012),
                "{sql}"
            );
        }
        // Born pending, now or dated back: accepted.
        ok(&mut app, &pending(CONFIRMATION, "0 seconds")).await?;
        ok(&mut app, &pending(CONFIRMATION + 1, "2 hours")).await?;
        db.drop().await
    })
}

/// The 20 columns of what a confirmation asks, one at a time, on a `sync`
/// row and on a `worker` row (with `outbox`, `recipients`,
/// `authority_snapshot` and `owner_role` filled): AP012 alone, never a
/// CHECK or a foreign key, while it stays pending and as it closes.
#[test]
fn ap012_what_a_confirmation_asks_never_changes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let worker_row = CONFIRMATION + 1;
        ok(&mut app, &pending(CONFIRMATION, "0 seconds")).await?;
        ok(
            &mut app,
            &insert(
                worker_row,
                "0 seconds",
                &[
                    ("state", "'pending'"),
                    ("outbox", &format!("'{}'", uuid(0x140))),
                    ("recipients", "'[]'"),
                    ("authority_snapshot", "'{\"v\": 2}'"),
                    ("owner_role", &format!("'{}'", uuid(ROLE))),
                ],
            )
            .replace("'sync'", "'worker'"),
        )
        .await?;
        let fresh = uuid(0x141);
        let changes = [
            format!("root = '{fresh}'"),
            format!("id = '{fresh}'"),
            "kind = CASE kind WHEN 'sync' THEN 'worker' ELSE 'sync' END".to_owned(),
            format!("outbox = '{fresh}'"),
            "op = 'doc.other'".to_owned(),
            format!("self_ref = '{}'", uuid(OTHER)),
            "input = '{\"a\": 1}'".to_owned(),
            format!("op_hash = '\\x{}'", "08".repeat(32)),
            "target_versions = '{\"x\": \"1\"}'".to_owned(),
            "read_versions = '{\"x\": \"1\"}'".to_owned(),
            "recipients = '[\"x\"]'".to_owned(),
            "effects = '{\"v\": 1, \"sets\": []}'".to_owned(),
            format!("agent = '{}'", uuid(INTEGRATION)),
            "behalf_kind = 'role'".to_owned(),
            format!("behalf = '{}'", uuid(SECOND_PERSON)),
            format!("delegation = '{fresh}'"),
            format!("owner_role = '{}'", uuid(SYSTEM)),
            "authority_snapshot = '{\"v\": 3}'".to_owned(),
            "created_at = created_at - interval '1 second'".to_owned(),
            "expires_at = expires_at + interval '1 second'".to_owned(),
        ];
        // Closed as cancelled: no other rule of the trigger looks at it.
        let close = "state = 'cancelled', reason = 'stale'";
        for row in [CONFIRMATION, worker_row] {
            for change in &changes {
                // While it stays pending ("changes only to close").
                let still = try_sql(&mut app, &update(row, change)).await?;
                assert_eq!(still.as_deref(), Some(AP012), "{row:x} pending: {change}");
                // Closing it with the change.
                let closing =
                    try_sql(&mut app, &update(row, &format!("{change}, {close}"))).await?;
                assert_eq!(closing.as_deref(), Some(AP012), "{row:x} closing: {change}");
            }
            // Nothing asked changes, and it stays pending: refused.
            let still = try_sql(&mut app, &update(row, "root = root")).await?;
            assert_eq!(still.as_deref(), Some(AP012), "{row:x}: root = root");
            // The control: closing alone works.
            assert_eq!(
                try_sql(&mut app, &update(row, close)).await?,
                None,
                "{row:x}"
            );
        }
        db.drop().await
    })
}

#[test]
fn ap012_a_closed_confirmation_never_changes_nor_reopens() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        ok(&mut app, &pending(CONFIRMATION, "0 seconds")).await?;
        ok(
            &mut app,
            &update(
                CONFIRMATION,
                &format!("state = 'rejected', rejected_by = '{}'", uuid(PERSON)),
            ),
        )
        .await?;
        // The close is dated by the database.
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT closed_at IS NOT NULL AND closed_at <= now() + interval '1 second'
                 FROM aprumo.confirmations WHERE id = $1::text::uuid",
                &[&uuid(CONFIRMATION)],
            )
            .await?;
        assert!(row.try_get::<_, bool>(0)?);
        tx.commit().await?;
        for change in [
            "state = 'pending', rejected_by = NULL, closed_at = NULL".to_owned(),
            "reason = 'stale', state = 'cancelled', rejected_by = NULL".to_owned(),
            format!("rejected_by = '{}'", uuid(SECOND_PERSON)),
        ] {
            let outcome = try_sql(&mut app, &update(CONFIRMATION, &change)).await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "{change}");
        }
        db.drop().await
    })
}

#[test]
fn ap012_only_a_person_confirms_and_only_before_it_expires() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let hash = "07".repeat(32);
        let confirm = |by: u128| {
            format!(
                "state = 'confirmed', confirmed_by = '{}', display_hash = '\\x{hash}', event = 1",
                uuid(by)
            )
        };
        ok(&mut app, &pending(CONFIRMATION, "0 seconds")).await?;
        // By the agent, an integration, the system, a non-principal Object
        // or a role: refused, to confirm and to reject.
        for by in [AGENT, INTEGRATION, SYSTEM, OBJECT, ROLE] {
            let outcome = try_sql(&mut app, &update(CONFIRMATION, &confirm(by))).await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "confirmed by {by:x}");
            let reject = format!("state = 'rejected', rejected_by = '{}'", uuid(by));
            let outcome = try_sql(&mut app, &update(CONFIRMATION, &reject)).await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "rejected by {by:x}");
        }
        // Expired (created 25 hours ago): refused even by a person.
        ok(&mut app, &pending(CONFIRMATION + 1, "25 hours")).await?;
        let outcome = try_sql(&mut app, &update(CONFIRMATION + 1, &confirm(PERSON))).await?;
        assert_eq!(outcome.as_deref(), Some(AP012), "expired");
        // The control: a person, in time. `confirmed_at` is the database's.
        ok(&mut app, &update(CONFIRMATION, &confirm(PERSON))).await?;
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT confirmed_at = closed_at FROM aprumo.confirmations WHERE id = $1::text::uuid",
                &[&uuid(CONFIRMATION)],
            )
            .await?;
        assert!(row.try_get::<_, bool>(0)?);
        tx.commit().await?;
        db.drop().await
    })
}

#[test]
fn ap012_only_the_shredder_deletes_and_only_after_the_retention() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let mut worker = db
            .connect_as(Role::Worker(aprumo_postgres::worker::partition_of(ROOT_A)))
            .await?;
        ok(&mut app, &pending(CONFIRMATION, "0 seconds")).await?;
        ok(&mut app, &pending(CONFIRMATION + 1, "2 days")).await?;
        ok(&mut app, &pending(CONFIRMATION + 2, "31 days")).await?;
        let delete =
            |id: u128| format!("DELETE FROM aprumo.confirmations WHERE id = '{}'", uuid(id));
        // The app and the worker have no DELETE.
        assert_eq!(
            try_sql(&mut app, &delete(CONFIRMATION + 2))
                .await?
                .as_deref(),
            Some(INSUFFICIENT_PRIVILEGE)
        );
        assert_eq!(
            try_sql(&mut worker, &delete(CONFIRMATION + 2))
                .await?
                .as_deref(),
            Some(INSUFFICIENT_PRIVILEGE)
        );
        // The owner side (a superuser): AP012 holds for it too.
        assert_eq!(
            refused_as_admin(&mut admin, &delete(CONFIRMATION + 2)).await?,
            AP012
        );
        // The shredder: not a live one, not a recent one.
        assert_eq!(
            try_sql(&mut shredder, &delete(CONFIRMATION))
                .await?
                .as_deref(),
            Some(AP012),
            "live"
        );
        assert_eq!(
            try_sql(&mut shredder, &delete(CONFIRMATION + 1))
                .await?
                .as_deref(),
            Some(AP012),
            "expired, but younger than the retention"
        );
        // Past the retention: deleted, with its views.
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.confirmation_views (root, confirmation, person, display_hash, shown_at, last_shown_at)
                 VALUES ('{}', '{}', '{}', '\\x{}', now(), now())",
                root(),
                uuid(CONFIRMATION + 2),
                uuid(PERSON),
                "07".repeat(32)
            ),
        )
        .await?;
        assert_eq!(
            try_sql(&mut shredder, &delete(CONFIRMATION + 2)).await?,
            None
        );
        let tx = begin_root(&mut app, ROOT_A).await?;
        let views: i64 = tx
            .query_one("SELECT count(*) FROM aprumo.confirmation_views", &[])
            .await?
            .try_get(0)?;
        assert_eq!(views, 0);
        tx.commit().await?;
        // TRUNCATE: refused on every table that holds confirmations.
        for table in [
            "confirmations",
            "confirmation_views",
            "confirmation_step_ups",
            "confirmation_counts",
        ] {
            let outcome = admin
                .batch_execute(&format!("TRUNCATE aprumo.{table} CASCADE"))
                .await
                .err()
                .as_ref()
                .and_then(code);
            assert_eq!(outcome.as_deref(), Some(AP012), "{table}");
        }
        db.drop().await
    })
}

#[test]
fn ap012_a_view_changes_only_its_last_shown_at_and_never_back() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        ok(&mut app, &pending(CONFIRMATION, "0 seconds")).await?;
        let hash = "07".repeat(32);
        // The app's times are ignored: the database writes both.
        ok(
            &mut app,
            &format!(
                "INSERT INTO aprumo.confirmation_views (root, confirmation, person, display_hash, shown_at, last_shown_at)
                 VALUES ('{}', '{}', '{}', '\\x{hash}', now() - interval '1 day', now() - interval '1 day')",
                root(),
                uuid(CONFIRMATION),
                uuid(PERSON)
            ),
        )
        .await?;
        // Shown to someone who is not a person: refused.
        for to in [AGENT, INTEGRATION, OBJECT] {
            let outcome = try_sql(
                &mut app,
                &format!(
                    "INSERT INTO aprumo.confirmation_views (root, confirmation, person, display_hash, shown_at, last_shown_at)
                     VALUES ('{}', '{}', '{}', '\\x{hash}', now(), now())",
                    root(),
                    uuid(CONFIRMATION),
                    uuid(to)
                ),
            )
            .await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "{to:x}");
        }
        let read = "SELECT shown_at > now() - interval '1 minute', last_shown_at = shown_at
                    FROM aprumo.confirmation_views";
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx.query_one(read, &[]).await?;
        assert!(row.try_get::<_, bool>(0)?);
        assert!(row.try_get::<_, bool>(1)?);
        tx.commit().await?;
        // last_shown_at: only forward, by the database.
        ok(
            &mut app,
            "UPDATE aprumo.confirmation_views SET last_shown_at = now() - interval '1 day'",
        )
        .await?;
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT last_shown_at >= shown_at FROM aprumo.confirmation_views",
                &[],
            )
            .await?;
        assert!(row.try_get::<_, bool>(0)?);
        tx.commit().await?;
        for change in [
            "shown_at = now() - interval '1 day'".to_owned(),
            format!("person = '{}'", uuid(SECOND_PERSON)),
            format!("display_hash = '\\x{}'", "08".repeat(32)),
        ] {
            let outcome = try_sql(
                &mut app,
                &format!("UPDATE aprumo.confirmation_views SET {change}"),
            )
            .await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "{change}");
        }
        // No DELETE for the app; the owner side: only with the confirmation.
        assert_eq!(
            try_sql(&mut app, "DELETE FROM aprumo.confirmation_views")
                .await?
                .as_deref(),
            Some(INSUFFICIENT_PRIVILEGE)
        );
        assert_eq!(
            refused_as_admin(&mut admin, "DELETE FROM aprumo.confirmation_views").await?,
            AP012
        );
        db.drop().await
    })
}

#[test]
fn ap012_a_step_up_row_is_born_empty_only_grows_and_stays() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        let born = |value: &str| {
            format!(
                "INSERT INTO aprumo.confirmation_step_ups (root, person, last_step_up)
                 VALUES ('{}', '{}', {value})",
                root(),
                uuid(PERSON)
            )
        };
        assert_eq!(
            try_sql(&mut app, &born("10")).await?.as_deref(),
            Some(AP012)
        );
        ok(&mut app, &born("NULL")).await?;
        let set =
            |value: &str| format!("UPDATE aprumo.confirmation_step_ups SET last_step_up = {value}");
        ok(&mut app, &set("100")).await?;
        for value in ["100", "99", "NULL"] {
            assert_eq!(
                try_sql(&mut app, &set(value)).await?.as_deref(),
                Some(AP012),
                "{value}"
            );
        }
        ok(&mut app, &set("101")).await?;
        assert_eq!(
            try_sql(
                &mut app,
                &format!(
                    "UPDATE aprumo.confirmation_step_ups SET person = '{}'",
                    uuid(SECOND_PERSON)
                )
            )
            .await?
            .as_deref(),
            Some(AP012)
        );
        assert_eq!(
            try_sql(&mut app, "DELETE FROM aprumo.confirmation_step_ups")
                .await?
                .as_deref(),
            Some(INSUFFICIENT_PRIVILEGE)
        );
        assert_eq!(
            refused_as_admin(&mut admin, "DELETE FROM aprumo.confirmation_step_ups").await?,
            AP012
        );
        db.drop().await
    })
}

// ---------------------------------------------------------------------------
// aprumo.confirmation_counts (D-0198, D-0213, D-0224)
// ---------------------------------------------------------------------------

fn count_insert(window: &str) -> String {
    format!(
        "INSERT INTO aprumo.confirmation_counts (root, behalf, window_start, proposals)
         VALUES ('{}', '{}', {window}, 1)",
        root(),
        uuid(PERSON)
    )
}

/// The upsert the executor runs: opens the window or counts one more.
fn count_upsert(window: &str) -> String {
    format!(
        "{} ON CONFLICT (root, behalf, window_start)
         DO UPDATE SET proposals = aprumo.confirmation_counts.proposals + 1",
        count_insert(window)
    )
}

fn count_update(window: &str, set: &str) -> String {
    format!("UPDATE aprumo.confirmation_counts SET {set} WHERE window_start = {window}")
}

/// The current window: the UTC hour, by the database's clock.
const THIS_HOUR: &str = "date_trunc('hour', statement_timestamp(), 'UTC')";
/// The hour before (never the current one, never past the retention).
const LAST_HOUR: &str = "date_trunc('hour', statement_timestamp(), 'UTC') - interval '1 hour'";
/// The two hours that straddle the bound of the retention: the last
/// window that starts before it and the first that starts at or after it
/// (never the current hour). A window always starts on the hour, so these
/// two are the edge.
const PAST_RETENTION: &str =
    "date_trunc('hour', aprumo.confirmation_retained_since() - interval '1 microsecond', 'UTC')";
const WITHIN_RETENTION: &str = "date_trunc('hour', aprumo.confirmation_retained_since() - interval '1 microsecond', 'UTC') + interval '1 hour'";

/// Only the current window is born and grows; a window past the retention
/// may be born (it is deletable at once and holds no ceiling); counters
/// only grow; keys never change. AP012 alone, in every case.
#[test]
fn ap012_counts_only_grow_and_never_open_a_future_hour() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        for window in [
            format!("{THIS_HOUR} + interval '1 hour'"),
            LAST_HOUR.to_owned(),
            WITHIN_RETENTION.to_owned(),
        ] {
            let born = try_sql(&mut app, &count_insert(&window)).await?;
            assert_eq!(born.as_deref(), Some(AP012), "born at {window}");
        }
        ok(&mut app, &count_upsert(THIS_HOUR)).await?;
        ok(&mut app, &count_upsert(THIS_HOUR)).await?;
        ok(&mut app, &count_update(THIS_HOUR, "created = 2")).await?;
        ok(&mut app, &count_insert(PAST_RETENTION)).await?;
        let changes = [
            (THIS_HOUR, "proposals = 1".to_owned()),
            (THIS_HOUR, "created = 1".to_owned()),
            (THIS_HOUR, format!("behalf = '{}'", uuid(SECOND_PERSON))),
            (
                THIS_HOUR,
                "window_start = window_start - interval '1 hour'".to_owned(),
            ),
            (
                THIS_HOUR,
                "window_start = window_start + interval '30 minutes'".to_owned(),
            ),
            (THIS_HOUR, format!("root = '{}'", uuid(0x141))),
            // Only the current window grows.
            (PAST_RETENTION, "proposals = proposals + 1".to_owned()),
            (PAST_RETENTION, "created = created + 1".to_owned()),
        ];
        for (window, change) in &changes {
            let outcome = try_sql(&mut app, &count_update(window, change)).await?;
            assert_eq!(outcome.as_deref(), Some(AP012), "{window}: {change}");
        }
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                &format!(
                    "SELECT proposals, created FROM aprumo.confirmation_counts
                     WHERE window_start = {THIS_HOUR}"
                ),
                &[],
            )
            .await?;
        assert_eq!(
            (row.try_get::<_, i32>(0)?, row.try_get::<_, i32>(1)?),
            (2, 2)
        );
        tx.commit().await?;
        db.drop().await
    })
}

/// Only the shredder deletes a count, and only a window past the
/// retention: the same bound as the INSERT.
#[test]
fn ap012_only_the_shredder_deletes_a_count_past_the_retention() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        ok(&mut app, &count_insert(THIS_HOUR)).await?;
        ok(&mut app, &count_insert(PAST_RETENTION)).await?;
        let delete = |window: &str| {
            format!("DELETE FROM aprumo.confirmation_counts WHERE window_start = {window}")
        };
        assert_eq!(
            try_sql(&mut app, &delete(PAST_RETENTION)).await?.as_deref(),
            Some(INSUFFICIENT_PRIVILEGE)
        );
        assert_eq!(
            refused_as_admin(&mut admin, &delete(PAST_RETENTION)).await?,
            AP012
        );
        assert_eq!(
            try_sql(&mut shredder, &delete(THIS_HOUR)).await?.as_deref(),
            Some(AP012)
        );
        assert_eq!(try_sql(&mut shredder, &delete(PAST_RETENTION)).await?, None);
        db.drop().await
    })
}

/// The window is the UTC hour whatever the session's time zone (S-N4,
/// D-0213). Asia/Kolkata is UTC+5:30, so its local hours start at :30 UTC
/// and none of them is a UTC hour. Deterministic at any minute.
#[test]
fn counts_window_is_the_utc_hour_in_any_session_time_zone() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let _ = base(&db).await?;
        let mut app = db.connect_as(Role::App).await?;
        app.batch_execute("SET TimeZone = 'Asia/Kolkata'").await?;
        // The UTC hour: born, and it grows.
        ok(&mut app, &count_upsert(THIS_HOUR)).await?;
        ok(&mut app, &count_upsert(THIS_HOUR)).await?;
        // A local hour (in the session's zone) is never the current window.
        let local = try_sql(
            &mut app,
            &count_insert("date_trunc('hour', statement_timestamp())"),
        )
        .await?;
        assert_eq!(local.as_deref(), Some(AP012));
        // A local hour past the retention passes the trigger, and only the
        // CHECK on the UTC hour refuses it.
        let old_local = try_sql(
            &mut app,
            &count_insert(
                "date_trunc('hour', aprumo.confirmation_retained_since()) - interval '1 day'",
            ),
        )
        .await?;
        assert_eq!(old_local.as_deref(), Some(CHECK_VIOLATION));
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT proposals, extract(minute FROM window_start AT TIME ZONE 'UTC')::float8
                 FROM aprumo.confirmation_counts",
                &[],
            )
            .await?;
        assert_eq!(row.try_get::<_, i32>(0)?, 2);
        assert_eq!(row.try_get::<_, f64>(1)?, 0.0);
        tx.commit().await?;
        db.drop().await
    })
}

// ---------------------------------------------------------------------------
// The constants and the SQL agree; the sweep
// ---------------------------------------------------------------------------

/// `CONFIRM_TTL` is the CHECK; `CONFIRMATION_RETENTION` is
/// `aprumo.confirmation_retained_since()`, which the INSERT, the UPDATE and
/// the DELETE of the counts and the DELETE of the confirmations all use:
/// one edge test for the three rules of the counts.
#[test]
fn confirmation_intervals_match_the_constants() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let ttl = i64::try_from(CONFIRM_TTL.as_secs())?;
        let retention = i64::try_from(CONFIRMATION_RETENTION.as_secs())?;
        assert_eq!(ttl, 24 * 60 * 60);
        assert_eq!(retention, 30 * 24 * 60 * 60);
        // CONFIRM_TTL is the CHECK: one second off either way is refused.
        for (delta, expected) in [
            (0_i64, None),
            (1, Some(CHECK_VIOLATION)),
            (-1, Some(CHECK_VIOLATION)),
        ] {
            let sql = pending(
                CONFIRMATION + 10 + u128::from(delta.unsigned_abs()),
                "1 minute",
            )
            .replace(
                "+ interval '24 hours'",
                &format!("+ make_interval(secs => {})", ttl + delta),
            );
            assert_eq!(
                try_sql(&mut app, &sql).await?.as_deref(),
                expected,
                "{delta}"
            );
        }
        // The function is the constant.
        let tx = begin_root(&mut app, ROOT_A).await?;
        let seconds: f64 = tx
            .query_one(
                "SELECT extract(epoch FROM statement_timestamp() - aprumo.confirmation_retained_since())::float8",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(seconds, f64::from(u32::try_from(retention)?));
        // Confirmations: a minute short of the retention is kept, a minute
        // past it is deleted.
        ok(
            &mut app,
            &pending(CONFIRMATION, &format!("{} seconds", retention - 60)),
        )
        .await?;
        ok(
            &mut app,
            &pending(CONFIRMATION + 1, &format!("{} seconds", retention + 60)),
        )
        .await?;
        let delete =
            |id: u128| format!("DELETE FROM aprumo.confirmations WHERE id = '{}'", uuid(id));
        assert_eq!(
            try_sql(&mut shredder, &delete(CONFIRMATION))
                .await?
                .as_deref(),
            Some(AP012)
        );
        assert_eq!(
            try_sql(&mut shredder, &delete(CONFIRMATION + 1)).await?,
            None
        );
        // Counts, at the edge: an hour inside the bound is neither born
        // nor deleted; an hour past it is born, never grows, and is deleted.
        assert_eq!(
            try_sql(&mut app, &count_insert(WITHIN_RETENTION))
                .await?
                .as_deref(),
            Some(AP012)
        );
        ok(&mut app, &count_insert(PAST_RETENTION)).await?;
        assert_eq!(
            try_sql(&mut app, &count_update(PAST_RETENTION, "proposals = 2"))
                .await?
                .as_deref(),
            Some(AP012)
        );
        // An hour inside the bound exists only as the current window that
        // grew old; the current one stands in for it here.
        ok(&mut app, &count_insert(THIS_HOUR)).await?;
        let kept = try_sql(
            &mut shredder,
            "DELETE FROM aprumo.confirmation_counts
             WHERE window_start >= aprumo.confirmation_retained_since()",
        )
        .await?;
        assert_eq!(kept.as_deref(), Some(AP012));
        // The last window before the bound is deleted.
        let gone = try_sql(
            &mut shredder,
            &format!(
                "DELETE FROM aprumo.confirmation_counts WHERE window_start = {PAST_RETENTION}"
            ),
        )
        .await?;
        assert_eq!(gone, None);
        // `retention + 1 h` (U-3 of the review): born and deleted.
        let older = format!("{THIS_HOUR} - make_interval(secs => {retention}) - interval '1 hour'");
        ok(&mut app, &count_insert(&older)).await?;
        let gone = try_sql(
            &mut shredder,
            &format!("DELETE FROM aprumo.confirmation_counts WHERE window_start = {older}"),
        )
        .await?;
        assert_eq!(gone, None);
        // Only the current window is left: both deletes took their row.
        let tx = begin_root(&mut app, ROOT_A).await?;
        let left: Vec<bool> = tx
            .query(
                &format!("SELECT window_start = {THIS_HOUR} FROM aprumo.confirmation_counts"),
                &[],
            )
            .await?
            .iter()
            .map(|row| row.try_get(0))
            .collect::<Result<_, _>>()?;
        tx.commit().await?;
        assert_eq!(left, [true]);
        db.drop().await
    })
}

#[test]
fn sweep_confirmations_deletes_in_batches_what_the_retention_lets_go() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = base(&db).await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        // One more than a batch past the retention, one recent, one live.
        let old = u128::try_from(CONFIRMATION_SWEEP_BATCH)? + 1;
        let tx = begin_root(&mut app, ROOT_A).await?;
        for n in 0..old {
            tx.execute(&pending(0x10_000 + n, "31 days"), &[]).await?;
        }
        tx.execute(&pending(CONFIRMATION, "2 days"), &[]).await?;
        tx.execute(&pending(CONFIRMATION + 1, "0 seconds"), &[])
            .await?;
        tx.execute(
            &format!(
                "INSERT INTO aprumo.confirmation_views (root, confirmation, person, display_hash, shown_at, last_shown_at)
                 VALUES ('{}', '{}', '{}', '\\x{}', now(), now())",
                root(),
                uuid(0x10_000),
                uuid(PERSON),
                "07".repeat(32)
            ),
            &[],
        )
        .await?;
        tx.execute(&count_insert(PAST_RETENTION), &[]).await?;
        tx.execute(&count_insert(THIS_HOUR), &[]).await?;
        tx.commit().await?;
        let swept = sweep_confirmations(&mut shredder, ROOT_A).await?;
        assert_eq!(swept.confirmations, u64::try_from(old)?);
        assert_eq!(swept.count_windows, 1);
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT (SELECT count(*) FROM aprumo.confirmations),
                        (SELECT count(*) FROM aprumo.confirmation_views),
                        (SELECT count(*) FROM aprumo.confirmation_counts)",
                &[],
            )
            .await?;
        assert_eq!(row.try_get::<_, i64>(0)?, 2);
        assert_eq!(row.try_get::<_, i64>(1)?, 0);
        assert_eq!(row.try_get::<_, i64>(2)?, 1);
        tx.commit().await?;
        // Nothing left to sweep.
        let again = sweep_confirmations(&mut shredder, ROOT_A).await?;
        assert_eq!((again.confirmations, again.count_windows), (0, 0));
        db.drop().await
    })
}

// ---------------------------------------------------------------------------
// A worker of another partition (S-I4)
// ---------------------------------------------------------------------------

/// A worker of another partition, with the `app.root` of a root it does
/// not serve, sees none of its confirmation rows, writes none and changes
/// none. On `confirmations` and `confirmation_views` the trigger is the
/// first wall (its EXISTS sees no principal, so AP012 comes before the
/// RLS); the WITH CHECK of the RLS is the second, proven by the policies
/// snapshot, by the reads that return 0 and by the UPDATEs that touch 0
/// rows.
#[test]
fn a_worker_of_another_partition_never_reaches_the_confirmation_tables() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let seeded = common::seed(&db, ROOT_A, 0x500).await?;
        let other = (aprumo_postgres::worker::partition_of(ROOT_A) + 1)
            % aprumo_postgres::worker::PARTITION_COUNT;
        let mut worker = db.connect_as(Role::Worker(other)).await?;
        let tx = begin_root(&mut worker, ROOT_A).await?;
        for table in [
            "confirmations",
            "confirmation_views",
            "confirmation_step_ups",
            "confirmation_counts",
        ] {
            let seen: i64 = tx
                .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
                .await?
                .try_get(0)?;
            assert_eq!(seen, 0, "{table}");
        }
        let updates = [
            "UPDATE aprumo.confirmations SET state = 'cancelled', reason = 'stolen'",
            "UPDATE aprumo.confirmation_views SET last_shown_at = now()",
            "UPDATE aprumo.confirmation_step_ups SET last_step_up = 1",
            "UPDATE aprumo.confirmation_counts SET proposals = proposals + 1",
        ];
        for sql in updates {
            assert_eq!(tx.execute(sql, &[]).await?, 0, "{sql}");
        }
        tx.commit().await?;
        // The tables whose trigger reads no principal meet the partition's
        // WITH CHECK; the other two refuse first (their trigger finds no
        // principal it may see).
        let inserts = [
            (
                format!(
                    "INSERT INTO aprumo.confirmation_step_ups (root, person) VALUES ('{}', '{}')",
                    seeded.root, seeded.agent
                ),
                INSUFFICIENT_PRIVILEGE,
            ),
            (
                format!(
                    "INSERT INTO aprumo.confirmation_counts (root, behalf, window_start, proposals)
                     VALUES ('{}', '{}', {THIS_HOUR}, 1)",
                    seeded.root, seeded.agent
                ),
                INSUFFICIENT_PRIVILEGE,
            ),
            (
                format!(
                    "INSERT INTO aprumo.confirmation_views (root, confirmation, person, display_hash, shown_at, last_shown_at)
                     VALUES ('{}', '{}', '{}', sha256('y'), now(), now())",
                    seeded.root, seeded.confirmation, seeded.person
                ),
                AP012,
            ),
            (
                format!(
                    "INSERT INTO aprumo.confirmations
                       (root, id, kind, op, input, op_hash, target_versions, read_versions, effects,
                        agent, behalf_kind, behalf, delegation, state, expires_at)
                     VALUES ('{}', '{}', 'sync', 'account.freeze', '{{}}', sha256('x'), '{{}}', '{{}}',
                             '{{\"v\": 1}}', '{}', 'person', '{}', '{}', 'pending', now() + interval '24 hours')",
                    seeded.root,
                    uuid(0x599),
                    seeded.agent,
                    seeded.person,
                    seeded.link
                ),
                AP012,
            ),
        ];
        for (sql, expected) in &inserts {
            let outcome = try_sql(&mut worker, sql).await?;
            assert_eq!(outcome.as_deref(), Some(*expected), "{sql}");
        }
        // The rows are as they were, seen from the app.
        let mut app = db.connect_as(Role::App).await?;
        let tx = begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT (SELECT count(*) FROM aprumo.confirmations WHERE state = 'pending'),
                        (SELECT count(*) FROM aprumo.confirmation_views),
                        (SELECT count(*) FROM aprumo.confirmation_step_ups WHERE last_step_up IS NULL),
                        (SELECT sum(proposals) FROM aprumo.confirmation_counts)",
                &[],
            )
            .await?;
        for column in 0..4 {
            assert_eq!(row.try_get::<_, i64>(column)?, 1, "{column}");
        }
        tx.commit().await?;
        db.drop().await
    })
}

// ---------------------------------------------------------------------------
// The cost of objects.version (perf job)
// ---------------------------------------------------------------------------

/// Statements per measured kind.
const PERF_STATEMENTS: u128 = 5_000;
/// Statements per transaction (each one well under the app role's 5 s).
const PERF_BATCH: u128 = 500;
/// Ceiling on the mean time of one measured statement.
const PERF_CEILING_MICROS: u128 = 2_000;

/// Runs `sql(n)` for every `n` below [`PERF_STATEMENTS`] as the app, in
/// transactions of [`PERF_BATCH`], and returns the mean in microseconds.
async fn mean_micros(
    app: &mut Client,
    sql: impl Fn(u128) -> String,
) -> Result<u128, Box<dyn Error>> {
    let started = std::time::Instant::now();
    for batch in 0..PERF_STATEMENTS / PERF_BATCH {
        let tx = begin_root(app, ROOT_A).await?;
        for n in batch * PERF_BATCH..(batch + 1) * PERF_BATCH {
            tx.batch_execute(&sql(n)).await?;
        }
        tx.commit().await?;
    }
    Ok(started.elapsed().as_micros() / PERF_STATEMENTS)
}

/// The load measured: an UPDATE of an app Object, one of a base Object, a
/// Link of the app, a base Link. Returns the four means, in microseconds.
async fn version_load(db: &TestDb) -> Result<[u128; 4], Box<dyn Error>> {
    let mut app = base(db).await?;
    let r = root();
    let tx = begin_root(&mut app, ROOT_A).await?;
    tx.batch_execute(&format!(
        "INSERT INTO aprumo.objects (root, id, type)
         SELECT '{r}', ('00000000-0000-0000-0001-' || lpad(to_hex(n), 12, '0'))::uuid, 'Doc'
         FROM generate_series(0, 99) n;
         INSERT INTO aprumo.objects (root, id, type)
         SELECT '{r}', ('00000000-0000-0000-0002-' || lpad(to_hex(n), 12, '0'))::uuid, 'aprumo.Role'
         FROM generate_series(0, 99) n;"
    ))
    .await?;
    tx.commit().await?;
    let object = |kind: u128, n: u128| format!("00000000-0000-0000-000{kind}-{:012x}", n % 100);
    let link = |kind: u128, n: u128| format!("00000000-0000-0000-000{kind}-{n:012x}");
    let app_update = mean_micros(&mut app, |n| {
        format!(
            "UPDATE aprumo.objects SET attrs = jsonb_build_object('n', {n}) WHERE root = '{r}' AND id = '{}'",
            object(1, n)
        )
    })
    .await?;
    let base_update = mean_micros(&mut app, |n| {
        format!(
            "UPDATE aprumo.objects SET attrs = jsonb_build_object('n', {n}) WHERE root = '{r}' AND id = '{}'",
            object(2, n)
        )
    })
    .await?;
    let app_link = mean_micros(&mut app, |n| {
        format!(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id) VALUES ('{r}', '{}', 'Tag', '{}', '{}')",
            link(3, n),
            object(1, n),
            object(2, n / 100)
        )
    })
    .await?;
    let base_link = mean_micros(&mut app, |n| {
        format!(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id) VALUES ('{r}', '{}', 'aprumo.Note', '{}', '{}')",
            link(4, n),
            object(1, n),
            object(2, n / 100)
        )
    })
    .await?;
    Ok([app_update, base_update, app_link, base_link])
}

/// What `objects.version` costs: the same load on a base migrated up to
/// 0018 and on one migrated only up to 0017 (0018 marked as applied before
/// `migrate()` runs, so no trigger is ever turned off). The numbers go to
/// the PR and the CHANGELOG.
#[test]
#[ignore = "perf job: the cost of objects.version"]
fn objects_version_cost() -> TestResult {
    run(async {
        // The order alternates between rounds, so neither base always
        // runs on a warmer server.
        let mut with = [0_u128; 4];
        let mut without = [0_u128; 4];
        for round in 0..PERF_ROUNDS {
            if round % 2 == 0 {
                add(&mut without, up_to_0017_load().await?);
                add(&mut with, with_0018_load().await?);
            } else {
                add(&mut with, with_0018_load().await?);
                add(&mut without, up_to_0017_load().await?);
            }
        }
        let rounds = u128::from(PERF_ROUNDS);
        let with = with.map(|sum| sum / rounds);
        let without = without.map(|sum| sum / rounds);
        let names = [
            "UPDATE of an app Object",
            "UPDATE of a base Object",
            "Link of the app",
            "base Link",
        ];
        for ((name, w), wo) in names.iter().zip(with).zip(without) {
            println!(
                "objects.version: {name}: {w} µs with 0018, {wo} µs up to 0017 (delta {} µs); means of {PERF_STATEMENTS} over {PERF_ROUNDS} rounds",
                i128::try_from(w)? - i128::try_from(wo)?
            );
            assert!(w < PERF_CEILING_MICROS, "{name}: {w} µs");
        }
        Ok(())
    })
}

/// Rounds of `objects_version_cost`, each on a fresh pair of databases.
const PERF_ROUNDS: u8 = 4;

fn add(sum: &mut [u128; 4], load: [u128; 4]) {
    for (total, one) in sum.iter_mut().zip(load) {
        *total += one;
    }
}

/// The load on a database migrated only up to 0017.
async fn up_to_0017_load() -> Result<[u128; 4], Box<dyn Error>> {
    let before = TestDb::fresh_after(
        "CREATE SCHEMA aprumo;
         CREATE TABLE aprumo.migrations (version integer PRIMARY KEY);
         INSERT INTO aprumo.migrations VALUES (18);",
    )
    .await?;
    let admin = before.connect_as(Role::Admin).await?;
    let has_version: bool = admin
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM information_schema.columns
                            WHERE table_schema = 'aprumo' AND table_name = 'objects'
                              AND column_name = 'version')",
            &[],
        )
        .await?
        .try_get(0)?;
    assert!(!has_version, "the base line has no objects.version");
    drop(admin);
    let load = version_load(&before).await?;
    before.drop().await?;
    Ok(load)
}

/// The load on a database migrated with 0018.
async fn with_0018_load() -> Result<[u128; 4], Box<dyn Error>> {
    let after = TestDb::fresh().await?;
    let load = version_load(&after).await?;
    after.drop().await?;
    Ok(load)
}
