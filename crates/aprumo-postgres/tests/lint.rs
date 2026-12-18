//! Lint (design B1): no code or migration may change `app.root` or the other
//! protected settings outside the one sanctioned place, nor run SQL with
//! someone else's privileges.
//!
//! Scans every `.rs` and `.sql` file in the workspace. Matching is
//! case-insensitive over the whole file, so statements split across lines are
//! caught too. The lint only sees literal SQL: a setting name assembled at
//! run time (`format!`, constants) escapes it.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

const SCANNED_EXTENSIONS: [&str; 2] = ["rs", "sql"];
const SKIPPED_DIRS: [&str; 3] = ["target", ".git", "snapshots"];

/// Files that write forbidden SQL on purpose: this lint and the attack tests.
const EXEMPT_FILES: [&str; 4] = [
    "crates/aprumo-postgres/tests/lint.rs",
    "crates/aprumo-postgres/tests/chain.rs",
    "crates/aprumo-postgres/tests/isolation.rs",
    "crates/aprumo-postgres/tests/schema.rs",
];

/// Settings no code may change. Any spelling of `app.root` and
/// `aprumo.tx_root` counts (`app . root`, `"app"."root"`, `"app.root"`).
const PROTECTED: &str = r#"(?:"?app"?{O}\.{O}"?root"?|"?aprumo"?{O}\.{O}"?tx_root"?|transaction_timeout|idle_in_transaction_session_timeout|statement_timeout|session_replication_role|row_security)"#;

/// Separator between SQL tokens: whitespace or comments. `{S}` is one or
/// more, `{O}` zero or more.
const SEPARATOR: &str = r"(?:\s|/\*.*?\*/|--[^\n]*)";

const MIGRATION: &str = "crates/aprumo-postgres/migrations/0001_root_isolation.sql";
const MIGRATION_9: &str = "crates/aprumo-postgres/migrations/0009_object_path.sql";
const LIB: &str = "crates/aprumo-postgres/src/lib.rs";
const AGGREGATES_TEST: &str = "crates/aprumo-postgres/tests/aggregates.rs";
const SCHEDULE_TEST: &str = "crates/aprumo-postgres/tests/schedule.rs";
const MIGRATION_12: &str = "crates/aprumo-postgres/migrations/0012_outbox_workers.sql";

/// The only statements allowed to touch protected settings: each one in one
/// file, exactly that many times. They are removed from that file's text
/// before the rules run.
const SANCTIONED: [(&str, &str, usize); 11] = [
    // The 0009 backfill writes `path` with the root checks off, in the
    // migration's one transaction (a failure rolls the switch back too);
    // nowhere else turns a trigger off.
    (
        MIGRATION_9,
        r"alter table aprumo\.objects disable trigger (one_root_per_transaction|root_unchanged);",
        2,
    ),
    // D-0024 (owner's named exception): the aggregate tests date recorded
    // changes back, as the superuser with app.root for one transaction, to
    // test the bound of the grace. Only there, only once; CODEOWNERS covers
    // the file.
    (AGGREGATES_TEST, r"set_config\('app\.root', \$1, true\)", 1),
    // R2 (plan 0.3: "age `due_at` and `next_at` by the database owner",
    // R27): the same form, once, in the schedule tests; CODEOWNERS covers
    // the file.
    (SCHEDULE_TEST, r"set_config\('app\.root', \$1, true\)", 1),
    // begin_root: app.root for one transaction.
    (LIB, r"set_config\('app\.root', \$1, true\)", 1),
    // one_root_per_transaction: first root written by the transaction.
    (
        MIGRATION,
        r"set_config\('aprumo\.tx_root', written::text, true\)",
        1,
    ),
    // Base roles start clean, then get the 5 s limits.
    (
        MIGRATION,
        r"alter role aprumo_(owner|app|shredder) reset all;",
        3,
    ),
    (
        MIGRATION,
        r"format\('alter role aprumo_(owner|app|shredder) in database %I reset all', current_database\(\)\)",
        3,
    ),
    (
        MIGRATION,
        r"alter role aprumo_(app|shredder) set (transaction_timeout|idle_in_transaction_session_timeout) = '5s';",
        4,
    ),
    // The worker roles (0012) start clean too, then get the same limits.
    (
        MIGRATION_12,
        r"alter role aprumo_worker(_[0-3])? reset all;",
        5,
    ),
    (
        MIGRATION_12,
        r"format\('alter role aprumo_worker(_[0-3])? in database %I reset all', current_database\(\)\)",
        5,
    ),
    (
        MIGRATION_12,
        r"alter role aprumo_worker_[0-3] set (transaction_timeout|idle_in_transaction_session_timeout) = '5s';",
        8,
    ),
];

/// Each forbidden pattern with the reason it is forbidden. `{P}` stands for
/// [`PROTECTED`]; `{S}`/`{O}` for [`SEPARATOR`].
const RULES: [(&str, &str); 8] = [
    (
        r"\bdisable{S}trigger\b",
        "DISABLE TRIGGER (the root checks are triggers)",
    ),
    (
        r"\bset{S}(session{S}|local{S})?{P}",
        "SET of a protected setting (also in ALTER ROLE/DATABASE/SYSTEM and CREATE FUNCTION)",
    ),
    (r"\breset{S}(all\b|{P})", "RESET of a protected setting"),
    (
        r#"set_config"?{O}\("#,
        "set_config outside the sanctioned calls",
    ),
    (
        r"(-c{O}|--){P}{O}=",
        "protected setting in startup options (-c name=value)",
    ),
    (r"\bsecurity{S}definer\b", "SECURITY DEFINER"),
    (
        r"\bset{S}(session{S}|local{S})?(role|session{S}authorization)\b",
        "SET ROLE / SET SESSION AUTHORIZATION",
    ),
    (
        r"\bset{S}constraints\b",
        "SET CONSTRAINTS (would move the deferred root check)",
    ),
];

struct Lint {
    sanctioned: Vec<(&'static str, Regex, usize)>,
    rules: Vec<(Regex, &'static str)>,
}

impl Lint {
    fn new() -> Result<Self, regex::Error> {
        let sanctioned = SANCTIONED
            .iter()
            .map(|(file, pattern, count)| {
                Ok((*file, Regex::new(&format!("(?i){pattern}"))?, *count))
            })
            .collect::<Result<_, regex::Error>>()?;
        let rules = RULES
            .iter()
            .map(|(pattern, reason)| {
                let pattern = pattern
                    .replace("{P}", PROTECTED)
                    .replace("{S}", &format!("{SEPARATOR}+"))
                    .replace("{O}", &format!("{SEPARATOR}*"));
                Ok((Regex::new(&format!("(?is){pattern}"))?, *reason))
            })
            .collect::<Result<_, regex::Error>>()?;
        Ok(Self { sanctioned, rules })
    }

    /// Every problem in `text`, the content of `file` (workspace-relative).
    /// A sanctioned statement found more or fewer times than expected is a
    /// problem too.
    fn violations(&self, file: &str, text: &str) -> Vec<String> {
        let mut problems = Vec::new();
        let mut text = text.to_owned();
        for (owner, regex, expected) in &self.sanctioned {
            if *owner != file {
                continue;
            }
            let found = regex.find_iter(&text).count();
            if found != *expected {
                problems.push(format!(
                    "sanctioned `{}` found {found} times, expected {expected}",
                    regex.as_str()
                ));
            }
            text = regex.replace_all(&text, "").into_owned();
        }
        for (regex, reason) in &self.rules {
            if regex.is_match(&text) {
                problems.push((*reason).to_owned());
            }
        }
        problems
    }
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if !SKIPPED_DIRS.contains(&name) {
                collect_files(&path, out)?;
            }
            continue;
        }
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if SCANNED_EXTENSIONS.contains(&extension) {
            out.push(path);
        }
    }
    Ok(())
}

#[test]
fn workspace_has_no_forbidden_patterns() -> Result<(), Box<dyn Error>> {
    let lint = Lint::new()?;
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let exempt: Vec<PathBuf> = EXEMPT_FILES
        .iter()
        .map(|file| workspace.join(file).canonicalize())
        .collect::<Result<_, _>>()?;
    let mut files = Vec::new();
    collect_files(&workspace, &mut files)?;
    assert!(
        files
            .iter()
            .any(|f| f.extension().is_some_and(|e| e == "sql")),
        "no migrations scanned"
    );

    let mut found = Vec::new();
    for file in files {
        if exempt.contains(&file.canonicalize()?) {
            continue;
        }
        let relative = file
            .strip_prefix(&workspace)?
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(&file)?;
        for problem in lint.violations(&relative, &text) {
            found.push(format!("{relative}: {problem}"));
        }
    }
    assert!(
        found.is_empty(),
        "forbidden patterns:\n{}",
        found.join("\n")
    );
    Ok(())
}

#[test]
fn lint_catches_each_planted_pattern() -> Result<(), Box<dyn Error>> {
    let lint = Lint::new()?;
    let planted = [
        "SET app.root = 'a';",
        "SET LOCAL app.root = 'a';",
        "set   session app.root to 'a'",
        "SET \"app.root\" = 'a'",
        "SET app . root = 'a'",
        "SET \"app\".\"root\" = 'a'",
        "SET aprumo.tx_root = ''",
        "RESET app.root;",
        "RESET ALL;",
        "SELECT set_config('app.root', $1, false)",
        "SELECT set_config('app.root', lower($1), false)",
        "SELECT set_config('app.root', $1, trueish)",
        "SELECT set_config('app.root', $1, $2)",
        "SELECT set_config( 'app.root' , 'a' ,\n  FALSE )",
        "SELECT set_config($1, $2, true)",
        "SELECT pg_catalog.set_config(E'app.root', $1, true)",
        "SELECT set_config('aprumo.tx_root', '', true)",
        "SELECT set_config('transaction_timeout', '0', false)",
        "SET transaction_timeout = 0",
        "SET LOCAL idle_in_transaction_session_timeout = 0",
        "ALTER TABLE aprumo.objects DISABLE TRIGGER root_unchanged;",
        "alter table aprumo.links disable  trigger all",
        "set statement_timeout to 0",
        "SET session_replication_role = replica",
        "SET row_security = off",
        "CREATE FUNCTION f() RETURNS void LANGUAGE sql SECURITY DEFINER AS $$ SELECT 1 $$;",
        "ALTER ROLE aprumo_app SET app.root = 'a';",
        "ALTER ROLE aprumo_app SET transaction_timeout = 0;",
        "ALTER ROLE aprumo_app RESET transaction_timeout;",
        "ALTER DATABASE base SET app.root = 'a';",
        "ALTER SYSTEM SET session_replication_role = replica;",
        "ALTER ROLE aprumo_app IN DATABASE base SET app.root FROM CURRENT;",
        "CREATE OR REPLACE FUNCTION f() RETURNS void\n  SET app.root FROM CURRENT\n  LANGUAGE sql AS $$ SELECT 1 $$;",
        "SET ROLE aprumo_owner;",
        "SET SESSION AUTHORIZATION aprumo_owner;",
        "SET CONSTRAINTS ALL IMMEDIATE;",
        "SET/**/app.root = 'a'",
        "SET -- comment\n app.root = 'a'",
        "SELECT set_config/**/('app.root', $1, true)",
        "SELECT pg_catalog.\"set_config\"('app.root', $1, true)",
        "config.options(\"-c transaction_timeout=0\")",
        "PGOPTIONS='-c session_replication_role=replica'",
        "options=--statement_timeout=0",
    ];
    for text in planted {
        for file in ["src/new_module.rs", LIB, MIGRATION] {
            assert!(
                !lint.violations(file, text).is_empty(),
                "lint missed in {file}: {text}"
            );
        }
    }

    // A sanctioned call is only sanctioned in its own file, and only once.
    let begin_root_call = "tx.execute(\"SELECT set_config('app.root', $1, true)\", &[&x])";
    assert!(
        !lint
            .violations("src/new_module.rs", begin_root_call)
            .is_empty()
    );
    let twice = format!("{begin_root_call}\n{begin_root_call}");
    assert!(!lint.violations(LIB, &twice).is_empty());
    // D-0024: the aggregate tests' one call, there and nowhere else.
    assert_eq!(
        lint.violations(AGGREGATES_TEST, begin_root_call),
        Vec::<String>::new()
    );
    assert!(!lint.violations(AGGREGATES_TEST, &twice).is_empty());
    assert!(
        !lint
            .violations("crates/aprumo-postgres/tests/lists.rs", begin_root_call)
            .is_empty()
    );
    // Only that call: the rest of the rules still hold in that file.
    assert!(
        !lint
            .violations(
                AGGREGATES_TEST,
                &format!(
                    "{begin_root_call}\nALTER TABLE aprumo.dimension_changes DISABLE TRIGGER ALL"
                )
            )
            .is_empty()
    );

    let allowed = [
        "SELECT current_setting('app.root', true)",
        "RESET ROLE;",
        "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql SET search_path = pg_catalog AS $$ BEGIN RETURN NULL; END $$;",
        "-- transaction_timeout and idle_in_transaction_session_timeout are role defaults",
    ];
    for text in allowed {
        assert_eq!(
            lint.violations("src/new_module.rs", text),
            Vec::<String>::new(),
            "false positive: {text}"
        );
    }
    Ok(())
}
