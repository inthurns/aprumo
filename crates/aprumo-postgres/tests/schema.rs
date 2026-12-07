//! Structural guarantees of the base schema (design B1), read from the
//! catalog of a freshly migrated database.

mod common;

use common::{ROOT_TABLES, Role, TestDb, TestResult, run};

#[test]
fn app_roles_cannot_bypass_rls_nor_own_tables() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let admin = db.connect_as(Role::Admin).await?;

        for role in ["aprumo_app", "aprumo_shredder"] {
            let row = admin
                .query_one(
                    "SELECT rolsuper, rolbypassrls, rolcanlogin,
                            pg_has_role(rolname, 'aprumo_owner', 'MEMBER')
                     FROM pg_roles WHERE rolname = $1",
                    &[&role],
                )
                .await?;
            assert!(!row.try_get::<_, bool>(0)?, "{role} is superuser");
            assert!(!row.try_get::<_, bool>(1)?, "{role} has BYPASSRLS");
            assert!(row.try_get::<_, bool>(2)?, "{role} cannot log in");
            assert!(
                !row.try_get::<_, bool>(3)?,
                "{role} is a member of aprumo_owner"
            );

            let owned = admin
                .query_one(
                    "SELECT count(*) FROM pg_class c JOIN pg_roles r ON r.oid = c.relowner
                     WHERE r.rolname = $1",
                    &[&role],
                )
                .await?;
            assert_eq!(owned.try_get::<_, i64>(0)?, 0, "{role} owns relations");

            let config = admin
                .query_one(
                    "SELECT coalesce(array_to_string(rolconfig, ','), '') FROM pg_roles WHERE rolname = $1",
                    &[&role],
                )
                .await?;
            let config: String = config.try_get(0)?;
            assert!(
                config.contains("transaction_timeout=5s"),
                "{role}: {config}"
            );
            assert!(
                config.contains("idle_in_transaction_session_timeout=5s"),
                "{role}: {config}"
            );
        }

        let owner = admin
            .query_one(
                "SELECT rolcanlogin, rolbypassrls FROM pg_roles WHERE rolname = 'aprumo_owner'",
                &[],
            )
            .await?;
        assert!(!owner.try_get::<_, bool>(0)?, "aprumo_owner can log in");
        assert!(!owner.try_get::<_, bool>(1)?, "aprumo_owner has BYPASSRLS");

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
