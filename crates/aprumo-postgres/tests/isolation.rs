//! Attack tests for root isolation (design B1). Every test plays the attacker
//! and expects to fail.

mod common;

use std::time::{Duration, Instant};

use aprumo::id::RootId;
use aprumo_postgres::{Error, UnsafeReason};
use common::{ROOT_A, ROOT_B, ROOT_TABLES, Role, TestDb, TestResult, run, seed, sqlstate, uuid};
use tokio_postgres::Client;

const INSUFFICIENT_PRIVILEGE: &str = "42501";
const FOREIGN_KEY_VIOLATION: &str = "23503";
const UNIQUE_VIOLATION: &str = "23505";
const TRANSACTION_TIMEOUT: &str = "25P04";

async fn seeded() -> Result<(TestDb, common::Seed, common::Seed), Box<dyn std::error::Error>> {
    let db = TestDb::fresh().await?;
    let a = seed(&db, ROOT_A, 0x100).await?;
    let b = seed(&db, ROOT_B, 0x200).await?;
    Ok((db, a, b))
}

/// A superuser transaction bound to `root` by hand: `begin_root` refuses
/// superusers, but these tests need one to show what holds even for them.
async fn superuser_tx(
    client: &mut Client,
    root: RootId,
) -> Result<tokio_postgres::Transaction<'_>, tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute(
        "SELECT set_config('app.root', $1, true)",
        &[&uuid(root.raw())],
    )
    .await?;
    Ok(tx)
}

async fn count(client: &Client, table: &str) -> Result<i64, tokio_postgres::Error> {
    let row = client
        .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
        .await?;
    row.try_get(0)
}

#[test]
fn without_app_root_every_table_is_empty() -> TestResult {
    run(async {
        let (db, _, _) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        for table in ROOT_TABLES {
            assert_eq!(count(&app, table).await?, 0, "{table} without app.root");
        }

        let tx = app.transaction().await?;
        tx.execute("SELECT set_config('app.root', '', true)", &[])
            .await?;
        for table in ROOT_TABLES {
            let row = tx
                .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
                .await?;
            assert_eq!(row.try_get::<_, i64>(0)?, 0, "{table} with empty app.root");
        }
        tx.rollback().await?;
        db.drop().await
    })
}

#[test]
fn root_a_cannot_read_root_b() -> TestResult {
    run(async {
        let (db, _, b) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        for table in ROOT_TABLES {
            let key = if table == "roots" { "id" } else { "root" };
            let row = tx
                .query_one(
                    &format!("SELECT count(*) FROM aprumo.{table} WHERE {key} = $1::text::uuid"),
                    &[&b.root],
                )
                .await?;
            assert_eq!(
                row.try_get::<_, i64>(0)?,
                0,
                "{table} rows of B seen from A"
            );
            let total = tx
                .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
                .await?;
            assert!(
                total.try_get::<_, i64>(0)? > 0,
                "{table} rows of A are visible"
            );
        }
        tx.rollback().await?;
        db.drop().await
    })
}

#[test]
fn root_a_cannot_insert_into_root_b() -> TestResult {
    run(async {
        let (db, _, b) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        let new_id = uuid(0x999);
        let attempts = [
            "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, '')",
            "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'Account')",
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Owner', $3::text::uuid, $4::text::uuid)",
            "INSERT INTO aprumo.events
               (root, seq, format_version, kind, actor_kind, actor_id, origin, hash)
             VALUES ($1::text::uuid, 2, 1, 'x', 'person', $1::text::uuid, 'direct', sha256('x'))",
            "INSERT INTO aprumo.event_commitments
               (root, seq, field, commitment, author_kinds, author_ids)
             VALUES ($1::text::uuid, 1, 'other', sha256('x'), '{}', '{}')",
            "INSERT INTO aprumo.event_values (root, seq, field, salt, value)
             VALUES ($1::text::uuid, 1, 'holder', '\\x000102030405060708090a0b0c0d0e0f', 'x')",
        ];
        let b_root = uuid(0xbb);
        for sql in attempts {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            let params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
                if sql.contains("aprumo.roots") {
                    vec![&b_root]
                } else if sql.contains("aprumo.objects") {
                    vec![&b.root, &new_id]
                } else if sql.contains("aprumo.links") {
                    vec![&b.root, &new_id, &b.object, &b.other_object]
                } else {
                    vec![&b.root]
                };
            let result = tx.execute(sql, &params).await;
            let error = result.err().ok_or("insert into another root succeeded")?;
            assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE), "{sql}");
        }
        db.drop().await
    })
}

#[test]
fn root_a_cannot_update_or_delete_root_b() -> TestResult {
    run(async {
        let (db, a, b) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;

        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let updated = tx
            .execute(
                "UPDATE aprumo.objects SET type = 'Stolen' WHERE root = $1::text::uuid",
                &[&b.root],
            )
            .await?;
        assert_eq!(updated, 0);
        let deleted = tx
            .execute(
                "DELETE FROM aprumo.links WHERE root = $1::text::uuid",
                &[&b.root],
            )
            .await?;
        assert_eq!(deleted, 0);
        let deleted = tx
            .execute(
                "DELETE FROM aprumo.objects WHERE root = $1::text::uuid",
                &[&b.root],
            )
            .await?;
        assert_eq!(deleted, 0);
        tx.commit().await?;

        // Moving a row of A into B is refused by WITH CHECK.
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let moved = tx
            .execute(
                "UPDATE aprumo.objects SET root = $1::text::uuid WHERE id = $2::text::uuid",
                &[&b.root, &a.object],
            )
            .await;
        let error = moved
            .err()
            .ok_or("moving a row to another root succeeded")?;
        assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE));
        drop(tx);

        let mut b_view = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut b_view, ROOT_B).await?;
        let row = tx
            .query_one(
                "SELECT count(*) FROM aprumo.objects WHERE type = 'Account'",
                &[],
            )
            .await?;
        assert_eq!(row.try_get::<_, i64>(0)?, 2, "B's objects are untouched");
        let row = tx
            .query_one("SELECT count(*) FROM aprumo.links", &[])
            .await?;
        assert_eq!(row.try_get::<_, i64>(0)?, 1, "B's link is untouched");
        tx.rollback().await?;
        db.drop().await
    })
}

#[test]
fn link_across_roots_is_refused_by_the_composite_foreign_key() -> TestResult {
    run(async {
        let (db, a, b) = seeded().await?;
        let sql = "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
                   VALUES ($1::text::uuid, $2::text::uuid, 'Owner', $3::text::uuid, $4::text::uuid)";
        let new_link = uuid(0x998);
        // Same result through the app role and through direct SQL as superuser.
        let mut app = db.connect_as(Role::App).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        for (from, to) in [(&a.object, &b.object), (&b.object, &a.object)] {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            let result = tx.execute(sql, &[&a.root, &new_link, from, to]).await;
            let error = result.err().ok_or("link across roots was accepted")?;
            assert_eq!(sqlstate(&error), Some(FOREIGN_KEY_VIOLATION));
            drop(tx);

            let tx = superuser_tx(&mut admin, ROOT_A).await?;
            let result = tx.execute(sql, &[&a.root, &new_link, from, to]).await;
            let error = result.err().ok_or("superuser linked across roots")?;
            assert_eq!(sqlstate(&error), Some(FOREIGN_KEY_VIOLATION));
        }
        db.drop().await
    })
}

#[test]
fn events_are_append_only() -> TestResult {
    run(async {
        let (db, a, _) = seeded().await?;
        let attempts = [
            "UPDATE aprumo.events SET kind = 'forged'",
            "DELETE FROM aprumo.events",
            "UPDATE aprumo.event_values SET value = 'forged'",
            "DELETE FROM aprumo.event_values",
            "UPDATE aprumo.event_commitments SET commitment = sha256(commitment)",
            "DELETE FROM aprumo.event_commitments",
            "UPDATE aprumo.erasures SET field = 'number'",
            "DELETE FROM aprumo.erasures",
        ];

        // The app role has no grant for any of them.
        let mut app = db.connect_as(Role::App).await?;
        for sql in attempts {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            let error = tx
                .execute(sql, &[])
                .await
                .err()
                .ok_or("app changed an event")?;
            assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE), "{sql}");
        }

        // Even a superuser is stopped by the trigger (TRUNCATE included).
        let mut admin = db.connect_as(Role::Admin).await?;
        for sql in [
            "UPDATE aprumo.events SET kind = 'forged'",
            "DELETE FROM aprumo.events",
            "TRUNCATE aprumo.events CASCADE",
            "UPDATE aprumo.event_values SET value = 'forged'",
            "TRUNCATE aprumo.event_values",
            "DELETE FROM aprumo.event_values",
            "UPDATE aprumo.event_commitments SET commitment = sha256(commitment)",
            "DELETE FROM aprumo.event_commitments",
            "TRUNCATE aprumo.event_commitments CASCADE",
            "UPDATE aprumo.erasures SET field = 'number'",
            "DELETE FROM aprumo.erasures",
            "TRUNCATE aprumo.erasures",
        ] {
            let tx = superuser_tx(&mut admin, ROOT_A).await?;
            let error = tx
                .execute(sql, &[])
                .await
                .err()
                .ok_or("superuser changed an event")?;
            assert!(
                matches!(Error::from(error), Error::AppendOnly { .. }),
                "{sql} was not stopped by the append-only trigger"
            );
        }

        // Only the shredder deletes redactable values, and only in its root.
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_B).await?;
        let deleted = tx
            .execute(
                "DELETE FROM aprumo.event_values WHERE root = $1::text::uuid",
                &[&a.root],
            )
            .await?;
        assert_eq!(deleted, 0, "shredder in B deleted values of A");
        tx.commit().await?;
        let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_A).await?;
        let error = tx
            .execute("UPDATE aprumo.event_values SET value = 'forged'", &[])
            .await
            .err()
            .ok_or("shredder updated a value")?;
        assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE));
        drop(tx);
        // It deletes a value only once its signed entry is on the list.
        let error = {
            let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_A).await?;
            tx.execute("DELETE FROM aprumo.event_values", &[])
                .await
                .err()
                .ok_or("shredder deleted a value without an erasure entry")?
        };
        assert!(matches!(Error::from(error), Error::ErasureNotListed));
        aprumo_postgres::chain::erase(&mut shredder, ROOT_A, 1, "number", &common::seed_signer())
            .await?;
        let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_A).await?;
        let left = tx
            .query_one("SELECT count(*) FROM aprumo.event_values", &[])
            .await?;
        assert_eq!(left.try_get::<_, i64>(0)?, 0);
        tx.rollback().await?;
        db.drop().await
    })
}

#[test]
fn changing_app_root_mid_transaction_is_refused_at_commit() -> TestResult {
    run(async {
        let (db, _, b) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        let new_id = uuid(0x997);
        for switched_to in [b.root.as_str(), ""] {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'Account')",
                &[&uuid(ROOT_A.raw()), &new_id],
            )
            .await?;
            tx.execute("SELECT set_config('app.root', $1, true)", &[&switched_to])
                .await?;
            let error = tx
                .commit()
                .await
                .err()
                .ok_or("commit after switching root succeeded")?;
            assert!(
                matches!(Error::from(error), Error::RootChanged),
                "switched to {switched_to:?}"
            );
        }

        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT count(*) FROM aprumo.objects WHERE id = $1::text::uuid",
                &[&new_id],
            )
            .await?;
        assert_eq!(
            row.try_get::<_, i64>(0)?,
            0,
            "nothing from the refused transactions was kept"
        );
        tx.rollback().await?;
        db.drop().await
    })
}

#[test]
fn app_root_does_not_outlive_its_transaction() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let row = tx
            .query_one("SELECT current_setting('app.root', true)", &[])
            .await?;
        assert_eq!(
            row.try_get::<_, Option<String>>(0)?,
            Some(uuid(ROOT_A.raw()))
        );
        tx.commit().await?;

        let row = app
            .query_one(
                "SELECT coalesce(current_setting('app.root', true), '')",
                &[],
            )
            .await?;
        assert_eq!(row.try_get::<_, String>(0)?, "");
        db.drop().await
    })
}

#[test]
fn transaction_longer_than_5s_is_aborted() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = db.connect_as(Role::App).await?;
        let row = app.query_one("SHOW transaction_timeout", &[]).await?;
        assert_eq!(row.try_get::<_, String>(0)?, "5s");

        let started = Instant::now();
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let error = tx
            .execute("SELECT pg_sleep(10)", &[])
            .await
            .err()
            .ok_or("a 10 s transaction was not aborted")?;
        assert!(
            sqlstate(&error) == Some(TRANSACTION_TIMEOUT) || error.is_closed(),
            "aborted for another reason: {:?}",
            sqlstate(&error)
        );
        assert!(started.elapsed() < Duration::from_secs(9));
        db.drop().await
    })
}

#[test]
fn transaction_idle_for_5s_is_aborted() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = db.connect_as(Role::App).await?;
        let row = app
            .query_one("SHOW idle_in_transaction_session_timeout", &[])
            .await?;
        assert_eq!(row.try_get::<_, String>(0)?, "5s");

        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        tokio::time::sleep(Duration::from_secs(6)).await;
        let result = tx.execute("SELECT 1", &[]).await;
        assert!(
            result.is_err(),
            "a transaction idle for 6 s was not aborted"
        );
        db.drop().await
    })
}

#[test]
fn immediate_constraints_cannot_mix_roots_in_one_transaction() -> TestResult {
    run(async {
        let (db, _, b) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        // Forces the deferred check to run at once, so it cannot see the switch.
        tx.batch_execute("SET CONSTRAINTS ALL IMMEDIATE").await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'Account')",
            &[&uuid(ROOT_A.raw()), &uuid(0x996)],
        )
        .await?;
        tx.execute("SELECT set_config('app.root', $1, true)", &[&b.root])
            .await?;
        let mixed = tx
            .execute(
                "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'Account')",
                &[&b.root, &uuid(0x995)],
            )
            .await;
        let error = match mixed {
            Err(error) => error,
            Ok(_) => tx
                .commit()
                .await
                .err()
                .ok_or("one transaction wrote to two roots")?,
        };
        assert!(matches!(Error::from(error), Error::RootChanged));
        db.drop().await
    })
}

#[test]
fn database_errors_never_carry_row_values() -> TestResult {
    run(async {
        let (db, a, _) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let error = tx
            .execute(
                "INSERT INTO aprumo.objects (root, id, type) VALUES ($1::text::uuid, $2::text::uuid, 'Account')",
                &[&a.root, &a.object],
            )
            .await
            .err()
            .ok_or("duplicate insert succeeded")?;
        let error = Error::from(error);
        assert!(matches!(&error, Error::Database { code, .. } if code == UNIQUE_VIOLATION));
        for rendered in [error.to_string(), format!("{error:?}")] {
            assert!(
                !rendered.contains(&a.object),
                "error leaks the key: {rendered}"
            );
            assert!(
                !rendered.contains(&a.root),
                "error leaks the root: {rendered}"
            );
        }
        db.drop().await
    })
}

#[test]
fn begin_root_refuses_a_session_that_weakens_the_guarantees() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;

        // Startup options override the role defaults.
        for options in [
            "-c transaction_timeout=0",
            "-c idle_in_transaction_session_timeout=0",
            "-c transaction_timeout=10s",
        ] {
            let mut app = db.connect_with_options(Role::App, options).await?;
            let refused = aprumo_postgres::begin_root(&mut app, ROOT_A).await;
            assert!(
                matches!(
                    refused,
                    Err(Error::UnsafeSession {
                        reason: UnsafeReason::NoTimeLimits
                    })
                ),
                "accepted {options}"
            );
        }

        // A per-database role setting would turn off every trigger and FK.
        let admin = db.connect_as(Role::Admin).await?;
        admin
            .batch_execute(&format!(
                "ALTER ROLE aprumo_app IN DATABASE {} SET session_replication_role = replica",
                db.name
            ))
            .await?;
        let mut app = db.connect_as(Role::App).await?;
        let refused = aprumo_postgres::begin_root(&mut app, ROOT_A).await;
        assert!(matches!(
            refused,
            Err(Error::UnsafeSession {
                reason: UnsafeReason::TriggersOff
            })
        ));
        db.drop().await
    })
}

#[test]
fn begin_root_refuses_roles_that_bypass_rls() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;

        // A database URL pointing at a superuser by mistake: RLS would not
        // apply at all, even with FORCE. The limits are on, so only the
        // role can be the reason.
        let mut admin = db.connect_as(Role::Admin).await?;
        admin
            .batch_execute(
                "SET transaction_timeout = '5s'; SET idle_in_transaction_session_timeout = '5s';",
            )
            .await?;
        let refused = matches!(
            aprumo_postgres::begin_root(&mut admin, ROOT_A).await,
            Err(Error::UnsafeSession {
                reason: UnsafeReason::BypassesRls
            })
        );
        assert!(refused, "superuser accepted");

        // Same for any role with BYPASSRLS, limits and all.
        let bypass = format!("{}_bypass", db.name);
        admin
            .batch_execute(&format!(
                "CREATE ROLE {bypass} LOGIN BYPASSRLS PASSWORD 'bypass_test';
                 ALTER ROLE {bypass} SET transaction_timeout = '5s';
                 ALTER ROLE {bypass} SET idle_in_transaction_session_timeout = '5s';
                 GRANT aprumo_app TO {bypass};"
            ))
            .await?;
        let mut client = db.connect_as_user(&bypass, "bypass_test").await?;
        let refused = matches!(
            aprumo_postgres::begin_root(&mut client, ROOT_A).await,
            Err(Error::UnsafeSession {
                reason: UnsafeReason::BypassesRls
            })
        );
        drop(client);
        admin
            .batch_execute(&format!(
                "REVOKE aprumo_app FROM {bypass}; DROP ROLE {bypass};"
            ))
            .await?;
        assert!(refused, "BYPASSRLS accepted");
        db.drop().await
    })
}

/// Logins `begin_root` refuses, each a way out of row-level security: the
/// app role's limits are set, so only the login itself can be the reason.
/// It changes cluster roles, so nextest runs it alone (`.config/nextest.toml`);
/// under plain `cargo test`, a parallel test's migration 0001 can revoke
/// `aprumo_owner` from these logins mid-test and fail it.
#[test]
fn begin_root_refuses_logins_that_can_escape_rls() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let name = |suffix: &str| format!("{}_{suffix}", db.name);
        let (direct, inherited, middle, session) = (
            name("direct"),
            name("inherited"),
            name("middle"),
            name("session"),
        );
        let (bypass_member, bypass_role) = (name("bypass_member"), name("bypass_role"));
        let (replication, files, plain) = (name("replication"), name("files"), name("plain"));
        let (super_member, super_role) = (name("super_member"), name("super_role"));
        let logins = [
            &direct,
            &inherited,
            &session,
            &bypass_member,
            &super_member,
            &replication,
            &files,
            &plain,
        ];
        let mut setup = String::new();
        for user in logins {
            setup.push_str(&format!(
                "CREATE ROLE {user} LOGIN PASSWORD 'escape_test';
                 ALTER ROLE {user} SET transaction_timeout = '5s';
                 ALTER ROLE {user} SET idle_in_transaction_session_timeout = '5s';
                 GRANT aprumo_app TO {user};"
            ));
        }
        setup.push_str(&format!(
            "GRANT aprumo_owner TO {direct};
             CREATE ROLE {middle} NOLOGIN;
             GRANT aprumo_owner TO {middle};
             GRANT {middle} TO {inherited};
             GRANT aprumo_owner TO {session} WITH INHERIT FALSE;
             CREATE ROLE {bypass_role} NOLOGIN BYPASSRLS;
             GRANT {bypass_role} TO {bypass_member};
             CREATE ROLE {super_role} NOLOGIN SUPERUSER NOBYPASSRLS;
             GRANT {super_role} TO {super_member};
             ALTER ROLE {replication} REPLICATION;
             GRANT pg_read_server_files TO {files};"
        ));
        admin.batch_execute(&setup).await?;

        let checked = escape_cases(&db, &session, &plain, &logins).await;

        let all: Vec<&String> = logins
            .into_iter()
            .chain([&middle, &bypass_role, &super_role])
            .collect();
        let mut cleanup = String::new();
        for role in &all {
            cleanup.push_str(&format!("DROP OWNED BY {role}; DROP ROLE {role};"));
        }
        admin.batch_execute(&cleanup).await?;

        for (who, answer) in checked? {
            let expected = if who == plain {
                None
            } else {
                Some(UnsafeReason::PrivilegedLogin)
            };
            assert_eq!(answer, expected, "{who}");
        }
        db.drop().await
    })
}

/// Each case's answer from `begin_root`: `None` when accepted, else why it
/// refused.
async fn escape_cases(
    db: &TestDb,
    session: &str,
    plain: &str,
    logins: &[&String],
) -> Result<Vec<(String, Option<UnsafeReason>)>, Box<dyn std::error::Error>> {
    let mut answers = Vec::new();
    for user in logins {
        let mut client = db.connect_as_user(user, "escape_test").await?;
        if *user == session {
            // Only the session's login is a member (no inheritance).
            client.batch_execute("SET ROLE aprumo_app;").await?;
        }
        answers.push((user.to_string(), refusal(&mut client).await?));
    }
    // A superuser login that switched to the app role, or to a plain login
    // (which changes `session_user`), with the limits on: the login is
    // still the superuser.
    for (label, switch) in [
        ("superuser as aprumo_app", "SET ROLE aprumo_app;".to_owned()),
        (
            "superuser as a plain login",
            format!("SET SESSION AUTHORIZATION {plain};"),
        ),
    ] {
        let mut client = db.connect_as(Role::Admin).await?;
        client
            .batch_execute(&format!(
                "SET transaction_timeout = '5s'; SET idle_in_transaction_session_timeout = '5s'; {switch}"
            ))
            .await?;
        answers.push((label.to_owned(), refusal(&mut client).await?));
    }
    Ok(answers)
}

/// Why `begin_root` refused this client (`None`: it opened the transaction).
async fn refusal(client: &mut Client) -> Result<Option<UnsafeReason>, Box<dyn std::error::Error>> {
    match aprumo_postgres::begin_root(client, ROOT_A).await {
        Ok(_) => Ok(None),
        Err(Error::UnsafeSession { reason }) => Ok(Some(reason)),
        Err(other) => Err(other.into()),
    }
}

/// Reads open their transaction with `begin_root_read_only`: it is
/// read-only, and any write in it fails with 25006 (a second line of
/// defense that must not vanish in a refactoring).
#[test]
fn the_read_transaction_is_read_only() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut client = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root_read_only(&mut client, ROOT_A).await?;
        let mode: String = tx
            .query_one("SELECT current_setting('transaction_read_only')", &[])
            .await?
            .try_get(0)?;
        assert_eq!(mode, "on");
        // One snapshot for the whole read.
        let level: String = tx
            .query_one("SELECT current_setting('transaction_isolation')", &[])
            .await?
            .try_get(0)?;
        assert_eq!(level, "repeatable read");
        let insert = tx
            .execute(
                "INSERT INTO aprumo.roots (id) VALUES ($1::text::uuid)",
                &[&common::uuid(ROOT_A.raw())],
            )
            .await;
        let code = insert.as_ref().err().and_then(sqlstate);
        assert_eq!(code, Some("25006"), "{insert:?}");
        drop(tx);
        db.drop().await
    })
}
