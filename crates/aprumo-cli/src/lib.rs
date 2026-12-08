//! The `base` command for aprumo apps (design §0).
//!
//! An app gets it with a two-line binary of its own:
//!
//! ```ignore
//! fn main() -> std::process::ExitCode {
//!     aprumo_cli::main(my_app::DECLARATIONS, my_app::catalog())
//! }
//! ```
//!
//! - `base new type <Name> --group <g>`, `base new link <Name> <From> <To>`,
//!   `base new operation <type>.<op> --group <g>` (`--dir <src>`, default
//!   `src`): writes a new file with every limit written, never overwrites,
//!   and prints the lines to add.
//! - `base check [--src <dir>] [--policies <file>]`: see [`check`]; exits
//!   with an error if anything is found.
//! - `base explain <type.op> [--policies <file>]`: see [`explain`].
//!
//! It never connects to a database nor serves HTTP.

pub mod check;
pub mod explain;
pub mod new;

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
const USAGE: &str = "usage: base new type <Name> --group <g> | base new link <Name> <From> <To> | base new operation <type>.<op> --group <g> [--dir <src>]
       base check [--src <dir>] [--policies <file>]
       base explain <type.op> [--policies <file>]
";

/// Runs `base` with `args`: the exit code, standard output and standard
/// error.
pub fn run(
    args: &[String],
    declarations: Declarations,
    catalog: Catalog,
) -> (ExitCode, String, String) {
    let usage = || (ExitCode::from(2), String::new(), USAGE.to_owned());
    let option = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    let policies = match option("--policies").map(|file| load_policies(file, &catalog)) {
        None => None,
        Some(Ok(policies)) => Some(policies),
        Some(Err(message)) => return (ExitCode::from(2), String::new(), message),
    };
    match args.first().map(String::as_str) {
        Some("check") => {
            let dir = option("--src").unwrap_or("src");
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
            let findings =
                check::check_sources(&sources, &declarations, &catalog, policies.as_ref());
            if findings.is_empty() {
                return (
                    ExitCode::SUCCESS,
                    "base check: ok\n".to_owned(),
                    String::new(),
                );
            }
            let text: String = findings.iter().map(|f| format!("{f}\n")).collect();
            (ExitCode::FAILURE, String::new(), text)
        }
        Some("explain") => {
            let Some(operation) = args.get(1) else {
                return usage();
            };
            match explain::explain(operation, &declarations, &catalog, policies.as_ref()) {
                Some(text) => (ExitCode::SUCCESS, text, String::new()),
                None => (
                    ExitCode::FAILURE,
                    String::new(),
                    format!("base explain: no operation `{operation}`\n"),
                ),
            }
        }
        Some("new") => {
            let template = match (args.get(1).map(String::as_str), args.get(2)) {
                (Some("type"), Some(name)) => option("--group").map(|group| new::Template::Type {
                    name: name.clone(),
                    group: group.to_owned(),
                }),
                (Some("link"), Some(name)) => match (args.get(3), args.get(4)) {
                    (Some(from), Some(to)) => Some(new::Template::Link {
                        name: name.clone(),
                        from: from.clone(),
                        to: to.clone(),
                    }),
                    _ => None,
                },
                (Some("operation"), Some(full)) => {
                    match (full.split_once('.'), option("--group")) {
                        (Some((ty, short)), Some(group)) => Some(new::Template::Operation {
                            on: camel(ty),
                            short: short.to_owned(),
                            group: group.to_owned(),
                        }),
                        _ => None,
                    }
                }
                _ => None,
            };
            let Some(template) = template else {
                return usage();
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
            let dir = option("--dir").unwrap_or("src");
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
