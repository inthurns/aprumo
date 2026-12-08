//! Every `define_*!` of the bank is listed in its `catalog!`. A declaration
//! left out would be silently unreachable (an Operation would never run);
//! the `base check` of M6 takes this over.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// Names declared by `macro_name! { <name> ...` in `text`. For Operations,
/// `name on Type` becomes `type.name`.
fn declared(text: &str, macro_name: &str) -> Vec<String> {
    text.split(&format!("{macro_name}! {{"))
        .skip(1)
        .filter_map(|rest| {
            let mut words = rest
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|w| !w.is_empty());
            let name = words.next()?;
            if macro_name != "define_operation" {
                return Some(name.to_string());
            }
            let _on = words.next()?;
            let ty = words.next()?;
            Some(format!("{}.{name}", snake(ty)))
        })
        .collect()
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

#[test]
fn every_declaration_is_in_the_catalog() -> Result<(), Box<dyn std::error::Error>> {
    let mut text = String::new();
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))? {
        text.push_str(&fs::read_to_string(entry?.path())?);
    }
    let catalog = bank::catalog();
    let listed = |names: Vec<&str>| names.into_iter().map(String::from).collect::<BTreeSet<_>>();
    let checks = [
        (
            "define_type",
            listed(catalog.types.iter().map(|t| t.name).collect()),
        ),
        (
            "define_link",
            listed(catalog.links.iter().map(|l| l.name).collect()),
        ),
        (
            "define_operation",
            listed(catalog.operations.iter().map(|o| o.name).collect()),
        ),
        (
            "define_role",
            listed(catalog.roles.iter().map(|r| r.name).collect()),
        ),
    ];
    for (macro_name, in_catalog) in checks {
        let found = declared(&text, macro_name);
        assert!(!found.is_empty(), "no {macro_name}! found");
        for name in found {
            assert!(
                in_catalog.contains(&name),
                "{macro_name}! `{name}` is not listed in catalog!"
            );
        }
    }
    Ok(())
}
