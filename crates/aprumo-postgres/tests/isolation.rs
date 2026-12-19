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
                        reason: UnsafeReason::NoTimeLimits { limit_ms: 5_000 }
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

/// Logins `begin_root` refuses, each a way out of row-level security, and
/// the culprit the error names. The limits are set, so only the login can
/// be the reason. It changes cluster roles, so nextest runs it alone
/// (`.config/nextest.toml`); under plain `cargo test`, a parallel test's
/// migration 0001 can revoke `aprumo_owner` from these logins mid-test.
#[test]
fn begin_root_refuses_logins_that_can_escape_rls() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        // The list is written here, not read from the constant: dropping
        // or adding a name must break this test.
        let escaping = [
            "aprumo_owner",
            "pg_read_server_files",
            "pg_write_server_files",
            "pg_execute_server_program",
        ];
        assert_eq!(aprumo_postgres::ESCAPING_ROLES, escaping.as_slice());
        let n = |suffix: &str| format!("{}_{suffix}", db.name);
        let helper = n("helper");
        // (login, its base role, extra setup, the culprit the error names;
        // `None`: accepted).
        let mut cases: Vec<(String, &str, String, Option<String>)> = Vec::new();
        for (index, role) in escaping.iter().enumerate() {
            let login = n(&format!("named{index}"));
            let setup = format!("GRANT {role} TO {login};");
            cases.push((login, "aprumo_app", setup, Some(format!("role {role}"))));
        }
        let inherited = n("inherited");
        cases.push((
            inherited.clone(),
            "aprumo_app",
            format!("GRANT aprumo_owner TO {helper}; GRANT {helper} TO {inherited};"),
            Some("role aprumo_owner".to_owned()),
        ));
        let session = n("session");
        cases.push((
            session.clone(),
            "aprumo_app",
            format!("GRANT aprumo_owner TO {session} WITH INHERIT FALSE;"),
            Some("role aprumo_owner".to_owned()),
        ));
        for (suffix, attribute) in [("bypass", "BYPASSRLS"), ("super", "SUPERUSER NOBYPASSRLS")] {
            let login = n(suffix);
            let role = n(&format!("{suffix}_role"));
            cases.push((
                login.clone(),
                "aprumo_app",
                format!("CREATE ROLE {role} NOLOGIN {attribute}; GRANT {role} TO {login};"),
                Some(format!("role {role}")),
            ));
        }
        let replication = n("replication");
        cases.push((
            replication.clone(),
            "aprumo_app",
            format!("ALTER ROLE {replication} REPLICATION;"),
            Some(format!("role {replication}")),
        ));
        // Table privileges the app role lacks, through an ordinary role:
        // TRUNCATE skips RLS, TRIGGER runs code in other roots' writes,
        // REFERENCES tells whether an id exists in another root.
        for privilege in ["TRUNCATE", "TRIGGER", "REFERENCES"] {
            let login = n(&privilege.to_lowercase());
            let role = n(&format!("{}_role", privilege.to_lowercase()));
            cases.push((
                login.clone(),
                "aprumo_app",
                format!(
                    "CREATE ROLE {role} NOLOGIN; GRANT {privilege} ON aprumo.objects TO {role};
                     GRANT {role} TO {login};"
                ),
                Some(format!("{privilege} on aprumo.objects")),
            ));
        }
        // The same through a role granted WITH INHERIT FALSE: the login holds
        // nothing itself, but SET ROLE reaches it.
        let quiet = n("quiet");
        let quiet_role = n("quiet_role");
        cases.push((
            quiet.clone(),
            "aprumo_app",
            format!(
                "CREATE ROLE {quiet_role} NOLOGIN; GRANT USAGE, CREATE ON SCHEMA aprumo TO {quiet_role};
                 GRANT TRUNCATE ON aprumo.objects TO {quiet_role};
                 GRANT {quiet_role} TO {quiet} WITH INHERIT FALSE;"
            ),
            Some("TRUNCATE on aprumo.objects".to_owned()),
        ));
        let quiet_creator = n("quiet_creator");
        cases.push((
            quiet_creator.clone(),
            "aprumo_app",
            format!("GRANT {quiet_role} TO {quiet_creator} WITH INHERIT FALSE;"),
            Some("CREATE on schema aprumo".to_owned()),
        ));
        // REFERENCES on columns only: still a foreign key into other roots.
        let columns = n("columns");
        cases.push((
            columns.clone(),
            "aprumo_app",
            format!("GRANT REFERENCES (root, id) ON aprumo.objects TO {columns};"),
            Some("REFERENCES on column aprumo.objects.id".to_owned()),
        ));
        // A sequence: its value counts roots across the whole base.
        let sequence: String = admin
            .query_one(
                "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = 'aprumo' AND c.relkind = 'S' ORDER BY 1 LIMIT 1",
                &[],
            )
            .await?
            .try_get(0)?;
        let counter = n("counter");
        cases.push((
            counter.clone(),
            "aprumo_app",
            format!("GRANT SELECT ON SEQUENCE aprumo.{sequence} TO {counter};"),
            Some(format!("SELECT on aprumo.{sequence}")),
        ));
        let creator = n("creator");
        cases.push((
            creator.clone(),
            "aprumo_app",
            format!("GRANT CREATE ON SCHEMA aprumo TO {creator};"),
            Some("CREATE on schema aprumo".to_owned()),
        ));
        let both = n("both");
        cases.push((
            both.clone(),
            "aprumo_app",
            format!("GRANT aprumo_shredder TO {both};"),
            Some("member of aprumo_app and aprumo_shredder".to_owned()),
        ));
        // A login of no base role: refused, and told so.
        cases.push((
            n("outsider"),
            "",
            String::new(),
            Some("not a member of aprumo_app or aprumo_shredder".to_owned()),
        ));
        // Controls: a login of each base role, with nothing else, opens.
        cases.push((n("plain"), "aprumo_app", String::new(), None));
        cases.push((n("plain_shredder"), "aprumo_shredder", String::new(), None));

        let mut setup = format!("CREATE ROLE {helper} NOLOGIN;");
        for (login, base, extra, _) in &cases {
            let grant_base = if base.is_empty() {
                String::new()
            } else {
                format!("GRANT {base} TO {login};")
            };
            setup.push_str(&format!(
                "CREATE ROLE {login} LOGIN PASSWORD 'escape_test';
                 ALTER ROLE {login} SET transaction_timeout = '5s';
                 ALTER ROLE {login} SET idle_in_transaction_session_timeout = '5s';
                 {grant_base} {extra}"
            ));
        }
        // One transaction: a failure leaves no role behind.
        let made = admin
            .batch_execute(&format!("BEGIN; {setup} COMMIT;"))
            .await;

        let checked = match made {
            Ok(()) => escape_cases(&db, &session, &n("plain"), &cases).await,
            Err(error) => Err(error.into()),
        };
        // Grants on the base itself, past the migrations' map: to PUBLIC, or
        // to the app role. The app's own login is refused, naming them.
        let checked = match checked {
            Ok(mut answers) => base_grant_cases(&db, &admin).await.map(|more| {
                answers.extend(more);
                answers
            }),
            Err(error) => Err(error),
        };

        let mut cleanup = String::new();
        let created = admin
            .query(
                "SELECT rolname FROM pg_roles WHERE starts_with(rolname, $1)",
                &[&format!("{}_", db.name)],
            )
            .await?;
        for row in &created {
            let role: String = row.try_get(0)?;
            cleanup.push_str(&format!("DROP OWNED BY {role}; DROP ROLE {role};"));
        }
        admin.batch_execute(&cleanup).await?;

        for (who, expected, answer) in checked? {
            let named = match (&expected, &answer) {
                (None, None) => true,
                (Some(culprit), Some(UnsafeReason::PrivilegedLogin { via, .. })) => {
                    via.contains(culprit)
                }
                _ => false,
            };
            assert!(named, "{who}: expected {expected:?}, got {answer:?}");
        }
        db.drop().await
    })
}

/// Each case's answer from `begin_root`, with the culprit it should name.
async fn escape_cases(
    db: &TestDb,
    session: &str,
    plain: &str,
    cases: &[(String, &str, String, Option<String>)],
) -> Result<Vec<(String, Option<String>, Option<UnsafeReason>)>, Box<dyn std::error::Error>> {
    let mut answers = Vec::new();
    for (login, _, _, culprit) in cases {
        let mut client = db.connect_as_user(login, "escape_test").await?;
        if login == session {
            // Only the login is a member (no inheritance).
            client.batch_execute("SET ROLE aprumo_app;").await?;
        }
        answers.push((login.clone(), culprit.clone(), refusal(&mut client).await?));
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
        let login: String = client
            .query_one(
                "SELECT usename::text FROM pg_stat_activity WHERE pid = pg_backend_pid()",
                &[],
            )
            .await?
            .try_get(0)?;
        let answer = refusal(&mut client).await?;
        // A superuser reaches every grant: the list is cut, and says so.
        if let Some(UnsafeReason::PrivilegedLogin { via, .. }) = &answer {
            let last = via.last().map(String::as_str).unwrap_or_default();
            if !last.starts_with("and ")
                || i64::try_from(via.len())? != aprumo_postgres::MAX_REPORTED_CULPRITS + 1
            {
                return Err(format!("{label}: the cut list does not say so: {via:?}").into());
            }
        }
        answers.push((label.to_owned(), Some(format!("role {login}")), answer));
    }
    Ok(answers)
}

/// The app's own login after a grant beyond the migrations' map, each grant
/// taken back before the next.
async fn base_grant_cases(
    db: &TestDb,
    admin: &Client,
) -> Result<Vec<(String, Option<String>, Option<UnsafeReason>)>, Box<dyn std::error::Error>> {
    let mut answers = Vec::new();
    for (grant, revoke, culprit) in [
        (
            "GRANT TRUNCATE ON aprumo.objects TO PUBLIC",
            "REVOKE TRUNCATE ON aprumo.objects FROM PUBLIC",
            "TRUNCATE on aprumo.objects",
        ),
        (
            "GRANT TRIGGER ON aprumo.objects TO aprumo_app",
            "REVOKE TRIGGER ON aprumo.objects FROM aprumo_app",
            "TRIGGER on aprumo.objects",
        ),
    ] {
        admin.batch_execute(grant).await?;
        let mut app = db.connect_as(Role::App).await?;
        let answer = refusal(&mut app).await;
        admin.batch_execute(revoke).await?;
        answers.push((grant.to_owned(), Some(culprit.to_owned()), answer?));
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

mod notes {
    use aprumo::{catalog, define_read_model, define_role, define_type};

    define_type! { Note {
        attrs: { text: Text },
        permissions: { read: reading },
    }}
    define_read_model! { notes on Note, scope: read, order: id_asc, callers: [Person], agents: never, group: noting,
    fields: [text], filters: [], max_page: 3, max_scan: 6 }
    define_role! { owner: [reading, noting, admin] }

    catalog! {
        types: [Note],
        links: [],
        operations: [],
        roles: [owner],
        read_models: [notes],
        role_admin: admin,
    }
}

/// Policies stored before a rule refused them (here `resource in`, which
/// never held under the entity) deny everything in the root, and say why:
/// never a silent 403 the operator cannot trace.
#[test]
fn stored_policies_a_new_rule_refuses_deny_and_say_so() -> TestResult {
    use aprumo::principal::{Actor, Principal, PrincipalKind};
    use aprumo_postgres::executor::{Caller, ExecError, Executor, ListFrom};
    use aprumo_postgres::roles::Identity;
    run(async {
        let db = TestDb::fresh().await?;
        let executor = Executor::new(notes::DECLARATIONS, notes::catalog())?;
        let mut app = db.connect_as(Role::App).await?;
        let ana = Principal {
            kind: PrincipalKind::Person,
            id: 0x700,
        };
        executor
            .create_root(
                &mut app,
                ROOT_A,
                "",
                ana,
                "owner",
                Identity {
                    iss: "https://idp.example",
                    sub: "ana",
                },
            )
            .await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        let tx = superuser_tx(&mut admin, ROOT_A).await?;
        tx.execute(
            r#"UPDATE aprumo.roots SET policies = 'forbid(principal, action == Aprumo::Action::"note.read", resource in Aprumo::Note::"x");'
               WHERE id = $1::text::uuid"#,
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        tx.commit().await?;
        let caller = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: ana,
                on_behalf_of: None,
            },
            step_up_at: None,
        };
        let listed = executor
            .list(&mut app, ROOT_A, caller, "notes", &[], ListFrom::Start)
            .await;
        assert!(
            matches!(
                &listed,
                Err(ExecError::StoredPolicies { root, error: aprumo::authz::PolicyError::ResourceIn { policy: 0 } })
                    if *root == ROOT_A.raw()
            ),
            "{listed:?}"
        );
        db.drop().await
    })
}

// ---------------------------------------------------------------------
// Final review of 0.3 (isolation 3): the worker's tables and logins.
// ---------------------------------------------------------------------

/// Root B's rows of the worker's tables (`outbox`, `work_index`,
/// `schedules`), planted by a superuser bound to B: the app bound to A
/// inserts none for B, and updates or deletes none of B's.
#[test]
fn root_a_cannot_write_root_bs_worker_tables() -> TestResult {
    run(async {
        let (db, _, b) = seeded().await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        let tx = superuser_tx(&mut admin, ROOT_B).await?;
        tx.batch_execute(&format!(
            "INSERT INTO aprumo.outbox (root, id, tick_at, kind, handler, state, due_at, depth)
             VALUES ('{root}', '{row}', now(), 'Tick', 'h', 'pending', now(), 1);
             INSERT INTO aprumo.work_index (root, pending) VALUES ('{root}', 1)
             ON CONFLICT (root) DO UPDATE SET pending = 1;
             INSERT INTO aprumo.schedules (root, handler, next_at, spec)
             VALUES ('{root}', 'h', now(), '');",
            root = b.root,
            row = uuid(0x777),
        ))
        .await?;
        tx.commit().await?;

        let mut app = db.connect_as(Role::App).await?;
        let inserts = [
            "INSERT INTO aprumo.outbox (root, id, tick_at, kind, handler, state, due_at, depth)
             VALUES ($1::text::uuid, gen_random_uuid(), now(), 'Tick', 'x', 'pending', now(), 1)",
            "INSERT INTO aprumo.work_index (root, pending) VALUES ($1::text::uuid, 0)
             ON CONFLICT (root) DO UPDATE SET pending = 99",
            "INSERT INTO aprumo.schedules (root, handler, next_at, spec)
             VALUES ($1::text::uuid, 'x', now(), '')",
        ];
        for sql in inserts {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            let error = tx
                .execute(sql, &[&b.root])
                .await
                .err()
                .ok_or("a write into another root succeeded")?;
            assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE), "{sql}");
        }
        let changes = [
            "UPDATE aprumo.outbox SET state = 'done', finished_at = now() WHERE root = $1::text::uuid",
            "UPDATE aprumo.work_index SET pending = 0 WHERE root = $1::text::uuid",
            "UPDATE aprumo.schedules SET next_at = 'infinity' WHERE root = $1::text::uuid",
            "DELETE FROM aprumo.outbox WHERE root = $1::text::uuid",
            "DELETE FROM aprumo.work_index WHERE root = $1::text::uuid",
            "DELETE FROM aprumo.schedules WHERE root = $1::text::uuid",
        ];
        for sql in changes {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            // No row of B is seen (0), or the app may not do it at all.
            match tx.execute(sql, &[&b.root]).await {
                Ok(n) => assert_eq!(n, 0, "{sql}"),
                Err(error) => assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE), "{sql}"),
            }
            tx.commit().await?;
        }
        // B's rows are as planted.
        let tx = superuser_tx(&mut admin, ROOT_B).await?;
        // A superuser sees every root: B's rows by name.
        let row = tx
            .query_one(
                "SELECT (SELECT count(*) FROM aprumo.outbox
                         WHERE root = $1::text::uuid AND state = 'pending' AND handler = 'h'),
                        (SELECT pending FROM aprumo.work_index WHERE root = $1::text::uuid),
                        (SELECT count(*) FROM aprumo.schedules
                         WHERE root = $1::text::uuid AND handler = 'h' AND next_at <> 'infinity')",
                &[&b.root],
            )
            .await?;
        assert_eq!(row.try_get::<_, i64>(0)?, 1);
        assert_eq!(row.try_get::<_, i64>(1)?, 1);
        assert_eq!(row.try_get::<_, i64>(2)?, 1);
        tx.rollback().await?;
        db.drop().await
    })
}

/// A worker login never becomes the app (whose rows no partition policy
/// limits), the worker group, or another partition's worker: each grant
/// is `SET FALSE` (migration 0012).
#[test]
fn a_worker_login_cannot_set_role() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let worker = db.connect_as(Role::Worker(3)).await?;
        for role in [
            "aprumo_app",
            "aprumo_worker",
            "aprumo_worker_0",
            "aprumo_owner",
        ] {
            let error = worker
                .batch_execute(&format!("SET ROLE {role}"))
                .await
                .err()
                .ok_or(format!("the worker became {role}"))?;
            assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE), "{role}");
        }
        db.drop().await
    })
}

/// A login of the worker group that can become the app, the group or
/// another partition's worker (`SET TRUE`), or whose current role is not
/// itself, gets around the partition policy: `begin_root` refuses it,
/// naming how (isolation 2 of the final review). A worker login with
/// nothing else opens. Runs alone (`.config/nextest.toml`): it makes
/// cluster roles.
#[test]
fn begin_root_refuses_a_worker_login_that_can_change_role() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let n = |suffix: &str| format!("{}_{suffix}", db.name);
        let worker_grant = "GRANT aprumo_worker TO {login} WITH INHERIT TRUE, SET FALSE;";
        // (login, extra setup, a statement after connecting, the culprit).
        let cases: Vec<(String, String, &str, Option<String>)> = vec![
            (
                n("wk_app"),
                "GRANT aprumo_app TO {login} WITH INHERIT FALSE, SET TRUE;".to_owned(),
                "",
                Some("can switch to aprumo_app".to_owned()),
            ),
            (
                n("wk_group"),
                "GRANT aprumo_worker TO {login} WITH SET TRUE;".to_owned(),
                "",
                Some("can switch to aprumo_worker".to_owned()),
            ),
            (
                n("wk_other"),
                "GRANT aprumo_worker_0 TO {login} WITH INHERIT FALSE, SET TRUE;".to_owned(),
                "",
                Some("can switch to aprumo_worker_0".to_owned()),
            ),
            (
                n("wk_switched"),
                "GRANT aprumo_worker TO {login} WITH SET TRUE;".to_owned(),
                "SET ROLE aprumo_worker;",
                Some("current role aprumo_worker is not the login".to_owned()),
            ),
            (n("wk_plain"), String::new(), "", None),
        ];
        let mut setup = String::new();
        for (login, extra, _, _) in &cases {
            setup.push_str(&format!(
                "CREATE ROLE {login} LOGIN PASSWORD 'escape_test';
                 ALTER ROLE {login} SET transaction_timeout = '5s';
                 ALTER ROLE {login} SET idle_in_transaction_session_timeout = '5s';
                 {} {}",
                worker_grant.replace("{login}", login),
                extra.replace("{login}", login),
            ));
        }
        let made = admin
            .batch_execute(&format!("BEGIN; {setup} COMMIT;"))
            .await;
        let mut answers = Vec::new();
        let mut failed: Option<Box<dyn std::error::Error>> = made.err().map(Into::into);
        if failed.is_none() {
            for (login, _, after, culprit) in &cases {
                let answer = async {
                    let mut client = db.connect_as_user(login, "escape_test").await?;
                    if !after.is_empty() {
                        client.batch_execute(after).await?;
                    }
                    refusal(&mut client).await
                }
                .await;
                match answer {
                    Ok(answer) => answers.push((login.clone(), culprit.clone(), answer)),
                    Err(error) => {
                        failed = Some(error);
                        break;
                    }
                }
            }
        }
        let mut cleanup = String::new();
        for (login, _, _, _) in &cases {
            cleanup.push_str(&format!(
                "DROP OWNED BY {login}; DROP ROLE IF EXISTS {login};"
            ));
        }
        admin.batch_execute(&cleanup).await?;
        if let Some(error) = failed {
            return Err(error);
        }
        for (who, expected, answer) in answers {
            let named = match (&expected, &answer) {
                (None, None) => true,
                (Some(culprit), Some(UnsafeReason::PrivilegedLogin { via, .. })) => {
                    via.contains(culprit)
                }
                _ => false,
            };
            assert!(named, "{who}: expected {expected:?}, got {answer:?}");
        }
        db.drop().await
    })
}

/// The confirmation tables of 0018 (plan 0.4, C2a1) hold the same wall:
/// from root A nothing of root B is written, closed, counted or deleted.
/// On `confirmations` and `confirmation_views` the trigger is the first
/// wall (AP012 before the RLS); the WITH CHECK of the RLS is the second,
/// proven by the policies snapshot, by the reads that return 0 and by the
/// UPDATEs that touch 0 rows.
#[test]
fn root_a_cannot_write_root_b_confirmations() -> TestResult {
    run(async {
        let (db, _, b) = seeded().await?;
        let mut app = db.connect_as(Role::App).await?;
        let new_id = uuid(0x998);
        let confirmation = "INSERT INTO aprumo.confirmations
               (root, id, kind, op, input, op_hash, target_versions, read_versions, effects,
                agent, behalf_kind, behalf, delegation, state, created_at, expires_at)
             VALUES ($1::text::uuid, $2::text::uuid, 'sync', 'account.freeze', '{}',
                     sha256('x'), '{}', '{}', '{\"v\": 1}', $3::text::uuid, 'person',
                     $4::text::uuid, $2::text::uuid, 'pending', now(), now() + interval '24 hours')";
        let view = "INSERT INTO aprumo.confirmation_views
               (root, confirmation, person, display_hash, shown_at, last_shown_at)
             VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, sha256('y'), now(), now())";
        let step_up = "INSERT INTO aprumo.confirmation_step_ups (root, person)
             VALUES ($1::text::uuid, $2::text::uuid)";
        let count = "INSERT INTO aprumo.confirmation_counts (root, behalf, window_start, proposals)
             VALUES ($1::text::uuid, $2::text::uuid,
                     date_trunc('hour', statement_timestamp(), 'UTC'), 1)";
        // The BEFORE triggers of confirmations and views run before the
        // WITH CHECK: they look for B's principals under A's RLS, find none
        // and refuse first (AP012); the other two meet the WITH CHECK.
        let attempts: [(&str, Vec<&(dyn tokio_postgres::types::ToSql + Sync)>, &str); 4] = [
            (
                confirmation,
                vec![&b.root, &new_id, &b.agent, &b.person],
                "AP012",
            ),
            (view, vec![&b.root, &b.confirmation, &b.person], "AP012"),
            (step_up, vec![&b.root, &b.agent], INSUFFICIENT_PRIVILEGE),
            (count, vec![&b.root, &b.agent], INSUFFICIENT_PRIVILEGE),
        ];
        for (sql, params, expected) in attempts {
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            let result = tx.execute(sql, &params).await;
            let error = result.err().ok_or("insert into another root succeeded")?;
            assert_eq!(sqlstate(&error), Some(expected), "{sql}");
        }
        // Closing or counting B's rows from A touches nothing.
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let updates = [
            "UPDATE aprumo.confirmations SET state = 'cancelled', reason = 'stolen'
             WHERE root = $1::text::uuid",
            "UPDATE aprumo.confirmation_views SET last_shown_at = now() WHERE root = $1::text::uuid",
            "UPDATE aprumo.confirmation_step_ups SET last_step_up = 1 WHERE root = $1::text::uuid",
            "UPDATE aprumo.confirmation_counts SET proposals = proposals + 1
             WHERE root = $1::text::uuid",
        ];
        for sql in updates {
            assert_eq!(tx.execute(sql, &[&b.root]).await?, 0, "{sql}");
        }
        tx.commit().await?;
        // The shredder bound to A deletes nothing of B.
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_A).await?;
        for table in ["confirmations", "confirmation_counts"] {
            let deleted = tx
                .execute(
                    &format!("DELETE FROM aprumo.{table} WHERE root = $1::text::uuid"),
                    &[&b.root],
                )
                .await?;
            assert_eq!(deleted, 0, "{table}");
        }
        tx.commit().await?;
        // B's rows are as they were.
        let mut b_view = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut b_view, ROOT_B).await?;
        let row = tx
            .query_one(
                "SELECT (SELECT count(*) FROM aprumo.confirmations WHERE state = 'pending'),
                        (SELECT count(*) FROM aprumo.confirmation_views),
                        (SELECT count(*) FROM aprumo.confirmation_step_ups
                         WHERE last_step_up IS NULL),
                        (SELECT sum(proposals) FROM aprumo.confirmation_counts)",
                &[],
            )
            .await?;
        assert_eq!(row.try_get::<_, i64>(0)?, 1);
        assert_eq!(row.try_get::<_, i64>(1)?, 1);
        assert_eq!(row.try_get::<_, i64>(2)?, 1);
        assert_eq!(row.try_get::<_, i64>(3)?, 1);
        tx.rollback().await?;
        db.drop().await
    })
}
