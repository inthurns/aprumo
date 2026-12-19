//! Structural guarantees of the base schema (design B1), read from the
//! catalog of a freshly migrated database.

mod common;

use common::{ROOT_TABLES, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

/// Asserts the base roles are exactly what the migration promises, whatever
/// state the cluster was in before.
async fn assert_roles_are_clean(admin: &Client) -> TestResult {
    for role in ["aprumo_app", "aprumo_shredder"] {
        let row = admin
            .query_one(
                "SELECT rolsuper, rolbypassrls, rolcanlogin,
                        coalesce(array_to_string(rolconfig, ','), '')
                 FROM pg_roles WHERE rolname = $1",
                &[&role],
            )
            .await?;
        assert!(!row.try_get::<_, bool>(0)?, "{role} is superuser");
        assert!(!row.try_get::<_, bool>(1)?, "{role} has BYPASSRLS");
        assert!(row.try_get::<_, bool>(2)?, "{role} cannot log in");
        assert_eq!(
            row.try_get::<_, String>(3)?,
            "transaction_timeout=5s,idle_in_transaction_session_timeout=5s",
            "{role} has other per-role settings"
        );

        let owned = admin
            .query_one(
                "SELECT count(*) FROM pg_class c JOIN pg_roles r ON r.oid = c.relowner
                 WHERE r.rolname = $1",
                &[&role],
            )
            .await?;
        assert_eq!(owned.try_get::<_, i64>(0)?, 0, "{role} owns relations");
    }

    let owner = admin
        .query_one(
            "SELECT rolcanlogin, rolbypassrls, rolsuper, rolconfig IS NULL
             FROM pg_roles WHERE rolname = 'aprumo_owner'",
            &[],
        )
        .await?;
    assert!(!owner.try_get::<_, bool>(0)?, "aprumo_owner can log in");
    assert!(!owner.try_get::<_, bool>(1)?, "aprumo_owner has BYPASSRLS");
    assert!(!owner.try_get::<_, bool>(2)?, "aprumo_owner is superuser");
    assert!(
        owner.try_get::<_, bool>(3)?,
        "aprumo_owner has per-role settings"
    );

    // No per-database settings for the base roles in this database either.
    let per_database = admin
        .query_one(
            "SELECT count(*) FROM pg_db_role_setting s
             JOIN pg_database d ON d.oid = s.setdatabase
             JOIN pg_roles r ON r.oid = s.setrole
             WHERE d.datname = current_database() AND r.rolname LIKE 'aprumo\\_%'",
            &[],
        )
        .await?;
    assert_eq!(
        per_database.try_get::<_, i64>(0)?,
        0,
        "base roles have per-database settings"
    );

    // The base roles belong to no role, and nobody belongs to aprumo_owner
    // (a member could disable row-level security on its tables).
    let memberships = admin
        .query(
            "SELECT m.rolname::text || ' in ' || g.rolname::text
             FROM pg_auth_members a
             JOIN pg_roles m ON m.oid = a.member
             JOIN pg_roles g ON g.oid = a.roleid
             WHERE m.rolname IN ('aprumo_owner', 'aprumo_app', 'aprumo_shredder')
                OR g.rolname = 'aprumo_owner'",
            &[],
        )
        .await?;
    let memberships: Vec<String> = memberships
        .iter()
        .map(|row| row.try_get(0))
        .collect::<Result<_, _>>()?;
    assert!(memberships.is_empty(), "memberships: {memberships:?}");
    Ok(())
}

#[test]
fn app_roles_cannot_bypass_rls_nor_own_tables() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        assert_roles_are_clean(&admin).await?;

        let not_owned = admin
            .query_one(
                "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = 'aprumo' AND c.relowner <> 'aprumo_owner'::regrole",
                &[],
            )
            .await?;
        assert_eq!(
            not_owned.try_get::<_, i64>(0)?,
            0,
            "relations not owned by aprumo_owner"
        );
        db.drop().await
    })
}

/// Runs alone (see `.config/nextest.toml`): it dirties the cluster-wide roles
/// that every other test uses, then checks the migration cleans them.
#[test]
fn migration_cleans_dirty_preexisting_roles() -> TestResult {
    run(async {
        let dirty = "
            DO $$ BEGIN CREATE ROLE aprumo_owner; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            DO $$ BEGIN CREATE ROLE aprumo_app; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            DO $$ BEGIN CREATE ROLE aprumo_shredder; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            DO $$ BEGIN CREATE ROLE aprumo_t_grantor; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            GRANT aprumo_owner TO aprumo_t_grantor WITH ADMIN OPTION;
            GRANT aprumo_owner TO aprumo_app GRANTED BY aprumo_t_grantor;
            GRANT aprumo_t_grantor TO aprumo_shredder;
            ALTER ROLE aprumo_app BYPASSRLS;
            ALTER ROLE aprumo_app SET session_replication_role = replica;
            ALTER ROLE aprumo_owner SET row_security = off;
            DO $$ BEGIN
                EXECUTE format('ALTER ROLE aprumo_app IN DATABASE %I SET session_replication_role = replica',
                               current_database());
            END $$;
        ";
        let db = TestDb::fresh_after(dirty).await?;
        let admin = db.connect_as(Role::Admin).await?;
        let checked = assert_roles_are_clean(&admin).await;
        admin
            .batch_execute("DROP ROLE IF EXISTS aprumo_t_grantor")
            .await?;
        checked?;
        db.drop().await
    })
}

/// Runs alone (see `.config/nextest.toml`): it dirties the cluster-wide
/// worker roles (isolation 3 of the final review): `aprumo_worker_3` with
/// `BYPASSRLS`, settings of its own and in this database, a membership in
/// `aprumo_owner`, a member of its own, and its grant of the worker group
/// with `SET TRUE`; migration 0012 puts each back.
#[test]
fn migration_cleans_dirty_worker_roles() -> TestResult {
    run(async {
        let dirty = "
            DO $$ BEGIN CREATE ROLE aprumo_worker; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            DO $$ BEGIN CREATE ROLE aprumo_worker_3; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            DO $$ BEGIN CREATE ROLE aprumo_owner; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            DO $$ BEGIN CREATE ROLE aprumo_t_rider; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
            ALTER ROLE aprumo_worker_3 BYPASSRLS;
            ALTER ROLE aprumo_worker_3 SET row_security = off;
            DO $$ BEGIN
                EXECUTE format('ALTER ROLE aprumo_worker_3 IN DATABASE %I SET session_replication_role = replica',
                               current_database());
            END $$;
            GRANT aprumo_owner TO aprumo_worker_3;
            GRANT aprumo_worker_3 TO aprumo_t_rider;
            GRANT aprumo_worker TO aprumo_worker_3 WITH SET TRUE;
        ";
        let db = TestDb::fresh_after(dirty).await?;
        let admin = db.connect_as(Role::Admin).await?;
        let checked = assert_worker_roles_are_clean(&admin).await;
        admin
            .batch_execute("DROP ROLE IF EXISTS aprumo_t_rider")
            .await?;
        checked?;
        db.drop().await
    })
}

/// The worker roles are exactly what migration 0012 promises.
async fn assert_worker_roles_are_clean(admin: &Client) -> TestResult {
    for n in 0..4 {
        let role = format!("aprumo_worker_{n}");
        let row = admin
            .query_one(
                "SELECT rolsuper, rolbypassrls, rolcanlogin, rolreplication,
                        coalesce(array_to_string(rolconfig, ','), '')
                 FROM pg_roles WHERE rolname = $1",
                &[&role],
            )
            .await?;
        assert!(!row.try_get::<_, bool>(0)?, "{role} is superuser");
        assert!(!row.try_get::<_, bool>(1)?, "{role} has BYPASSRLS");
        assert!(row.try_get::<_, bool>(2)?, "{role} cannot log in");
        assert!(!row.try_get::<_, bool>(3)?, "{role} has REPLICATION");
        assert_eq!(
            row.try_get::<_, String>(4)?,
            "transaction_timeout=5s,idle_in_transaction_session_timeout=5s",
            "{role} has other per-role settings"
        );
    }
    let group = admin
        .query_one(
            "SELECT rolcanlogin, rolbypassrls, rolconfig IS NULL FROM pg_roles
             WHERE rolname = 'aprumo_worker'",
            &[],
        )
        .await?;
    assert!(!group.try_get::<_, bool>(0)?, "aprumo_worker can log in");
    assert!(!group.try_get::<_, bool>(1)?, "aprumo_worker has BYPASSRLS");
    assert!(group.try_get::<_, bool>(2)?, "aprumo_worker has settings");
    let per_database = admin
        .query_one(
            "SELECT count(*) FROM pg_db_role_setting s
             JOIN pg_database d ON d.oid = s.setdatabase
             JOIN pg_roles r ON r.oid = s.setrole
             WHERE d.datname = current_database() AND r.rolname LIKE 'aprumo\\_worker%'",
            &[],
        )
        .await?;
    assert_eq!(
        per_database.try_get::<_, i64>(0)?,
        0,
        "per-database settings"
    );
    // Exactly the five grants of 0012, each INHERIT TRUE and SET FALSE.
    let rows = admin
        .query(
            "SELECT g.rolname::text || ' to ' || m.rolname::text
                    || ' inherit ' || a.inherit_option || ' set ' || a.set_option
                    || ' admin ' || a.admin_option
             FROM pg_auth_members a
             JOIN pg_roles m ON m.oid = a.member
             JOIN pg_roles g ON g.oid = a.roleid
             WHERE m.rolname IN ('aprumo_worker', 'aprumo_worker_0', 'aprumo_worker_1',
                                 'aprumo_worker_2', 'aprumo_worker_3')
                OR g.rolname IN ('aprumo_worker', 'aprumo_worker_0', 'aprumo_worker_1',
                                 'aprumo_worker_2', 'aprumo_worker_3')
             ORDER BY 1",
            &[],
        )
        .await?;
    let grants: Vec<String> = rows
        .iter()
        .map(|r| r.try_get(0))
        .collect::<Result<_, _>>()?;
    let mut expected =
        vec!["aprumo_app to aprumo_worker inherit true set false admin false".to_owned()];
    for n in 0..4 {
        expected.push(format!(
            "aprumo_worker to aprumo_worker_{n} inherit true set false admin false"
        ));
    }
    assert_eq!(grants, expected);
    Ok(())
}

#[test]
fn every_root_table_forces_rls() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let rows = admin
            .query(
                "SELECT c.relname, c.relrowsecurity, c.relforcerowsecurity
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = 'aprumo' AND c.relkind IN ('r', 'p') AND c.relname <> 'migrations'
                 ORDER BY 1",
                &[],
            )
            .await?;
        let mut tables = Vec::new();
        for row in rows {
            let name: String = row.try_get(0)?;
            assert!(row.try_get::<_, bool>(1)?, "{name} has RLS disabled");
            assert!(row.try_get::<_, bool>(2)?, "{name} does not force RLS");
            tables.push(name);
        }
        let mut expected: Vec<String> = ROOT_TABLES.iter().map(|t| t.to_string()).collect();
        expected.sort();
        assert_eq!(
            tables, expected,
            "every table besides migrations is a root table"
        );
        db.drop().await
    })
}

#[test]
fn every_unique_index_starts_with_the_root() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let rows = admin
            .query(
                "SELECT i.indexrelid::regclass::text, a.attname
                 FROM pg_index i
                 JOIN pg_class c ON c.oid = i.indrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = i.indkey[0]
                 WHERE n.nspname = 'aprumo' AND i.indisunique
                   AND c.relname NOT IN ('migrations', 'roots')",
                &[],
            )
            .await?;
        assert!(!rows.is_empty());
        for row in rows {
            let index: String = row.try_get(0)?;
            let first: String = row.try_get(1)?;
            assert_eq!(
                first, "root",
                "unique index {index} does not lead with root"
            );
        }
        db.drop().await
    })
}

#[test]
fn every_root_isolated_table_is_also_partitioned_for_the_worker() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let rows = admin
            .query(
                "SELECT tablename::text FROM pg_policies p
                 WHERE schemaname = 'aprumo' AND policyname = 'root_isolation'
                   AND NOT EXISTS (
                     SELECT 1 FROM pg_policies w
                     WHERE w.schemaname = 'aprumo' AND w.tablename = p.tablename
                       AND w.policyname = 'worker_partition' AND w.permissive = 'RESTRICTIVE')
                 ORDER BY 1",
                &[],
            )
            .await?;
        let missing: Vec<String> = rows
            .iter()
            .map(|r| r.try_get(0))
            .collect::<Result<_, _>>()?;
        assert!(missing.is_empty(), "no worker_partition: {missing:?}");
        let isolated: i64 = admin
            .query_one(
                "SELECT count(*) FROM pg_policies
                 WHERE schemaname = 'aprumo' AND policyname = 'root_isolation'",
                &[],
            )
            .await?
            .try_get(0)?;
        assert_eq!(isolated, i64::try_from(ROOT_TABLES.len())?);
        db.drop().await
    })
}

#[test]
fn policies_snapshot() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let rows = admin
            .query(
                "SELECT tablename::text, policyname::text, permissive, array_to_string(roles, ','),
                        cmd, coalesce(qual, ''), coalesce(with_check, '')
                 FROM pg_policies WHERE schemaname = 'aprumo' ORDER BY 1, 2",
                &[],
            )
            .await?;
        let mut rendered = String::new();
        for row in rows {
            let fields: Vec<String> = (0..7).map(|i| row.try_get(i)).collect::<Result<_, _>>()?;
            rendered.push_str(&format!(
                "{}.{} ({} to {} for {})\n  using:      {}\n  with check: {}\n",
                fields[0], fields[1], fields[2], fields[3], fields[4], fields[5], fields[6]
            ));
        }
        insta::assert_snapshot!(rendered);
        db.drop().await
    })
}

/// The migrations after 0.2.0 run in the migrations' one transaction: none
/// may scan a table a 0.2 base already holds under a lock that stops its
/// writes (B1: no long transaction; the named exception is 0009 alone).
/// So no index on such a table (`CREATE INDEX` reads every row, even for
/// a partial one), and no `CHECK` added to it that is validated on the
/// spot (`ADD COLUMN ... CHECK` reads every row too; `NOT VALID` does
/// not). The index of the inbox (`message_to`) is built after the
/// migrations, concurrently, and is valid (I4 of the final review).
#[test]
fn no_migration_after_0_2_scans_a_table_of_0_2() -> TestResult {
    let tables = "roots|objects|links|events|event_commitments|event_values|erasures|identities|idempotency|dimension_changes|aggregate_queries";
    let index = regex::Regex::new(&format!(
        r"(?is)\bcreate\s+(unique\s+)?index\b[^;]*?\bon\s+aprumo\.({tables})\b"
    ))?;
    let check = regex::Regex::new(&format!(
        r"(?is)\balter\s+table\s+aprumo\.({tables})\b[^;]*\bcheck\b[^;]*;"
    ))?;
    let after_0_2 = [
        (
            "0012",
            include_str!("../migrations/0012_outbox_workers.sql"),
        ),
        ("0013", include_str!("../migrations/0013_schedules.sql")),
        (
            "0014",
            include_str!("../migrations/0014_schedule_identity.sql"),
        ),
        ("0015", include_str!("../migrations/0015_provenance.sql")),
        ("0016", include_str!("../migrations/0016_messages.sql")),
        ("0017", include_str!("../migrations/0017_outbox_dead.sql")),
        ("0018", include_str!("../migrations/0018_confirmations.sql")),
    ];
    for (name, sql) in after_0_2 {
        // Comments say what they like.
        let code: String = sql
            .lines()
            .map(|line| line.split("--").next().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!index.is_match(&code), "{name} indexes a table of 0.2");
        for found in check.find_iter(&code) {
            let statement = found.as_str().to_lowercase();
            assert!(
                statement.contains("not valid"),
                "{name} checks a table of 0.2 on the spot: {statement}"
            );
        }
    }
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;
        let row = admin
            .query_opt(
                "SELECT i.indisvalid FROM pg_index i
                 JOIN pg_class c ON c.oid = i.indexrelid
                 JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = 'aprumo' AND c.relname = 'message_to'",
                &[],
            )
            .await?
            .ok_or("no index message_to")?;
        assert!(row.try_get::<_, bool>(0)?, "message_to is not valid");
        // The CHECKs of 0015, added NOT VALID, are validated after it.
        let rows = admin
            .query(
                "SELECT c.conname::text, c.convalidated FROM pg_constraint c
                 WHERE c.conname IN ('objects_attr_meta_check', 'links_provenance_check',
                                     'objects_version_check')
                 ORDER BY 1",
                &[],
            )
            .await?;
        let checks: Vec<(String, bool)> = rows
            .iter()
            .map(|r| Ok((r.try_get(0)?, r.try_get(1)?)))
            .collect::<Result<_, tokio_postgres::Error>>()?;
        assert_eq!(
            checks,
            [
                ("links_provenance_check".to_owned(), true),
                ("objects_attr_meta_check".to_owned(), true),
                ("objects_version_check".to_owned(), true),
            ]
        );
        db.drop().await
    })
}

/// The same for the tables of 0.3 (plan 0.4, C2a1): a migration of 0.4
/// on reaches them only through the catalog, and so never waits on a
/// table already full in production.
#[test]
fn no_migration_after_0_3_scans_a_table_of_0_3() -> TestResult {
    let tables = "outbox|work_index|schedules";
    let index = regex::Regex::new(&format!(
        r"(?is)\bcreate\s+(unique\s+)?index\b[^;]*?\bon\s+aprumo\.({tables})\b"
    ))?;
    let check = regex::Regex::new(&format!(
        r"(?is)\balter\s+table\s+aprumo\.({tables})\b[^;]*\bcheck\b[^;]*;"
    ))?;
    let after_0_3 = [("0018", include_str!("../migrations/0018_confirmations.sql"))];
    for (name, sql) in after_0_3 {
        let code: String = sql
            .lines()
            .map(|line| line.split("--").next().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!index.is_match(&code), "{name} indexes a table of 0.3");
        for found in check.find_iter(&code) {
            let statement = found.as_str().to_lowercase();
            assert!(
                statement.contains("not valid"),
                "{name} checks a table of 0.3 on the spot: {statement}"
            );
        }
    }
    Ok(())
}

/// A build of the inbox's index cut short leaves it invalid (as
/// `CREATE INDEX CONCURRENTLY` does when it fails): the next `migrate()`
/// drops it and builds it again (I4 of the final review of 0.3).
#[test]
fn migrate_builds_again_an_index_left_invalid() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        let valid = "SELECT i.indisvalid FROM pg_index i
                     WHERE i.indexrelid = 'aprumo.message_to'::regclass";
        admin
            .execute(
                "UPDATE pg_catalog.pg_index SET indisvalid = false
                 WHERE indexrelid = 'aprumo.message_to'::regclass",
                &[],
            )
            .await?;
        assert!(!admin.query_one(valid, &[]).await?.try_get::<_, bool>(0)?);
        aprumo_postgres::migrate(&mut admin).await?;
        assert!(
            admin.query_one(valid, &[]).await?.try_get::<_, bool>(0)?,
            "migrate left message_to invalid"
        );
        db.drop().await
    })
}

/// When the index cannot be built after the migrations, `migrate()` says
/// which, why, and that the migrations are already applied, so running it
/// again is the fix (DX I-2, round 1 of the review of PR #35). A table
/// squatting the index's name makes every build fail.
#[test]
fn migrate_names_the_index_it_could_not_build() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        admin
            .batch_execute(
                "DROP INDEX aprumo.message_to;
                 CREATE TABLE aprumo.message_to (x int);",
            )
            .await?;
        let failed = aprumo_postgres::migrate(&mut admin).await;
        let named = match &failed {
            Err(aprumo_postgres::Error::IndexNotBuilt { name, .. }) => *name == "message_to",
            _ => false,
        };
        assert!(named, "{failed:?}");
        let message = failed.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            message.contains("applied") && message.contains("migrate"),
            "{message}"
        );
        let version: i32 = admin
            .query_one("SELECT max(version) FROM aprumo.migrations", &[])
            .await?
            .try_get(0)?;
        assert_eq!(version, 18);
        db.drop().await
    })
}

/// A `CHECK` of 0015 that cannot be validated after the migrations (an
/// old row breaks it) is named, with the migrations said to be applied
/// (DX I-2, round 1 of the review of PR #35).
#[test]
fn migrate_names_the_check_it_could_not_validate() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        common::seed(&db, common::ROOT_A, 0x100).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        admin
            .batch_execute("ALTER TABLE aprumo.objects DROP CONSTRAINT objects_attr_meta_check")
            .await?;
        let mut app = db.connect_as(Role::App).await?;
        let tx = aprumo_postgres::begin_root(&mut app, common::ROOT_A).await?;
        tx.execute(
            "UPDATE aprumo.objects SET attr_meta = '[]' WHERE root = $1::text::uuid",
            &[&common::uuid(common::ROOT_A.raw())],
        )
        .await?;
        tx.commit().await?;
        admin
            .batch_execute(
                "ALTER TABLE aprumo.objects ADD CONSTRAINT objects_attr_meta_check
                 CHECK (attr_meta IS NULL OR jsonb_typeof(attr_meta) = 'object') NOT VALID",
            )
            .await?;
        let failed = aprumo_postgres::migrate(&mut admin).await;
        let named = match &failed {
            Err(aprumo_postgres::Error::CheckNotValidated { name, .. }) => {
                *name == "objects_attr_meta_check"
            }
            _ => false,
        };
        assert!(named, "{failed:?}");
        let message = failed.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(message.contains("applied"), "{message}");
        db.drop().await
    })
}
