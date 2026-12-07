//! What the declaration macros generate, and the compile-time checks the
//! `catalog!` macro runs over it.
//!
//! Every declaration becomes `const` metadata, so rules that cross
//! declarations (a role naming a group, an Operation creating a grant Link)
//! are checked when the app compiles, with a message naming the item.
//! The authorization view of the same declarations is the [`Catalog`].
//!
//! [`Catalog`]: crate::catalog::Catalog

use crate::catalog::{LinkDecl, LinkKind, OperationDecl, RoleDecl, TypeDecl};
use crate::money::str_eq;

/// Comparison in an invariant: `attr <op> bound`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    /// `>=`
    Ge,
    /// `>`
    Gt,
    /// `<=`
    Le,
    /// `<`
    Lt,
}

/// An invariant of a type: `attr <cmp> bound`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invariant {
    /// Attribute.
    pub attr: &'static str,
    /// Comparison.
    pub cmp: Cmp,
    /// Bound, in the attribute's unit (minor unit for Money).
    pub bound: i128,
}

/// Value type of an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    /// Text.
    Text,
    /// Boolean.
    Bool,
    /// Integer.
    Int,
    /// Money in a fixed currency, by ISO code.
    Money(&'static str),
    /// Money in any currency (checked at run time).
    AnyMoney,
    /// Quantity.
    Qty,
}

/// An attribute of a type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttrMeta {
    /// Name.
    pub name: &'static str,
    /// Value type.
    pub ty: ValueType,
    /// `access`.
    pub access: bool,
    /// `unique(lookup)`.
    pub lookup: bool,
}

/// Direction of an action's delta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// `+=`
    Up,
    /// `-=`
    Down,
}

/// An action: a positive delta on one attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionMeta {
    /// Name.
    pub name: &'static str,
    /// Attribute.
    pub attr: &'static str,
    /// Direction.
    pub direction: Direction,
    /// `reveals availability(max: N)`.
    pub reveals_max: Option<u64>,
}

/// A type declared with `define_type!`.
#[derive(Clone, Copy, Debug)]
pub struct TypeMeta {
    /// Name.
    pub name: &'static str,
    /// Declares `interaction:` (may write to its ends).
    pub interaction: bool,
    /// Parent type, if any.
    pub parent: Option<&'static str>,
    /// Attributes.
    pub attrs: &'static [AttrMeta],
    /// Invariants.
    pub invariants: &'static [Invariant],
    /// Actions.
    pub actions: &'static [ActionMeta],
    /// `constraints: [unique(a, b)]`: each entry is one unique key.
    pub uniques: &'static [&'static [&'static str]],
    /// Expiry of reservations made through `reveals`, in seconds.
    pub reservation_ttl_secs: Option<u64>,
    /// Operation names (`ops: [...]`).
    pub ops: &'static [&'static str],
    /// Links its `interaction:` ends go through.
    pub links: &'static [&'static str],
    /// Types at its `interaction:` ends: the only Objects it may write.
    pub ends: &'static [&'static str],
}

/// A Link declared with `define_link!`.
#[derive(Clone, Copy, Debug)]
pub struct LinkMeta {
    /// Name.
    pub name: &'static str,
    /// Type it starts from.
    pub from: &'static str,
    /// Type or principal kind it points to.
    pub to: &'static str,
    /// `to` is an Object type (else a principal kind).
    pub to_type: bool,
    /// Kind.
    pub kind: LinkKind,
    /// Groups a `grant` Link gives.
    pub grants: &'static [&'static str],
    /// Operations creating or removing it requires (`type.op`).
    pub requires: &'static [&'static str],
}

/// A write target of an Operation: an action, or an Operation of that type.
#[derive(Clone, Copy, Debug)]
pub struct WriteMeta {
    /// Full name, `account.debit`.
    pub name: &'static str,
    /// An action (else an Operation).
    pub is_action: bool,
    /// May violate an invariant of its type (actions only, by direction).
    pub can_violate: bool,
    /// Declares `reveals availability(max: N)`.
    pub reveals: bool,
    /// An Operation marked `sensitive: true` (sensitivity is inherited by
    /// whoever writes through it).
    pub sensitive: bool,
}

/// An Operation declared with `define_operation!`.
#[derive(Clone, Copy, Debug)]
pub struct OperationMeta {
    /// Full name, `transfer.make`.
    pub name: &'static str,
    /// Type it runs on.
    pub on: &'static str,
    /// Its group: its only rule.
    pub group: &'static str,
    /// `sensitive: true`.
    pub sensitive: bool,
    /// Links it creates or removes (`link(L)`, `unlink(L)` in `uses`).
    pub links: &'static [&'static str],
    /// Every Link it cites: created, removed or followed (`links(L)`).
    pub cites: &'static [&'static str],
    /// Every Object type it cites (paths and writes).
    pub types: &'static [&'static str],
    /// Operations it writes through (`read + order.close`); empty strings
    /// stand for actions.
    pub nested: &'static [&'static str],
}

/// A role declared with `define_role!`.
#[derive(Clone, Copy, Debug)]
pub struct RoleMeta {
    /// Name.
    pub name: &'static str,
    /// Groups it includes.
    pub groups: &'static [&'static str],
}

/// Implemented by `define_type!` on the type.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an Object type declared with define_type!",
    note = "types are declared with `define_type! {{ {Self} {{ ... }} }}`"
)]
pub trait Type {
    /// Metadata.
    const META: TypeMeta;
    /// Authorization view.
    fn decl() -> TypeDecl;
}

/// Implemented on a type for each of its actions and Operations, keyed by
/// [`name_key`] of the short name (`debit`, `make`). This is how
/// `account.debit` in a `uses` resolves to the declaration.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no action or Operation by this name",
    note = "actions come from `actions:` in define_type!, Operations from `define_operation! {{ <name> on {Self}, ... }}`"
)]
pub trait Write<const KEY: u64> {
    /// Metadata as a write target.
    const WRITE: WriteMeta;
    /// Metadata as an Operation; `None` for an action.
    const OPERATION: Option<OperationMeta>;
    /// Authorization view of the Operation; `None` for an action.
    fn operation_decl() -> Option<OperationDecl>;
}

/// Implemented by `define_link!` on the Link.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a Link declared with define_link!",
    note = "Links are declared with `define_link! {{ {Self}: From -> To, kind }}`"
)]
pub trait Link {
    /// Metadata.
    const META: LinkMeta;
    /// Authorization view.
    fn decl() -> LinkDecl;
}

/// Implemented by `define_role!` on the role.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a role declared with define_role!",
    note = "roles are declared with `define_role! {{ {Self}: [group, ...] }}`"
)]
pub trait Role {
    /// Metadata.
    const META: RoleMeta;
    /// Authorization view.
    fn decl() -> RoleDecl;
}

/// Key of a short action or Operation name (FNV-1a, 64 bits).
pub const fn name_key(name: &str) -> u64 {
    let bytes = name.as_bytes();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

/// String equality, usable in `const` context.
pub const fn same_name(a: &str, b: &str) -> bool {
    str_eq(a, b)
}

/// Whether every group in `groups` has an Operation.
pub const fn groups_exist(operations: &[OperationMeta], groups: &[&str]) -> bool {
    let mut i = 0;
    while i < groups.len() {
        if !group_exists(operations, groups[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether `name` is in `list`.
pub const fn contains(list: &[&str], name: &str) -> bool {
    let mut i = 0;
    while i < list.len() {
        if str_eq(list[i], name) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether some Operation is in `group`.
pub const fn group_exists(operations: &[OperationMeta], group: &str) -> bool {
    let mut i = 0;
    while i < operations.len() {
        if str_eq(operations[i].group, group) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether `group` has a sensitive Operation.
pub const fn group_is_sensitive(operations: &[OperationMeta], group: &str) -> bool {
    let mut i = 0;
    while i < operations.len() {
        if operations[i].sensitive && str_eq(operations[i].group, group) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether `operation` creates or removes a `grant` Link that gives a group
/// with a sensitive Operation.
pub const fn gives_sensitive_grant(
    operation: &OperationMeta,
    operations: &[OperationMeta],
    links: &[LinkMeta],
) -> bool {
    let mut i = 0;
    while i < links.len() {
        let link = &links[i];
        if matches!(link.kind, LinkKind::Grant) && contains(operation.links, link.name) {
            let mut g = 0;
            while g < link.grants.len() {
                if group_is_sensitive(operations, link.grants[g]) {
                    return true;
                }
                g += 1;
            }
        }
        i += 1;
    }
    false
}

/// Whether every type in `names` is in `types`.
pub const fn types_listed(names: &[&str], types: &[TypeMeta]) -> bool {
    let mut i = 0;
    while i < names.len() {
        if !type_listed(types, names[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether every non-empty name in `names` is an Operation in `operations`.
pub const fn operations_listed(names: &[&str], operations: &[OperationMeta]) -> bool {
    let mut i = 0;
    while i < names.len() {
        if !names[i].is_empty() && !operation_listed(operations, names[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether every Link in `names` is in `links`.
pub const fn links_listed(names: &[&str], links: &[LinkMeta]) -> bool {
    let mut i = 0;
    while i < names.len() {
        let mut found = false;
        let mut j = 0;
        while j < links.len() {
            if str_eq(links[j].name, names[i]) {
                found = true;
            }
            j += 1;
        }
        if !found {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether some type in `types` is named `name`.
pub const fn type_listed(types: &[TypeMeta], name: &str) -> bool {
    let mut i = 0;
    while i < types.len() {
        if str_eq(types[i].name, name) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether an Operation named `name` is in `operations`.
pub const fn operation_listed(operations: &[OperationMeta], name: &str) -> bool {
    let mut i = 0;
    while i < operations.len() {
        if str_eq(operations[i].name, name) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether every Operation a type lists in `ops` is in `operations`.
pub const fn type_ops_listed(ty: &TypeMeta, prefix: &str, operations: &[OperationMeta]) -> bool {
    let mut k = 0;
    while k < ty.ops.len() {
        if !operation_named(operations, prefix, ty.ops[k]) {
            return false;
        }
        k += 1;
    }
    true
}

/// Whether `operations` has one named `prefix.short`.
const fn operation_named(operations: &[OperationMeta], prefix: &str, short: &str) -> bool {
    let mut i = 0;
    while i < operations.len() {
        let name = operations[i].name.as_bytes();
        let (p, s) = (prefix.as_bytes(), short.as_bytes());
        if name.len() == p.len() + 1 + s.len() && name[p.len()] == b'.' {
            let mut same = true;
            let mut j = 0;
            while j < p.len() {
                if name[j] != p[j] {
                    same = false;
                }
                j += 1;
            }
            j = 0;
            while j < s.len() {
                if name[p.len() + 1 + j] != s[j] {
                    same = false;
                }
                j += 1;
            }
            if same {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Placeholder for an action listed where an Operation is expected;
/// `catalog!` asserts this never happens, with a message naming the item.
const NOT_AN_OPERATION: OperationMeta = OperationMeta {
    name: "",
    on: "",
    group: "",
    sensitive: false,
    links: &[],
    cites: &[],
    types: &[],
    nested: &[],
};

/// The Operation metadata of a write target listed as Operation.
pub const fn operation_or_placeholder(operation: Option<OperationMeta>) -> OperationMeta {
    match operation {
        Some(meta) => meta,
        None => NOT_AN_OPERATION,
    }
}
