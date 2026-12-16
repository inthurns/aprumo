//! `base new`: a new declaration in a new file, every limit written (design
//! §0). It never edits an existing file: it prints the lines to add.

use crate::explain::snake;

/// What to create.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Template {
    /// `base new type <Name> --group <g>`.
    Type {
        /// The type, `CamelCase`.
        name: String,
        /// The group of its permissions.
        group: String,
    },
    /// `base new link <Name> <From> <To>`.
    Link {
        /// The Link, `CamelCase`.
        name: String,
        /// The type it starts from.
        from: String,
        /// The type (or principal kind) it points to.
        to: String,
    },
    /// `base new read_model <name> <Type> --group <g>`.
    ReadModel {
        /// The read model, `snake_case`.
        name: String,
        /// The type it lists, `CamelCase`.
        on: String,
        /// The group of its `<name>.view`.
        group: String,
        /// The first attribute of the type (its first field).
        field: String,
        /// The first attribute that may be a filter (`Text`, `Bool`, `Int`,
        /// `Qty`), if any.
        filter: Option<String>,
    },
    /// `base new operation <type>.<op> --group <g>`.
    Operation {
        /// The type, `CamelCase`.
        on: String,
        /// The Operation's short name.
        short: String,
        /// Its group.
        group: String,
    },
}

/// A generated file: its name, its text, and the lines to add elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    /// The file name, under the app's source directory.
    pub file: String,
    /// The text.
    pub text: String,
    /// What to add: the `mod` line and the `catalog!` entry.
    pub add: Vec<String>,
}

/// Why a template cannot be written.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum NewError {
    /// A name that is not an identifier of the expected case.
    #[error("`{0}` is not a valid name here")]
    BadName(String),
}

/// Renders `template`.
pub fn render(template: &Template) -> Result<Generated, NewError> {
    match template {
        Template::Type { name, group } => {
            camel(name)?;
            lower(group)?;
            let module = snake(name);
            Ok(Generated {
                file: format!("{module}.rs"),
                text: format!(
                    r#"//! Type `{name}`, created by `base new`.

use aprumo::define_type;

define_type! {{ {name} {{
    attrs: {{ name: Text }},
    permissions: {{ read: {group}, reference: {group}, create: {group} }},
}}}}
"#
                ),
                add: vec![
                    format!("mod {module};"),
                    format!("pub use {module}::{name};"),
                    format!("catalog! types: [..., {name}]"),
                    format!("define_role! that uses it: [..., {group}] (if no role has it yet)"),
                ],
            })
        }
        Template::Link { name, from, to } => {
            camel(name)?;
            camel(from)?;
            camel(to)?;
            let module = snake(name);
            Ok(Generated {
                file: format!("{module}.rs"),
                text: format!(
                    r#"//! Link `{name}`, created by `base new`.

use aprumo::define_link;

#[allow(unused_imports)]
use super::*;

define_link! {{ {name}: {from} -> {to}, ref, requires: [] }}
"#
                ),
                add: vec![
                    format!("mod {module};"),
                    format!("pub use {module}::{name};"),
                    format!("catalog! links: [..., {name}]"),
                ],
            })
        }
        Template::ReadModel {
            name,
            on,
            group,
            field,
            filter,
        } => {
            lower(name)?;
            camel(on)?;
            lower(group)?;
            // The module is not the marker's name: both live in the same
            // namespace.
            let module = format!("read_model_{name}");
            Ok(Generated {
                file: format!("{module}.rs"),
                text: format!(
                    r#"//! Read model `{name}` (a list of `{on}`), created by `base new`.
//! `GET /r/{{root}}/views/{name}`: calling it needs `{name}.view` (group
//! `{group}`); each row needs `{type_module}.read`.

use aprumo::define_read_model;

#[allow(unused_imports)]
use super::*;

// Review every line: who calls, the order, the fields and filters shown.
define_read_model! {{ {name} on {on},
    scope: read,
    group: {group},
    order: id_asc,
    callers: [Person],
    agents: never,
    fields: [{field}],
    filters: [{filters}],
    max_page: 50,
    max_scan: 500,
}}
"#,
                    type_module = snake(on),
                    filters = filter.as_deref().unwrap_or_default()
                ),
                add: vec![
                    format!("mod {module};"),
                    format!("pub use {module}::{name};"),
                    format!("catalog! read_models: [..., {name}]"),
                    format!("define_role! that lists it: [..., {group}] (if no role has it yet)"),
                ],
            })
        }
        Template::Operation { on, short, group } => {
            camel(on)?;
            lower(short)?;
            lower(group)?;
            let module = format!("{}_{short}", snake(on));
            Ok(Generated {
                file: format!("{module}.rs"),
                text: format!(
                    r#"//! Operation `{type_module}.{short}`, created by `base new`.

use aprumo::define_operation;

#[allow(unused_imports)]
use super::*;

define_operation! {{ {short} on {on}, group: {group},
    callers: [Person],
    sensitive: false,
    creates: false,
    expose: http,
    input: {{ note: Text max 200 }},
}}
"#,
                    type_module = snake(on)
                ),
                add: vec![
                    format!("mod {module};"),
                    format!("catalog! operations: [..., {}.{short}]", snake(on)),
                    format!("define_role! that runs it: [..., {group}] (if no role has it yet)"),
                ],
            })
        }
    }
}

/// Words Rust reserves, and Operation names that are permissions.
const RESERVED: [&str; 55] = [
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "crate",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "abstract",
    "become",
    "box",
    "do",
    "final",
    "gen",
    "macro",
    "override",
    "priv",
    "try",
    "typeof",
    "unsized",
    "virtual",
    "yield",
    "read",
    "reference",
    "create",
];

/// A `CamelCase` name whose module (`snake_case`) is no reserved word.
fn camel(name: &str) -> Result<(), NewError> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
        && !RESERVED.contains(&name)
        && !RESERVED.contains(&snake(name).as_str());
    ok.then_some(())
        .ok_or_else(|| NewError::BadName(name.to_owned()))
}

/// A `snake_case` name that is no reserved word.
fn lower(name: &str) -> Result<(), NewError> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !RESERVED.contains(&name);
    ok.then_some(())
        .ok_or_else(|| NewError::BadName(name.to_owned()))
}
