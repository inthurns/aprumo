//! Lint (design B1): no code or migration may set `app.root` beyond a single
//! transaction, nor run SQL with someone else's privileges.
//!
//! Scans every `.rs` and `.sql` file in the workspace. This file is the only
//! one excluded, because it spells out the forbidden patterns.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

const SCANNED_EXTENSIONS: [&str; 2] = ["rs", "sql"];
const SKIPPED_DIRS: [&str; 3] = ["target", ".git", "snapshots"];

/// Each forbidden pattern with the reason it is forbidden. Matching is
/// case-insensitive over the whole file, so statements split across lines
/// are caught too.
const RULES: [(&str, &str); 6] = [
    (
        r#"\bset\s+(session\s+)?"?app\.root\b"#,
        "session-level SET of app.root (also catches ALTER ROLE/DATABASE ... SET and CREATE FUNCTION ... SET)",
    ),
    (r#"\breset\s+("?app\.root\b|all\b)"#, "RESET of app.root"),
    (
        r#"set_config\s*\(\s*'app\.root'\s*,[^,)]*,\s*([^t\s]|t[^r]|tr[^u]|tru[^e])"#,
        "set_config of app.root that is not transaction-local (third argument must be literally true)",
    ),
    (r"\bsecurity\s+definer\b", "SECURITY DEFINER"),
    (
        r#"\balter\s+(role|user|database)\b[^;]*\bapp\.root\b"#,
        "ALTER ROLE/DATABASE touching app.root",
    ),
    (
        r#"\bfunction\b[^;]*?\bset\s+"?app\.root\b"#,
        "CREATE FUNCTION ... SET app.root",
    ),
];

fn rules() -> Result<Vec<(Regex, &'static str)>, regex::Error> {
    RULES
        .iter()
        .map(|(pattern, reason)| Ok((Regex::new(&format!("(?is){pattern}"))?, *reason)))
        .collect()
}

/// Reasons of every rule the text breaks.
fn violations(text: &str, rules: &[(Regex, &'static str)]) -> Vec<&'static str> {
    rules
        .iter()
        .filter(|(regex, _)| regex.is_match(text))
        .map(|(_, reason)| *reason)
        .collect()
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
fn workspace_has_no_forbidden_app_root_patterns() -> Result<(), Box<dyn Error>> {
    let rules = rules()?;
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let this_file = Path::new(file!())
        .canonicalize()
        .or_else(|_| workspace.join(file!()).canonicalize())?;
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
        if file.canonicalize()? == this_file {
            continue;
        }
        let text = fs::read_to_string(&file)?;
        for reason in violations(&text, &rules) {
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
    let rules = rules()?;
    let planted = [
        "SET app.root = 'a';",
        "set   session app.root to 'a'",
        "SET \"app.root\" = 'a'",
        "RESET app.root;",
        "RESET ALL;",
        "SELECT set_config('app.root', $1, false)",
        "SELECT set_config('app.root', $1, $2)",
        "SELECT set_config( 'app.root' , 'a' ,\n  FALSE )",
        "CREATE FUNCTION f() RETURNS void LANGUAGE sql SECURITY DEFINER AS $$ SELECT 1 $$;",
        "ALTER ROLE aprumo_app SET app.root = 'a';",
        "ALTER DATABASE base SET app.root = 'a';",
        "ALTER ROLE aprumo_app IN DATABASE base SET app.root FROM CURRENT;",
        "CREATE OR REPLACE FUNCTION f() RETURNS void\n  SET app.root FROM CURRENT\n  LANGUAGE sql AS $$ SELECT 1 $$;",
    ];
    for text in planted {
        assert!(!violations(text, &rules).is_empty(), "lint missed: {text}");
    }

    let allowed = [
        "SET LOCAL app.root = 'a';",
        "SELECT set_config('app.root', $1, true)",
        "SELECT current_setting('app.root', true)",
        "RESET ROLE;",
        "ALTER ROLE aprumo_app SET transaction_timeout = '5s';",
        "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql SET search_path = pg_catalog AS $$ BEGIN RETURN NULL; END $$;",
    ];
    for text in allowed {
        assert_eq!(
            violations(text, &rules),
            Vec::<&str>::new(),
            "false positive: {text}"
        );
    }
    Ok(())
}
