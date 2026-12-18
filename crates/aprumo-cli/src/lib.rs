//! The `base` command for aprumo apps (design §0).
//!
//! An app gets it with a two-line binary of its own, behind a feature so
//! that the app itself does not depend on this tool:
//!
//! ```toml
//! [features]
//! base = ["dep:aprumo-cli"]
//!
//! [[bin]]
//! name = "base"
//! path = "src/bin/base.rs"
//! required-features = ["base"]
//!
//! [dependencies]
//! aprumo-cli = { version = "0.1", optional = true }
//! ```
//!
//! ```ignore
//! // src/bin/base.rs
//! fn main() -> std::process::ExitCode {
//!     aprumo_cli::main(my_app::DECLARATIONS, my_app::catalog())
//! }
//! ```
//!
//! and runs it with `cargo run --features base --bin base -- <command>`.
//!
//! - `base new type <Name> --group <g>`, `base new link <Name> <From> <To>`,
//!   `base new operation <type>.<op> --group <g>` (`--dir <src>`, default
//!   `src`): writes a new file with every limit written, never overwrites,
//!   and prints the lines to add.
//! - `base check [--src <dir>] [--policies <file>] [--trust-lock <file>]`:
//!   see [`check`]; exits with an error if anything is found. Every
//!   `.trust("reason")` the catalog's handlers compiled is listed and must
//!   have its line in the `--trust-lock` file (see [`trust`]); without
//!   `--trust-lock`, any `.trust` fails the check.
//! - `base explain <type.op | handler | calendar> [--policies <file>]`: see
//!   [`explain`].
//! - `base fix [--src <dir>]`: rewrites the `triggers` of each Operation
//!   from the sources alone; see [`fix`]. When the app does not compile
//!   (a stale `triggers` stops it), the `base-fix` binary of this crate
//!   does the same without the app.
//!
//! It never connects to a database nor serves HTTP.

pub mod check;
pub mod explain;
pub mod fix;
pub mod new;
pub mod trust;

use std::path::Path;
use std::process::ExitCode;

use aprumo::authz::{Authorizer, RootPolicies};
use aprumo::catalog::Catalog;
use aprumo::decl::Declarations;
use aprumo::id::RootId;

/// Runs `base` with the process arguments.
pub fn main(declarations: Declarations, catalog: Catalog) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (code, out, err) = run(&args, declarations, catalog);
    if !out.is_empty() {
        print!("{out}");
    }
    if !err.is_empty() {
        eprint!("{err}");
    }
    code
}

/// What a usage error says.
const USAGE: &str = "usage: base new type <Name> --group <g> | base new link <Name> <From> <To> | base new operation <type>.<op> --group <g> | base new read_model <name> <Type> --group <g> [--dir <src>]
       base check [--src <dir>] [--policies <file>] [--trust-lock <file>]
       base explain <type.op | type.read | read_model | handler | calendar> [--policies <file>]
       base fix [--src <dir>]
";

/// A command line, split: the command, its positional arguments and its
/// flags (`--name value`).
struct Line<'a> {
    command: &'a str,
    positional: Vec<&'a str>,
    flags: Vec<(&'a str, &'a str)>,
}

impl<'a> Line<'a> {
    /// Splits `args`; refuses a flag the command does not take, a flag
    /// without a value, or a flag given twice.
    fn parse(args: &'a [String]) -> Option<Self> {
        let (command, rest) = args.split_first()?;
        let allowed: &[&str] = match command.as_str() {
            "check" => &["--src", "--policies", "--trust-lock"],
            "explain" => &["--policies"],
            "fix" => &["--src"],
            "new" => &["--group", "--dir"],
            _ => return None,
        };
        let mut positional = Vec::new();
        let mut flags: Vec<(&str, &str)> = Vec::new();
        let mut rest = rest.iter();
        while let Some(arg) = rest.next() {
            if !arg.starts_with("--") {
                positional.push(arg.as_str());
                continue;
            }
            let value = rest.next().filter(|v| !v.starts_with("--"))?;
            let known = allowed.contains(&arg.as_str());
            if !known || flags.iter().any(|(name, _)| name == arg) {
                return None;
            }
            flags.push((arg.as_str(), value.as_str()));
        }
        Some(Self {
            command: command.as_str(),
            positional,
            flags,
        })
    }

    fn flag(&self, name: &str) -> Option<&'a str> {
        self.flags.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }
}

/// Runs `base` with `args`: the exit code, standard output and standard
/// error. Usage errors exit with 2, findings with 1.
pub fn run(
    args: &[String],
    declarations: Declarations,
    catalog: Catalog,
) -> (ExitCode, String, String) {
    let usage = || (ExitCode::from(2), String::new(), USAGE.to_owned());
    let Some(line) = Line::parse(args) else {
        return usage();
    };
    let policies = match line
        .flag("--policies")
        .map(|file| load_policies(file, &catalog))
    {
        None => None,
        Some(Ok(policies)) => Some(policies),
        Some(Err(message)) => return (ExitCode::from(2), String::new(), message),
    };
    match (line.command, line.positional.as_slice()) {
        ("check", []) => {
            let dir = line.flag("--src").unwrap_or("src");
            let sources = match check::read_sources(Path::new(dir)) {
                Ok(sources) => sources,
                Err(error) => {
                    return (
                        ExitCode::from(2),
                        String::new(),
                        format!("base check: {dir}: {error}\n"),
                    );
                }
            };
            let lock = match line.flag("--trust-lock").map(std::fs::read_to_string) {
                None => None,
                Some(Ok(text)) => Some(text),
                Some(Err(error)) => {
                    return (
                        ExitCode::from(2),
                        String::new(),
                        format!("base check: --trust-lock: {error}\n"),
                    );
                }
            };
            let mut findings =
                check::check_sources(&sources, &declarations, &catalog, policies.as_ref());
            // The catalog's `.trust`s, shown where the source has them.
            let uses = trust::from_handlers(declarations.handlers, &trust::trust_uses(&sources));
            findings.extend(trust::check_lock(&uses, lock.as_deref()));
            findings.sort();
            let text: String = findings.iter().map(|f| format!("{f}\n")).collect();
            // Warnings are reported; only errors fail.
            if findings.iter().any(check::Finding::is_error) {
                return (ExitCode::FAILURE, String::new(), text);
            }
            (ExitCode::SUCCESS, "base check: ok\n".to_owned(), text)
        }
        ("fix", []) => fix::run(line.flag("--src").unwrap_or("src")),
        ("explain", [operation]) => {
            match explain::explain(operation, &declarations, &catalog, policies.as_ref()) {
                Some(text) => (ExitCode::SUCCESS, text, String::new()),
                None => (
                    ExitCode::FAILURE,
                    String::new(),
                    format!("base explain: no operation `{operation}`\n"),
                ),
            }
        }
        ("new", positional) => {
            let group = line.flag("--group");
            let template = match (positional, group) {
                (["type", name], Some(group)) => new::Template::Type {
                    name: (*name).to_owned(),
                    group: group.to_owned(),
                },
                (["read_model", name, on], Some(group)) => {
                    // The type's attributes, from the app: its first field
                    // and its first filterable one.
                    let Some(meta) = declarations.types.iter().find(|t| t.name == *on) else {
                        return (
                            ExitCode::from(2),
                            String::new(),
                            format!("base new: `{on}` is not a type of this app\n"),
                        );
                    };
                    let Some(first) = meta.attrs.first() else {
                        return (
                            ExitCode::from(2),
                            String::new(),
                            format!("base new: `{on}` has no attribute to show\n"),
                        );
                    };
                    let filter = meta.attrs.iter().find(|a| {
                        matches!(
                            a.ty,
                            aprumo::decl::ValueType::Text
                                | aprumo::decl::ValueType::Bool
                                | aprumo::decl::ValueType::Int
                                | aprumo::decl::ValueType::Qty
                        )
                    });
                    new::Template::ReadModel {
                        name: (*name).to_owned(),
                        on: (*on).to_owned(),
                        group: group.to_owned(),
                        field: first.name.to_owned(),
                        filter: filter.map(|a| a.name.to_owned()),
                    }
                }
                (["link", name, from, to], None) => new::Template::Link {
                    name: (*name).to_owned(),
                    from: (*from).to_owned(),
                    to: (*to).to_owned(),
                },
                (["operation", full], Some(group)) => match full.split_once('.') {
                    Some((ty, short)) => new::Template::Operation {
                        on: camel(ty),
                        short: short.to_owned(),
                        group: group.to_owned(),
                    },
                    None => return usage(),
                },
                _ => return usage(),
            };
            let generated = match new::render(&template) {
                Ok(generated) => generated,
                Err(error) => {
                    return (
                        ExitCode::from(2),
                        String::new(),
                        format!("base new: {error}\n"),
                    );
                }
            };
            let dir = line.flag("--dir").unwrap_or("src");
            let path = Path::new(dir).join(&generated.file);
            // Never overwrite: create the file only if it does not exist.
            let written = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut file| {
                    std::io::Write::write_all(&mut file, generated.text.as_bytes())
                });
            if let Err(error) = written {
                return (
                    ExitCode::FAILURE,
                    String::new(),
                    format!("base new: {}: {error}\n", path.display()),
                );
            }
            let mut out = format!("created {}\nadd:\n", path.display());
            for line in &generated.add {
                out.push_str(&format!("  {line}\n"));
            }
            out.push_str("then: cargo run --features base --bin base -- check\n");
            (ExitCode::SUCCESS, out, String::new())
        }
        _ => usage(),
    }
}

fn load_policies(file: &str, catalog: &Catalog) -> Result<RootPolicies, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("base: {file}: {e}\n"))?;
    let authorizer = Authorizer::new(catalog.clone()).map_err(|e| format!("base: {e}\n"))?;
    // The root does not matter here: only which policies name what.
    authorizer
        .root_policies(RootId::from_raw(0), &text)
        .map_err(|e| format!("base: {file}: {e}\n"))
}

/// `order_item` → `OrderItem`.
fn camel(name: &str) -> String {
    name.split('_')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect()
}
