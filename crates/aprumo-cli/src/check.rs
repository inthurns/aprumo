//! `base check`: what the compiler cannot see.
//!
//! - every `define_*!` of the source is listed in `catalog!`;
//! - every `define_*!` is at module level (a declaration in a block can
//!   shadow another, design §4);
//! - no Operation resolves a Link other than the listed one (shadows);
//! - the catalog's warnings (e.g. a group in no role);
//! - with the root policies: a policy that makes an `access` or
//!   `cedar_attr` attribute unlock a `sensitive` Operation (existing
//!   assignments of that attribute need a reconfirmation with step-up).
//!
//! The source is read with `syn`; the app is not run.

use std::fmt;
use std::path::{Path, PathBuf};

use aprumo::authz::{Authorizer, RootPolicies};
use aprumo::catalog::{Catalog, CatalogWarning};
use aprumo::decl::Declarations;
use proc_macro2::{TokenStream, TokenTree};
use syn::visit::Visit;

use crate::explain::snake;

/// Something `base check` finds.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finding {
    /// A `define_*!` the `catalog!` does not list.
    NotListed {
        /// The file.
        file: String,
        /// The macro (`define_type`).
        macro_name: String,
        /// What it declares (`Account`, `account.open`).
        name: String,
    },
    /// A `define_*!` inside a function, a block or an impl.
    NotAtModuleLevel {
        /// The file.
        file: String,
        /// The macro.
        macro_name: String,
    },
    /// An Operation resolves a Link other than the listed one.
    Shadowed {
        /// The Operation.
        operation: String,
        /// The Link.
        link: String,
    },
    /// A warning of the catalog.
    Catalog(String),
    /// A root policy lets an attribute unlock a sensitive Operation.
    SensitiveUnlock {
        /// The policy's position.
        policy: usize,
        /// The Operation.
        operation: String,
        /// The attributes it reads.
        attrs: Vec<String>,
    },
    /// A source file that is not Rust.
    Unreadable {
        /// The file.
        file: String,
    },
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotListed {
                file,
                macro_name,
                name,
            } => {
                write!(
                    f,
                    "{file}: {macro_name}! `{name}` is not listed in catalog!"
                )
            }
            Self::NotAtModuleLevel { file, macro_name } => {
                write!(
                    f,
                    "{file}: {macro_name}! inside a function, block or impl; declare at module level"
                )
            }
            Self::Shadowed { operation, link } => {
                write!(
                    f,
                    "operation `{operation}` resolves Link `{link}` to another declaration than the listed one"
                )
            }
            Self::Catalog(warning) => write!(f, "catalog: {warning}"),
            Self::SensitiveUnlock {
                policy,
                operation,
                attrs,
            } => write!(
                f,
                "root policy #{policy} lets {} unlock sensitive `{operation}`: existing assignments need a reconfirmation with step-up",
                attrs.join(", ")
            ),
            Self::Unreadable { file } => write!(f, "{file}: not valid Rust"),
        }
    }
}

/// Checks the sources (`(file, text)`) against the compiled declarations,
/// and the root policies if given. Findings come sorted.
pub fn check_sources(
    sources: &[(String, String)],
    declarations: &Declarations,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (file, text) in sources {
        let Ok(parsed) = syn::parse_file(text) else {
            findings.push(Finding::Unreadable { file: file.clone() });
            continue;
        };
        let mut scan = Scan::default();
        scan.visit_file(&parsed);
        for nested in scan.nested {
            findings.push(Finding::NotAtModuleLevel {
                file: file.clone(),
                macro_name: nested,
            });
        }
        for (macro_name, name) in scan.declared {
            if !listed(&macro_name, &name, declarations, catalog) {
                findings.push(Finding::NotListed {
                    file: file.clone(),
                    macro_name,
                    name,
                });
            }
        }
    }
    if let Err(shadow) = declarations.check_links() {
        findings.push(Finding::Shadowed {
            operation: shadow.operation.to_owned(),
            link: shadow.link.to_owned(),
        });
    }
    match Authorizer::new(catalog.clone()) {
        Ok(authorizer) => findings.extend(
            authorizer
                .warnings()
                .iter()
                .map(|w| Finding::Catalog(warning(w))),
        ),
        Err(error) => findings.push(Finding::Catalog(error.to_string())),
    }
    if let Some(policies) = policies {
        for op in catalog.operations.iter().filter(|o| o.sensitive) {
            for naming in policies
                .naming(op.name)
                .into_iter()
                .filter(|n| !n.reads.is_empty())
            {
                findings.push(Finding::SensitiveUnlock {
                    policy: naming.index,
                    operation: op.name.to_owned(),
                    attrs: naming.reads.into_iter().collect(),
                });
            }
        }
    }
    findings.sort();
    findings
}

/// Reads every `.rs` file under `dir`, sorted by path.
pub fn read_sources(dir: &Path) -> std::io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    collect(dir, &mut files)?;
    files.sort();
    files
        .into_iter()
        .map(|path| Ok((path.display().to_string(), std::fs::read_to_string(&path)?)))
        .collect()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn warning(warning: &CatalogWarning) -> String {
    match warning {
        CatalogWarning::GroupInNoRole { group } => {
            format!(
                "group `{group}` is in no role: its Operations are reached only through grants or root policies"
            )
        }
    }
}

const DEFINES: [&str; 4] = [
    "define_type",
    "define_link",
    "define_operation",
    "define_role",
];

/// The `define_*!` invocations of a file: at module level (with what they
/// declare) and elsewhere.
#[derive(Default)]
struct Scan {
    depth: usize,
    declared: Vec<(String, String)>,
    nested: Vec<String>,
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        match item {
            syn::Item::Mod(_) => syn::visit::visit_item(self, item),
            syn::Item::Macro(m) => self.found(&m.mac),
            _ => {
                self.depth += 1;
                syn::visit::visit_item(self, item);
                self.depth -= 1;
            }
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        // Reached only for macros not seen as module-level items.
        let Some(name) = define_name(mac) else {
            return;
        };
        self.nested.push(name);
    }
}

impl Scan {
    fn found(&mut self, mac: &syn::Macro) {
        let Some(name) = define_name(mac) else {
            return;
        };
        if self.depth > 0 {
            self.nested.push(name);
            return;
        }
        if let Some(declares) = declared_name(&name, &mac.tokens) {
            self.declared.push((name, declares));
        }
    }
}

fn define_name(mac: &syn::Macro) -> Option<String> {
    let name = mac.path.segments.last()?.ident.to_string();
    DEFINES.contains(&name.as_str()).then_some(name)
}

/// What a `define_*!` declares: `Account`, `Holder`, `teller`, or
/// `account.open` for `define_operation! { open on Account, ... }`.
fn declared_name(macro_name: &str, tokens: &TokenStream) -> Option<String> {
    let idents: Vec<String> = tokens
        .clone()
        .into_iter()
        .take(3)
        .filter_map(|t| match t {
            TokenTree::Ident(i) => Some(i.to_string()),
            _ => None,
        })
        .collect();
    match macro_name {
        "define_operation" => match idents.as_slice() {
            [short, on, ty, ..] if on == "on" => Some(format!("{}.{short}", snake(ty))),
            _ => None,
        },
        _ => idents.first().cloned(),
    }
}

fn listed(macro_name: &str, name: &str, declarations: &Declarations, catalog: &Catalog) -> bool {
    match macro_name {
        "define_type" => declarations.types.iter().any(|t| t.name == name),
        "define_link" => declarations.links.iter().any(|l| l.name == name),
        "define_operation" => declarations.operations.iter().any(|o| o.name == name),
        "define_role" => catalog.roles.iter().any(|r| r.name == name),
        _ => true,
    }
}
