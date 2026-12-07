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
const EXEMPT_FILES: [&str; 3] = [
    "crates/aprumo-postgres/tests/lint.rs",
    "crates/aprumo-postgres/tests/isolation.rs",
    "crates/aprumo-postgres/tests/schema.rs",
];

/// Settings no code may change. Any spelling of `app.root` and
/// `aprumo.tx_root` counts (`app . root`, `"app"."root"`, `"app.root"`).
const PROTECTED: &str = r#"(?:"?app"?\s*\.\s*"?root"?|"?aprumo"?\s*\.\s*"?tx_root"?|transaction_timeout|idle_in_transaction_session_timeout|statement_timeout|session_replication_role|row_security)"#;

/// The only statements allowed to touch protected settings, removed from the
/// text before the rules run.
const SANCTIONED: [&str; 4] = [
    // begin_root (src/lib.rs): app.root for one transaction.
    r"set_config\('app\.root', \$1, true\)",
    // one_root_per_transaction (migration): first root of the transaction.
    r"set_config\('aprumo\.tx_root', written::text, true\)",
    // Migration: base roles start clean, then get the 5 s limits.
    r"alter role aprumo_(owner|app|shredder) reset all;",
    r"alter role aprumo_(app|shredder) set (transaction_timeout|idle_in_transaction_session_timeout) = '5s';",
];

/// Each forbidden pattern with the reason it is forbidden. `{P}` stands for
/// [`PROTECTED`].
const RULES: [(&str, &str); 6] = [
    (
        r"\bset\s+(session\s+|local\s+)?{P}",
        "SET of a protected setting (also in ALTER ROLE/DATABASE/SYSTEM and CREATE FUNCTION)",
    ),
    (r"\breset\s+(all\b|{P})", "RESET of a protected setting"),
    (
        r"\bset_config\s*\(",
        "set_config outside the sanctioned calls",
    ),
    (r"\bsecurity\s+definer\b", "SECURITY DEFINER"),
    (
        r"\bset\s+(session\s+|local\s+)?(role|session\s+authorization)\b",
        "SET ROLE / SET SESSION AUTHORIZATION",
    ),
    (
        r"\bset\s+constraints\b",
        "SET CONSTRAINTS (would move the deferred root check)",
    ),
];

struct Lint {
    sanctioned: Vec<Regex>,
    rules: Vec<(Regex, &'static str)>,
}

impl Lint {
    fn new() -> Result<Self, regex::Error> {
        let sanctioned = SANCTIONED
            .iter()
            .map(|pattern| Regex::new(&format!("(?i){pattern}")))
            .collect::<Result<_, _>>()?;
        let rules = RULES
            .iter()
            .map(|(pattern, reason)| {
                let pattern = pattern.replace("{P}", PROTECTED);
                Ok((Regex::new(&format!("(?is){pattern}"))?, *reason))
            })
            .collect::<Result<_, regex::Error>>()?;
        Ok(Self { sanctioned, rules })
    }

    /// Reasons of every rule the text breaks.
    fn violations(&self, text: &str) -> Vec<&'static str> {
        let mut text = text.to_owned();
        for regex in &self.sanctioned {
            text = regex.replace_all(&text, "").into_owned();
        }
        self.rules
            .iter()
            .filter(|(regex, _)| regex.is_match(&text))
            .map(|(_, reason)| *reason)
            .collect()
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
        let text = fs::read_to_string(&file)?;
        for reason in lint.violations(&text) {
            found.push(format!("{}: {reason}", file.display()));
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
    ];
    for text in planted {
        assert!(!lint.violations(text).is_empty(), "lint missed: {text}");
    }

    let allowed = [
        "SELECT set_config('app.root', $1, true)",
        "SELECT current_setting('app.root', true)",
        "RESET ROLE;",
        "ALTER ROLE aprumo_app SET transaction_timeout = '5s';",
        "ALTER ROLE aprumo_app RESET ALL;",
        "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql SET search_path = pg_catalog AS $$ BEGIN RETURN NULL; END $$;",
    ];
    for text in allowed {
        assert_eq!(
            lint.violations(text),
            Vec::<&str>::new(),
            "false positive: {text}"
        );
    }
    Ok(())
}
