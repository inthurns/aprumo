//! `base check`: what the compiler cannot see.
//!
//! - every `define_*!` of the source is listed in `catalog!`;
//! - every `define_*!` is at module level (a declaration in a block can
//!   shadow another, design §4);
//! - no Operation resolves a Link other than the listed one (shadows);
//! - the catalog's warnings (e.g. a group in no role);
//! - every `.trust` of a handler, listed, with its entry in `trust.lock`
//!   (see [`crate::trust`]);
//! - with the root policies: a policy that makes an `access` or
//!   `cedar_attr` attribute unlock a `sensitive` Operation (existing
//!   assignments of that attribute need a reconfirmation with step-up).
//!
//! The source is read with `syn`; the app is not run.

use std::fmt;
use std::path::{Path, PathBuf};

use aprumo::authz::{Authorizer, RootPolicies};
use aprumo::catalog::{Catalog, CatalogWarning, LinkKind};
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
    /// A `define_*!` renamed (`use ... as`) or written inside another
    /// macro: the check could not see what it declares.
    Hidden {
        /// The file.
        file: String,
        /// How.
        how: String,
    },
    /// A `define_*!` whose name could not be read.
    Unrecognized {
        /// The file.
        file: String,
        /// The macro.
        macro_name: String,
    },
    /// A root `permit` with no condition on a sensitive Operation (an
    /// error: anyone in the root would pass its rule).
    UnconditionalPermit {
        /// The policy's position.
        policy: usize,
        /// The Operation.
        operation: String,
    },
    /// A root `permit` with no condition on a permission that a sensitive
    /// Operation needs on its targets (an error, as on the Operation).
    UnconditionalTargetPermit {
        /// The policy's position.
        policy: usize,
        /// The permission (`account.debit`).
        permission: String,
        /// The sensitive Operation that needs it.
        operation: String,
    },
    /// A root policy lets an attribute unlock a permission that a
    /// sensitive Operation needs on its targets (a warning).
    IndirectUnlock {
        /// The policy's position.
        policy: usize,
        /// The permission (`account.debit`).
        permission: String,
        /// The sensitive Operation that needs it.
        operation: String,
        /// The attributes it reads.
        attrs: Vec<String>,
    },
    /// An Operation on a type may write an `access` attribute that a root
    /// `permit` of a sensitive Operation reads: writing it then needs a
    /// recent step-up (a warning; the executor enforces it).
    SensitiveAccessWrite {
        /// The policy's position.
        policy: usize,
        /// The Operation that may write the attribute.
        operation: String,
        /// The attribute.
        attr: String,
        /// The sensitive Operation it frees.
        unlocks: String,
    },
    /// A structural Link (`grant`, `member_of`, `cedar_attr`) that requires
    /// nothing to create or remove (a warning).
    EmptyRequires {
        /// The Link.
        link: String,
    },
    /// A source file that is not Rust.
    Unreadable {
        /// The file.
        file: String,
    },
    /// A `.trust` in a handler, listed with its reason (not an error).
    TrustListed {
        /// The file.
        file: String,
        /// The line of `.trust`.
        line: usize,
        /// The handler.
        handler: String,
        /// Why it is trusted.
        reason: String,
    },
    /// A `.trust` with no entry in `trust.lock`.
    TrustUnlocked {
        /// The file.
        file: String,
        /// The line of `.trust`.
        line: usize,
        /// The line `trust.lock` needs.
        entry: String,
    },
    /// An entry of `trust.lock` that matches no `.trust`.
    TrustStale {
        /// The entry.
        entry: String,
    },
    /// The sources use `.trust` and no `--trust-lock` was given.
    TrustLockMissing {
        /// How many `.trust`.
        count: usize,
        /// The entry of the first.
        first: String,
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
            Self::Hidden { file, how } => {
                write!(
                    f,
                    "{file}: {how}; write define_*! by its own name, at module level"
                )
            }
            Self::Unrecognized { file, macro_name } => {
                write!(f, "{file}: a {macro_name}! whose name cannot be read")
            }
            Self::UnconditionalPermit { policy, operation } => write!(
                f,
                "root policy #{policy} permits sensitive `{operation}` with no condition"
            ),
            Self::UnconditionalTargetPermit {
                policy,
                permission,
                operation,
            } => write!(
                f,
                "root policy #{policy} permits `{permission}`, which sensitive `{operation}` needs on a target, with no condition"
            ),
            Self::IndirectUnlock {
                policy,
                permission,
                operation,
                attrs,
            } => write!(
                f,
                "warning: root policy #{policy} lets {} unlock `{permission}`, which sensitive `{operation}` needs on a target",
                attrs.join(", ")
            ),
            Self::SensitiveAccessWrite {
                policy,
                operation,
                attr,
                unlocks,
            } => write!(
                f,
                "warning: `{operation}` may write `{attr}`, which root policy #{policy} reads to permit sensitive `{unlocks}`: writing it needs a recent step-up"
            ),
            Self::EmptyRequires { link } => write!(
                f,
                "warning: structural Link `{link}` requires nothing to create or remove it (write `requires: [...]`)"
            ),
            Self::Unreadable { file } => write!(f, "{file}: not valid Rust"),
            Self::TrustListed {
                file,
                line,
                handler,
                reason,
            } => write!(
                f,
                "trust: {file}:{line}: handler `{handler}` trusts a value: {reason}"
            ),
            Self::TrustUnlocked { file, line, entry } => write!(
                f,
                "{file}:{line}: `.trust` has no entry in trust.lock; after review, add the line: {entry}"
            ),
            Self::TrustStale { entry } => write!(
                f,
                "trust.lock: entry matches no `.trust` in the source (moved or removed?); remove it: {entry}"
            ),
            Self::TrustLockMissing { count, first } => write!(
                f,
                "{count} `.trust` in handlers and no --trust-lock <file>; the first needs: {first}"
            ),
        }
    }
}

impl Finding {
    /// Whether it fails the check (a warning is only reported).
    pub fn is_error(&self) -> bool {
        !matches!(
            self,
            Self::IndirectUnlock { .. }
                | Self::EmptyRequires { .. }
                | Self::SensitiveAccessWrite { .. }
                | Self::TrustListed { .. }
        )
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
        let mut scan = Scan {
            module: module_of(file),
            ..Scan::default()
        };
        scan.visit_file(&parsed);
        for nested in scan.nested {
            findings.push(Finding::NotAtModuleLevel {
                file: file.clone(),
                macro_name: nested,
            });
        }
        for how in scan.hidden {
            findings.push(Finding::Hidden {
                file: file.clone(),
                how,
            });
        }
        for macro_name in scan.unrecognized {
            findings.push(Finding::Unrecognized {
                file: file.clone(),
                macro_name,
            });
        }
        for declared in scan.declared {
            if !listed(&declared, declarations, catalog) {
                findings.push(Finding::NotListed {
                    file: file.clone(),
                    macro_name: declared.macro_name,
                    name: declared.name,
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
    for link in &catalog.links {
        let structural =
            link.cedar_attr.is_some() || matches!(link.kind, LinkKind::Grant | LinkKind::MemberOf);
        if structural && link.requires.is_empty() {
            findings.push(Finding::EmptyRequires {
                link: link.name.to_owned(),
            });
        }
    }
    if let Some(policies) = policies {
        // `access` attributes a root permit of a sensitive Operation reads:
        // every Operation on their type may write them (an `apply` sets any
        // attribute of `self`).
        let unlocking = catalog
            .types
            .iter()
            .flat_map(|ty| ty.access.iter().map(move |attr| (ty.name, attr.name)))
            .flat_map(|(ty, attr)| {
                policies
                    .permits_reading(attr)
                    .into_iter()
                    .map(move |(policy, action)| (ty, attr, policy, action))
            })
            .filter(|(_, _, _, action)| {
                catalog
                    .operations
                    .iter()
                    .any(|o| o.name == action.as_str() && o.sensitive)
            });
        for (ty, attr, policy, unlocks) in unlocking {
            let writers = declarations
                .runnables
                .iter()
                .flatten()
                .filter(|r| r.self_type.name == ty);
            findings.extend(writers.map(|run| Finding::SensitiveAccessWrite {
                policy,
                operation: run.meta.name.to_owned(),
                attr: attr.to_owned(),
                unlocks: unlocks.clone(),
            }));
        }
        for run in declarations
            .runnables
            .iter()
            .flatten()
            .filter(|r| r.meta.sensitive)
        {
            let operation = run.meta.name;
            for naming in policies.naming(operation) {
                if naming.permit && !naming.conditional {
                    findings.push(Finding::UnconditionalPermit {
                        policy: naming.index,
                        operation: operation.to_owned(),
                    });
                }
            }
            // The permissions it needs on its targets.
            for permission in crate::explain::actions(run, operation).into_iter().skip(1) {
                for naming in policies.naming(&permission) {
                    // A permit that reads nothing opens it to everyone.
                    if naming.permit && !naming.conditional {
                        findings.push(Finding::UnconditionalTargetPermit {
                            policy: naming.index,
                            permission: permission.clone(),
                            operation: operation.to_owned(),
                        });
                        continue;
                    }
                    if naming.reads.is_empty() {
                        continue;
                    }
                    findings.push(Finding::IndirectUnlock {
                        policy: naming.index,
                        permission: permission.clone(),
                        operation: operation.to_owned(),
                        attrs: naming.reads.into_iter().collect(),
                    });
                }
            }
        }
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

/// Reads every `.rs` file under `dir` (not following symbolic links),
/// sorted; files are named by their path relative to `dir`, from which their
/// module comes (`model/widget.rs` is `model::widget`).
pub fn read_sources(dir: &Path) -> std::io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    collect(dir, &mut files)?;
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)?;
            let relative = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .display()
                .to_string();
            Ok((relative, text))
        })
        .collect()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// The module a source file holds, from its path under `src`: `lib.rs` and
/// `main.rs` are the root, `x/mod.rs` and `x.rs` are `x` (a leading `src/`
/// is dropped). Files under `bin/` are other crates.
fn module_of(file: &str) -> Vec<String> {
    let file = file.strip_prefix("src/").unwrap_or(file);
    let mut parts: Vec<String> = file
        .trim_end_matches(".rs")
        .split('/')
        .map(str::to_owned)
        .collect();
    if matches!(
        parts.last().map(String::as_str),
        Some("lib" | "main" | "mod")
    ) {
        parts.pop();
    }
    parts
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

const DEFINES: [&str; 7] = [
    "define_type",
    "define_link",
    "define_operation",
    "define_role",
    "define_read_model",
    "define_handler",
    "define_calendar",
];

/// A `define_*!` at module level.
struct Declared {
    macro_name: String,
    name: String,
    /// Its module, from the crate root.
    module: Vec<String>,
}

/// The `define_*!` invocations of a file: at module level (with what they
/// declare and where), elsewhere, or hidden.
#[derive(Default)]
struct Scan {
    module: Vec<String>,
    depth: usize,
    declared: Vec<Declared>,
    nested: Vec<String>,
    hidden: Vec<String>,
    unrecognized: Vec<String>,
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        match item {
            // Test modules are not the app.
            syn::Item::Mod(m) if is_cfg_test(&m.attrs) => {}
            syn::Item::Mod(m) => {
                self.module.push(m.ident.to_string());
                syn::visit::visit_item(self, item);
                self.module.pop();
            }
            syn::Item::Macro(m) => self.found(&m.mac, m.ident.as_ref()),
            syn::Item::Use(u) => {
                self.renamed(&u.tree);
                syn::visit::visit_item(self, item);
            }
            _ => {
                self.depth += 1;
                syn::visit::visit_item(self, item);
                self.depth -= 1;
            }
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        // Reached only for macros that are not module-level items.
        match define_name(mac) {
            Some(name) => self.nested.push(name),
            None => self.inside(mac, None),
        }
    }
}

impl Scan {
    fn found(&mut self, mac: &syn::Macro, defined: Option<&syn::Ident>) {
        let Some(name) = define_name(mac) else {
            self.inside(mac, defined);
            return;
        };
        if self.depth > 0 {
            self.nested.push(name);
            return;
        }
        match declared_name(&name, &mac.tokens) {
            Some(declares) => self.declared.push(Declared {
                macro_name: name,
                name: declares,
                module: self.module.clone(),
            }),
            None => self.unrecognized.push(name),
        }
    }

    /// A `define_*!` written inside another macro (a `macro_rules!`, a
    /// wrapper): its expansion cannot be seen here.
    fn inside(&mut self, mac: &syn::Macro, defined: Option<&syn::Ident>) {
        let Some(found) = mentions_define(&mac.tokens) else {
            return;
        };
        let outer = match defined {
            Some(name) => format!("macro_rules! {name}"),
            None => mac
                .path
                .segments
                .last()
                .map(|s| format!("{}!", s.ident))
                .unwrap_or_default(),
        };
        self.hidden.push(format!("{found}! inside {outer}"));
    }

    /// `use ...::define_type as other;`
    fn renamed(&mut self, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => self.renamed(&path.tree),
            syn::UseTree::Group(group) => group.items.iter().for_each(|t| self.renamed(t)),
            syn::UseTree::Rename(rename)
                if DEFINES.contains(&rename.ident.to_string().as_str()) =>
            {
                self.hidden
                    .push(format!("{} renamed as `{}`", rename.ident, rename.rename));
            }
            _ => {}
        }
    }
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.parse_args::<syn::Ident>()
                .is_ok_and(|ident| ident == "test")
    })
}

/// The first `define_*` named in `tokens`, at any depth.
fn mentions_define(tokens: &TokenStream) -> Option<String> {
    tokens.clone().into_iter().find_map(|token| match token {
        TokenTree::Ident(ident) if DEFINES.contains(&ident.to_string().as_str()) => {
            Some(ident.to_string())
        }
        TokenTree::Group(group) => mentions_define(&group.stream()),
        _ => None,
    })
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

/// Whether the catalog lists this very declaration: types and Links by
/// their identity (module and name), Operations and roles by name.
fn listed(declared: &Declared, declarations: &Declarations, catalog: &Catalog) -> bool {
    let name = declared.name.as_str();
    let here = |path: &str| same_place(path, &declared.module, name);
    match declared.macro_name.as_str() {
        "define_type" => declarations
            .types
            .iter()
            .any(|t| t.name == name && here(t.path)),
        "define_link" => declarations
            .links
            .iter()
            .any(|l| l.name == name && here(l.path)),
        "define_operation" => declarations.operations.iter().any(|o| o.name == name),
        "define_role" => catalog.roles.iter().any(|r| r.name == name),
        "define_read_model" => declarations.read_models.iter().any(|m| m.name == name),
        "define_handler" => declarations
            .handlers
            .iter()
            .any(|h| h.meta.name == name && here(h.meta.path)),
        "define_calendar" => declarations
            .calendars
            .iter()
            .any(|c| c.name == name && here(c.path)),
        _ => true,
    }
}

/// Whether `path` (`crate::module::Name`, from `module_path!()`) is `name`
/// in `module` of its crate.
fn same_place(path: &str, module: &[String], name: &str) -> bool {
    let Some((_, rest)) = path.split_once("::") else {
        return false;
    };
    let mut expected = module.to_vec();
    expected.push(name.to_owned());
    rest == expected.join("::")
}
