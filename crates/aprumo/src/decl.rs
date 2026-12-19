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

/// Whether `value` satisfies `invariant`.
pub const fn holds(invariant: &Invariant, value: i128) -> bool {
    match invariant.cmp {
        Cmp::Ge => value >= invariant.bound,
        Cmp::Gt => value > invariant.bound,
        Cmp::Le => value <= invariant.bound,
        Cmp::Lt => value < invariant.bound,
    }
}

/// Initial value of an attribute on creation (`init <value>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Init {
    /// Text.
    Text(&'static str),
    /// Boolean.
    Bool(bool),
    /// Integer.
    Int(i64),
    /// Amount in the minor unit of the attribute's fixed currency.
    Money(i128),
    /// Quantity.
    Qty(i128),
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
    /// `display`: a confirmation shows it when the Object is shown without
    /// `read` (plan 0.4, RV-4).
    pub display: bool,
    /// `unique(lookup)`.
    pub lookup: bool,
    /// `init <value>`.
    pub init: Option<Init>,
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
    /// Identity: module path and name (`bank::Account`). Every check across
    /// declarations compares paths, so two types sharing a name never pass
    /// for each other.
    pub path: &'static str,
    /// Declares `interaction:` (may write to its ends).
    pub interaction: bool,
    /// Path of the parent type, if any.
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
    /// Paths of the Links its `interaction:` ends go through.
    pub links: &'static [&'static str],
    /// Paths of the types at its `interaction:` ends: the only Objects it
    /// may write.
    pub ends: &'static [&'static str],
    /// `permissions:`: `read`, `reference`, `create` and each action.
    pub permissions: &'static [PermissionMeta],
    /// `expose: http(read)`: its `GET` route under `/r/{root}`
    /// (`/account/{id}`), or `None` (no `GET`; the default).
    pub read_route: Option<&'static str>,
}

/// A permission of a type: a Cedar action with one rule, its group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PermissionMeta {
    /// `read`, `reference`, `create` or an action name.
    pub name: &'static str,
    /// Full name, the Cedar action: `account.read`.
    pub full: &'static str,
    /// Its group.
    pub group: &'static str,
}

/// A Link declared with `define_link!`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkMeta {
    /// Name.
    pub name: &'static str,
    /// Identity: module path and name.
    pub path: &'static str,
    /// Path of the type it starts from.
    pub from: &'static str,
    /// Path of the type it points to, or the principal kind's name.
    pub to: &'static str,
    /// `to` is an Object type (else a principal kind).
    pub to_type: bool,
    /// Kind.
    pub kind: LinkKind,
    /// Groups a `grant` Link gives.
    pub grants: &'static [&'static str],
    /// Whoever holds a group through this grant may give it on.
    pub reshare: bool,
    /// Operations creating or removing it requires: (type path, short name).
    pub requires: &'static [(&'static str, &'static str)],
    /// The attribute of `cedar_attr: owner("...")`, if it is an owner Link.
    pub owner_attr: Option<&'static str>,
    /// Structural: `parent`, `member_of`, `grant(...)`, or with a
    /// `cedar_attr`. Creating or removing it changes who may do what.
    pub structural: bool,
}

/// A kind of Event: `subject.change` (`Order.created`, `order.place`,
/// `Seller.removed`). Compared case-sensitively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventKind {
    /// The type (`Order`), the Link (`Seller`) or, for an Operation's own
    /// Event, the type in snake case (`order`).
    pub subject: &'static str,
    /// `created`, `updated`, `removed`, a write's name or an Operation's
    /// short name.
    pub change: &'static str,
}

impl core::fmt::Display for EventKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}.{}", self.subject, self.change)
    }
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
    /// Short name, `make`.
    pub short: &'static str,
    /// Path of the type it runs on. With `short`, its identity.
    pub on: &'static str,
    /// Its group: its only rule.
    pub group: &'static str,
    /// `sensitive: true`.
    pub sensitive: bool,
    /// A Contact is among its callers.
    pub contact: bool,
    /// Paths of the Links it creates or removes (`link(L)`, `unlink(L)`).
    pub links: &'static [&'static str],
    /// Paths of every Link it cites: created, removed or followed.
    pub cites: &'static [&'static str],
    /// Paths of every Object type it cites (paths and writes).
    pub types: &'static [&'static str],
    /// Operations it writes through, as (type path, short name); actions
    /// appear as empty pairs.
    pub nested: &'static [(&'static str, &'static str)],
    /// The Links it cites, as it resolved them. [`Declarations::check_links`]
    /// compares them with the ones `catalog!` lists.
    pub link_views: &'static [LinkMeta],
    /// Its own Event: `<type>.<op>` (`order.place`).
    pub event: EventKind,
    /// The kinds of the Events of the Objects and Links it may write (an
    /// over-approximation; see [`crate::handler`]), its own Event apart.
    pub kinds: &'static [EventKind],
    /// Structural: it (or an Operation it writes through) creates or
    /// removes a structural Link, or writes a type with an `access`
    /// attribute (its `apply` may set it): why, or `None`. A `system`
    /// handler never calls it in 0.3.
    pub structural: Option<Structural>,
    /// `System` is among its callers (what a `system` handler acts as).
    pub system: bool,
    /// `triggers: [...]`: the handlers it wakes, by name.
    pub triggers: &'static [&'static str],
    /// `agents:` (omitted is `never`).
    pub agents: crate::catalog::Agents,
    /// `writes_access: [...]`: the `access` attributes of its own type it
    /// may set. Only these setters compile, and the executor refuses any
    /// other `access` write, for every actor.
    pub writes_access: &'static [&'static str],
    /// Paths of the Links it removes (`unlink(L)`), among `links`.
    pub unlinks: &'static [&'static str],
    /// Structural for an agent (design §4.1, D2): it (or an Operation it
    /// writes through) creates or removes a `grant`, `member_of` or
    /// `cedar_attr` Link, or declares `writes_access`. `parent` and `ref`
    /// without `cedar_attr` do not count. `structural` keeps the criterion
    /// of `system` handlers.
    pub agent_structural: Option<Structural>,
}

/// Why an Operation is structural.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Structural {
    /// It creates or removes this structural Link.
    Link(&'static str),
    /// It writes this type, whose attribute `attr` is `access`.
    Access {
        /// The type.
        ty: &'static str,
        /// The attribute.
        attr: &'static str,
    },
    /// It writes through this structural Operation.
    Nested(&'static str),
}

/// Why an Operation that creates or removes `links`, writes `types` and
/// writes through `operations` (`None` for an action) is structural, if it
/// is: the first reason found.
pub const fn structural_cause(
    links: &[LinkMeta],
    types: &[TypeMeta],
    operations: &[Option<OperationMeta>],
) -> Option<Structural> {
    let mut i = 0;
    while i < links.len() {
        if links[i].structural {
            return Some(Structural::Link(links[i].name));
        }
        i += 1;
    }
    let mut t = 0;
    while t < types.len() {
        let mut a = 0;
        while a < types[t].attrs.len() {
            if types[t].attrs[a].access {
                return Some(Structural::Access {
                    ty: types[t].name,
                    attr: types[t].attrs[a].name,
                });
            }
            a += 1;
        }
        t += 1;
    }
    let mut o = 0;
    while o < operations.len() {
        if let Some(op) = operations[o]
            && op.structural.is_some()
        {
            return Some(Structural::Nested(op.name));
        }
        o += 1;
    }
    None
}

/// Whether creating or removing `link` is structural for an agent: a
/// `grant`, a `member_of` or a Link with a `cedar_attr` (never `parent`).
pub const fn agent_structural_link(link: &LinkMeta) -> bool {
    link.structural && !matches!(link.kind, LinkKind::Parent)
}

/// How a structural Link is named in a message: `grant`, `member_of`,
/// `cedar_attr: owner` or `cedar_attr: role`.
pub const fn structural_kind(link: &LinkMeta) -> &'static str {
    match (link.kind, link.owner_attr) {
        (LinkKind::Grant, _) => "grant",
        (LinkKind::MemberOf, _) => "member_of",
        (LinkKind::Parent, _) => "parent",
        (LinkKind::Ref, Some(_)) => "cedar_attr: owner",
        (LinkKind::Ref, None) => "cedar_attr: role",
    }
}

/// Why an Operation on type `on` that creates or removes `links`, declares
/// `writes_access` and writes through `operations` (`None` for an action)
/// is structural for an agent, if it is: the first reason found.
pub const fn agent_structural_cause(
    links: &[LinkMeta],
    on: &'static str,
    writes_access: &'static [&'static str],
    operations: &[Option<OperationMeta>],
) -> Option<Structural> {
    let mut i = 0;
    while i < links.len() {
        if agent_structural_link(&links[i]) {
            return Some(Structural::Link(links[i].name));
        }
        i += 1;
    }
    if let [attr, ..] = writes_access {
        return Some(Structural::Access { ty: on, attr });
    }
    let mut o = 0;
    while o < operations.len() {
        if let Some(op) = operations[o]
            && op.agent_structural.is_some()
        {
            return Some(Structural::Nested(op.name));
        }
        o += 1;
    }
    None
}

/// Whether some attribute of `ty` is `display`.
pub const fn has_display(ty: &TypeMeta) -> bool {
    let mut a = 0;
    while a < ty.attrs.len() {
        if ty.attrs[a].display {
            return true;
        }
        a += 1;
    }
    false
}

/// Whether `name` is an `access` attribute of `ty`.
pub const fn is_access(ty: &TypeMeta, name: &str) -> bool {
    let mut a = 0;
    while a < ty.attrs.len() {
        if str_eq(ty.attrs[a].name, name) {
            return ty.attrs[a].access;
        }
        a += 1;
    }
    false
}

/// Whether `name` is a unique attribute of `ty`: `unique(lookup)` or in a
/// `constraints: [unique(..)]`.
pub const fn is_unique(ty: &TypeMeta, name: &str) -> bool {
    let mut a = 0;
    while a < ty.attrs.len() {
        if str_eq(ty.attrs[a].name, name) && ty.attrs[a].lookup {
            return true;
        }
        a += 1;
    }
    let mut u = 0;
    while u < ty.uniques.len() {
        if contains(ty.uniques[u], name) {
            return true;
        }
        u += 1;
    }
    false
}

/// The first unique attribute of `ty` (`unique(lookup)` or in a
/// `constraints: [unique(..)]`), if any: what a setter could write.
pub const fn first_unique(ty: &TypeMeta) -> Option<&'static str> {
    let mut a = 0;
    while a < ty.attrs.len() {
        if ty.attrs[a].lookup {
            return Some(ty.attrs[a].name);
        }
        a += 1;
    }
    match ty.uniques {
        [[attr, ..], ..] => Some(attr),
        _ => None,
    }
}

/// The message for an Operation `op` that is `agents: allow` and creates
/// (or removes) `link`, a structural Link for an agent (plan 0.4, D2).
pub const fn allow_structural_link(op: &str, link: &LinkMeta, removes: bool) -> Message {
    Message::new()
        .push("operation `")
        .push(op)
        .push(if removes { "` removes `" } else { "` creates `" })
        .push(link.name)
        .push("`, a structural Link (`")
        .push(structural_kind(link))
        .push("`): an agent may not run it unless a person confirms. Write `agents: confirm` (the agent's call waits for its person) or `agents: never`")
}

/// Why Operation `op`, with `agents`, may not write through `nested`
/// (`None` for an action), if it may not: the agents of an Operation
/// written through bind the one that writes through it (plan 0.4), and an
/// `agents: confirm` Operation writes no `access` attribute in 0.4.
pub const fn nested_agents(
    op: &str,
    agents: crate::catalog::Agents,
    nested: &[Option<OperationMeta>],
) -> Option<Message> {
    use crate::catalog::Agents;
    let mut n = 0;
    while n < nested.len() {
        let Some(inner) = nested[n] else {
            n += 1;
            continue;
        };
        let head = Message::new()
            .push("operation `")
            .push(op)
            .push("` is `agents: ");
        let found = match (agents, inner.agents) {
            (Agents::Allow, Agents::Confirm) => Some(
                head.push("allow` and writes through `")
                    .push(inner.name)
                    .push("`, which is `agents: confirm`: an agent would skip the confirmation `")
                    .push(inner.name)
                    .push("` asks. Write `agents: confirm` on `")
                    .push(op)
                    .push("`, or `agents: never`"),
            ),
            (Agents::Allow, Agents::Never) => Some(
                head.push("allow` and writes through `")
                    .push(inner.name)
                    .push("`, which is `agents: never`: an agent would run what is closed to agents. Write `agents: never` on `")
                    .push(op)
                    .push("`, or open `")
                    .push(inner.name)
                    .push("` to agents"),
            ),
            (Agents::Confirm, Agents::Never) => Some(
                head.push("confirm` and writes through `")
                    .push(inner.name)
                    .push("`, which is `agents: never`: a confirmation would let an agent run what is closed to agents. Write `agents: never` on `")
                    .push(op)
                    .push("`, or open `")
                    .push(inner.name)
                    .push("` with `agents: confirm`"),
            ),
            (Agents::Allow | Agents::Confirm | Agents::Never, Agents::Allow | Agents::Confirm | Agents::Never) => None,
        };
        if found.is_some() {
            return found;
        }
        if let (Agents::Confirm, [attr, ..]) = (agents, inner.writes_access) {
            return Some(
                Message::new()
                    .push("operation `")
                    .push(op)
                    .push("` writes `")
                    .push(attr)
                    .push("`, an `access` attribute (through `")
                    .push(inner.name)
                    .push("`), and says `agents: confirm`: an agent does not write `access` attributes in this release. Write `agents: never`"),
            );
        }
        if let (Agents::Allow, Some(Structural::Link(link))) = (agents, inner.agent_structural)
            && let Some(meta) = link_named(inner.link_views, link)
        {
            return Some(
                Message::new()
                    .push("operation `")
                    .push(op)
                    .push("` writes through `")
                    .push(inner.name)
                    .push(if contains(inner.unlinks, meta.path) { "`, which removes `" } else { "`, which creates `" })
                    .push(link)
                    .push("`, a structural Link (`")
                    .push(structural_kind(&meta))
                    .push("`): an agent may not run it unless a person confirms. Write `agents: confirm` or `agents: never`"),
            );
        }
        n += 1;
    }
    None
}

/// The Link named `name` among `links`.
const fn link_named(links: &[LinkMeta], name: &str) -> Option<LinkMeta> {
    let mut i = 0;
    while i < links.len() {
        if str_eq(links[i].name, name) {
            return Some(links[i]);
        }
        i += 1;
    }
    None
}

/// The message when `writes_access` of an Operation on `ty` names `name`,
/// which is not an `access` attribute of `ty`, if it is not.
pub const fn writes_access_wrong(ty: &TypeMeta, names: &[&'static str]) -> Option<Message> {
    let mut n = 0;
    while n < names.len() && is_access(ty, names[n]) {
        n += 1;
    }
    if n == names.len() {
        return None;
    }
    let mut message = Message::new()
        .push("`writes_access` names `")
        .push(names[n])
        .push("`, which is not an `access` attribute of `")
        .push(ty.name)
        .push("`: list only `access` attributes of the Operation's own type (");
    let mut listed = 0;
    let mut a = 0;
    while a < ty.attrs.len() {
        if ty.attrs[a].access {
            if listed > 0 {
                message = message.push(", ");
            }
            message = message.push("`").push(ty.attrs[a].name).push("`");
            listed += 1;
        }
        a += 1;
    }
    if listed == 0 {
        message = message.push("`").push(ty.name).push("` has none");
    }
    Some(message.push(")"))
}

/// The first input field among `fields` that is an `access` attribute of
/// `ty` and not in `writes_access`: an Operation that creates a `ty` would
/// write it (plan 0.4, RV4-1).
pub const fn creation_access_gap(
    ty: &TypeMeta,
    fields: &[&'static str],
    writes_access: &[&'static str],
) -> Option<&'static str> {
    let mut f = 0;
    while f < fields.len() {
        if is_access(ty, fields[f]) && !contains(writes_access, fields[f]) {
            return Some(fields[f]);
        }
        f += 1;
    }
    None
}

/// Why an `agents: confirm` Operation `op` on `on` with `personal` input
/// fields could reveal, try by try, whether a value of a `unique` attribute
/// exists (plan 0.4, D-0197), if it could: (c) it creates `on` and writes a
/// `personal` field into a unique attribute; (b) a setter of `on`, or of an
/// Operation written through (`writes`, with the type each writes), can
/// write a unique attribute; (e) it writes an action that `reveals`. Case
/// (a), a lookup by a `personal` field, is refused by `define_operation!`
/// itself. An over-approximation: the macro does not follow the value in
/// `apply`.
pub const fn personal_unique(
    op: &str,
    on: &TypeMeta,
    creates: bool,
    personal: &[&'static str],
    writes: &[(WriteMeta, TypeMeta)],
) -> Option<Message> {
    let [first, ..] = personal else {
        return None;
    };
    let mut p = 0;
    while creates && p < personal.len() {
        if is_unique(on, personal[p]) {
            return Some(
                Message::new()
                    .push("operation `")
                    .push(op)
                    .push("` is `agents: confirm` and creates a `")
                    .push(on.name)
                    .push("` whose `")
                    .push(personal[p])
                    .push("` (unique) comes from `input.")
                    .push(personal[p])
                    .push("`, a `personal` field: a proposal would reveal, try by try, whether that value is taken. Write `agents: never`. Only if `")
                    .push(personal[p])
                    .push("` need not be unique, take `unique` off it"),
            );
        }
        p += 1;
    }
    let head = Message::new()
        .push("operation `")
        .push(op)
        .push("` is `agents: confirm`, has `input.")
        .push(first)
        .push("`, a `personal` field, and ");
    if let Some(attr) = first_unique(on) {
        return Some(
            head.push("can set `")
                .push(attr)
                .push("` (unique) of its `")
                .push(on.name)
                .push("` (the macro does not follow values inside `apply`: a setter that exists is enough, an over-approximation): a proposal would reveal, try by try, whether a value is taken. Write `agents: never`. Only if `")
                .push(attr)
                .push("` need not be unique, take `unique` off it"),
        );
    }
    let mut w = 0;
    while w < writes.len() {
        let (write, ty) = writes[w];
        if !write.is_action
            && let Some(attr) = first_unique(&ty)
        {
            return Some(
                head.push("writes through `")
                    .push(write.name)
                    .push("`, which can set `")
                    .push(attr)
                    .push("` (unique) of a `")
                    .push(ty.name)
                    .push("` (the macro does not follow values inside `apply`: a setter that exists is enough, an over-approximation): a proposal would reveal, try by try, whether a value is taken. Write `agents: never`. Only if `")
                    .push(attr)
                    .push("` need not be unique, take `unique` off it"),
            );
        }
        if write.reveals {
            return Some(
                head.push("writes `")
                    .push(write.name)
                    .push("`, which `reveals` availability: a proposal would reveal, try by try, what a `personal` value reaches. Write `agents: never`"),
            );
        }
        w += 1;
    }
    None
}

/// "a" or "an" before `word`.
const fn article(word: &str) -> &'static str {
    match word.as_bytes().first() {
        Some(b'A' | b'E' | b'I' | b'O' | b'U' | b'a' | b'e' | b'i' | b'o' | b'u') => "an",
        _ => "a",
    }
}

/// The written name of `ty` in an attribute declaration.
const fn push_value_type(message: Message, ty: ValueType) -> Message {
    match ty {
        ValueType::Text => message.push("Text"),
        ValueType::Bool => message.push("Bool"),
        ValueType::Int => message.push("Int"),
        ValueType::Money(code) => message.push("Money(").push(code).push(")"),
        ValueType::AnyMoney => message.push("Money"),
        ValueType::Qty => message.push("Qty"),
    }
}

/// "Mark the attributes that name a `T` with `display` (e.g. `<attr>: <Ty>
/// display`)", with a real attribute of `ty`: its first `Text` one, or its
/// first one.
const fn push_display_hint(message: Message, ty: &TypeMeta) -> Message {
    let message = message
        .push("Mark the attributes that name ")
        .push(article(ty.name))
        .push(" `")
        .push(ty.name)
        .push("` with `display`");
    let mut pick = None;
    let mut a = 0;
    while a < ty.attrs.len() {
        if matches!(ty.attrs[a].ty, ValueType::Text) {
            pick = Some(ty.attrs[a]);
            break;
        }
        a += 1;
    }
    if pick.is_none() && !ty.attrs.is_empty() {
        pick = Some(ty.attrs[0]);
    }
    let Some(attr) = pick else {
        return message;
    };
    let message = message.push(" (e.g. `").push(attr.name).push(": ");
    push_value_type(message, attr.ty).push(" display`)")
}

/// The message when an `agents: confirm` Operation `op` shows target
/// `target`, of type `ty`, in mode `mode` without `read`, and `ty` has no
/// `display` attribute (plan 0.4, RV-4).
pub const fn display_missing(op: &str, ty: &TypeMeta, target: &str, mode: &str) -> Message {
    let message = Message::new()
        .push("operation `")
        .push(op)
        .push("` is `agents: confirm` and shows `")
        .push(ty.name)
        .push("` (`")
        .push(target)
        .push("`, `")
        .push(mode)
        .push("`) without `read`: the person confirming would see only an id. ");
    push_display_hint(message, ty)
        .push(", or ask `read` on `")
        .push(target)
        .push("`")
}

/// The message when an `agents: confirm` Operation `op` shows its `self`, of
/// type `ty`, without `read`, and `ty` has no `display` attribute.
pub const fn display_missing_self(op: &str, ty: &TypeMeta) -> Message {
    let message = Message::new()
        .push("operation `")
        .push(op)
        .push("` is `agents: confirm` and its `self` is ")
        .push(article(ty.name))
        .push(" `")
        .push(ty.name)
        .push("` with no `display` attribute: the person confirming would see only an id. ");
    push_display_hint(message, ty).push(", or declare `self => read`")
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
    /// Identity: module path and name. Kept apart from `META` so that
    /// declarations citing each other (a type and its interaction Links)
    /// do not form a cycle of constants.
    const PATH: &'static str;
    /// Metadata.
    const META: TypeMeta;
    /// The metadata of its `parent`, if it has one (apart from `META`: a
    /// type may be its own parent).
    const PARENT: Option<TypeMeta>;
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
    /// The Operation to run; `None` for an action.
    const RUNNABLE: Option<&'static crate::run::Runnable>;
    /// What a handle passes: a positive delta for an action, the input for
    /// an Operation.
    type Arg;
    /// The effect of writing `arg` (from `source`) to Object `object`.
    fn effect(
        object: u128,
        arg: Self::Arg,
        source: crate::provenance::Source,
    ) -> Result<crate::run::Effect, crate::run::ApplyError>;
    /// The delta of an action's argument (for `available`); `None` for an
    /// Operation.
    fn as_delta(arg: &Self::Arg) -> Option<crate::run::Delta>;
    /// Authorization view of the Operation; `None` for an action.
    fn operation_decl() -> Option<OperationDecl>;
}

/// Implemented by `define_link!` on the Link.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a Link declared with define_link!",
    note = "Links are declared with `define_link! {{ {Self}: From -> To, kind }}`"
)]
pub trait Link {
    /// Identity: module path and name (see [`Type::PATH`]).
    const PATH: &'static str;
    /// Metadata.
    const META: LinkMeta;
    /// The type it points to, if `to` is an Object type (else a principal).
    const TO: Option<TypeMeta>;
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

/// Whether every group in `groups` has an Operation or a permission.
pub const fn groups_exist(
    types: &[TypeMeta],
    operations: &[OperationMeta],
    groups: &[&str],
) -> bool {
    let mut i = 0;
    while i < groups.len() {
        if !group_exists(operations, groups[i]) && !permission_group_exists(types, groups[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether every group in `groups` has an Operation or a permission, or is
/// `role_admin` (a group that may hold only the giving of roles).
pub const fn role_groups_exist(
    types: &[TypeMeta],
    operations: &[OperationMeta],
    models: &[ReadModelMeta],
    groups: &[&'static str],
    role_admin: &str,
) -> bool {
    role_group_unknown(types, operations, models, groups, role_admin).is_none()
}

/// The first of a role's `groups` no Operation, permission or read model's
/// `view` is in (other than `role_admin` and the base's
/// [`crate::handler::INBOX_OWN_GROUP`] and
/// [`crate::handler::CONFIRMATIONS_OWN_GROUP`]), if any.
pub const fn role_group_unknown(
    types: &[TypeMeta],
    operations: &[OperationMeta],
    models: &[ReadModelMeta],
    groups: &[&'static str],
    role_admin: &str,
) -> Option<&'static str> {
    let mut i = 0;
    while i < groups.len() {
        let known = group_exists(operations, groups[i])
            || permission_group_exists(types, groups[i])
            || view_group_exists(models, groups[i]);
        let base = str_eq(groups[i], crate::handler::INBOX_OWN_GROUP)
            || str_eq(groups[i], crate::handler::CONFIRMATIONS_OWN_GROUP);
        if !known && !base && !str_eq(groups[i], role_admin) {
            return Some(groups[i]);
        }
        i += 1;
    }
    None
}

/// Why read model `index`'s group is not a group of views (G3), if it is
/// not: other read models may share it, but no Operation, no permission of
/// a type and not `role_admin`.
pub const fn view_group_mix(
    types: &[TypeMeta],
    operations: &[OperationMeta],
    models: &[ReadModelMeta],
    index: usize,
    role_admin: &str,
) -> Option<ViewGroupMix> {
    group_mix(types, operations, models[index].group, role_admin)
}

/// Like [`view_group_mix`], for the `own_group` of a read model
/// `scope: owner(...)` (`None` for any other scope).
pub const fn own_group_mix(
    types: &[TypeMeta],
    operations: &[OperationMeta],
    models: &[ReadModelMeta],
    index: usize,
    role_admin: &str,
) -> Option<ViewGroupMix> {
    match models[index].scope {
        ReadScope::Owner { own_group, .. } => group_mix(types, operations, own_group, role_admin),
        ReadScope::Read | ReadScope::Aggregate(_) => None,
    }
}

/// Why an `own_group` would reach past its owner's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnGroupReach {
    /// A `grant` Link gives it: the owner's group comes by a role only.
    Granted,
    /// It is the manager `group` of a read model (this one or another):
    /// holding it to see one's own rows would show every row there.
    Manages,
}

/// Whether the `own_group` of read model `index` reaches past its owner's
/// rows (`None` for a scope other than `owner(...)`, or when it does not).
pub const fn own_group_reach(
    links: &[LinkMeta],
    models: &[ReadModelMeta],
    index: usize,
) -> Option<OwnGroupReach> {
    let ReadScope::Owner { own_group, .. } = models[index].scope else {
        return None;
    };
    let mut l = 0;
    while l < links.len() {
        let mut g = 0;
        while g < links[l].grants.len() {
            if str_eq(links[l].grants[g], own_group) {
                return Some(OwnGroupReach::Granted);
            }
            g += 1;
        }
        l += 1;
    }
    let mut m = 0;
    while m < models.len() {
        if str_eq(models[m].group, own_group) {
            return Some(OwnGroupReach::Manages);
        }
        m += 1;
    }
    None
}

/// What `group` is mixed with, for a group of views.
const fn group_mix(
    types: &[TypeMeta],
    operations: &[OperationMeta],
    group: &str,
    role_admin: &str,
) -> Option<ViewGroupMix> {
    if group_exists(operations, group) {
        return Some(ViewGroupMix::Operation);
    }
    if permission_group_exists(types, group) {
        return Some(ViewGroupMix::Permission);
    }
    if str_eq(group, role_admin) {
        return Some(ViewGroupMix::RoleAdmin);
    }
    None
}

/// What a read model's group of views is mixed with (G3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewGroupMix {
    /// An Operation is in the group.
    Operation,
    /// A permission of a type is in the group.
    Permission,
    /// The group is `role_admin`.
    RoleAdmin,
}

/// Whether some read model's `view` is in `group`.
const fn view_group_exists(models: &[ReadModelMeta], group: &str) -> bool {
    let mut i = 0;
    while i < models.len() {
        if str_eq(models[i].group, group) {
            return true;
        }
        if let ReadScope::Owner { own_group, .. } = models[i].scope
            && str_eq(own_group, group)
        {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether some role includes `group`.
pub const fn some_role_has(roles: &[RoleMeta], group: &str) -> bool {
    let mut r = 0;
    while r < roles.len() {
        let mut g = 0;
        while g < roles[r].groups.len() {
            if str_eq(roles[r].groups[g], group) {
                return true;
            }
            g += 1;
        }
        r += 1;
    }
    false
}

/// Whether a grant Link gives `role_admin`: a power of the whole root,
/// which a subtree cannot scope.
pub const fn grants_group(link: &LinkMeta, group: &str) -> bool {
    let mut i = 0;
    while i < link.grants.len() {
        if str_eq(link.grants[i], group) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether a grant Link to a Contact gives only groups whose Operations a
/// Contact may call. (Permissions of types are callable by Contacts.)
pub const fn contact_grant_callable(link: &LinkMeta, operations: &[OperationMeta]) -> bool {
    if link.to_type || !str_eq(link.to, "Contact") {
        return true;
    }
    let mut i = 0;
    while i < operations.len() {
        if grants_group(link, operations[i].group) && !operations[i].contact {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether some type gives a permission to `group`.
const fn permission_group_exists(types: &[TypeMeta], group: &str) -> bool {
    let mut t = 0;
    while t < types.len() {
        let mut p = 0;
        while p < types[t].permissions.len() {
            if str_eq(types[t].permissions[p].group, group) {
                return true;
            }
            p += 1;
        }
        t += 1;
    }
    false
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
        if matches!(link.kind, LinkKind::Grant) && contains(operation.links, link.path) {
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

/// Whether the type with this path is in `types`.
pub const fn type_listed(types: &[TypeMeta], path: &str) -> bool {
    let mut i = 0;
    while i < types.len() {
        if str_eq(types[i].path, path) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether the parent of `ty`, when `ty` can be created, declares
/// `reference` or `read`: creating a child references its parent.
pub const fn parent_referable(types: &[TypeMeta], ty: &TypeMeta) -> bool {
    let Some(parent) = ty.parent else {
        return true;
    };
    if !has_permission(ty.permissions, "create") {
        return true;
    }
    let mut i = 0;
    while i < types.len() {
        if str_eq(types[i].path, parent) {
            return has_permission(types[i].permissions, "reference")
                || has_permission(types[i].permissions, "read");
        }
        i += 1;
    }
    false
}

/// Whether every type path in `paths` is in `types`.
pub const fn types_listed(paths: &[&str], types: &[TypeMeta]) -> bool {
    let mut i = 0;
    while i < paths.len() {
        if !type_listed(types, paths[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether every Link path in `paths` is in `links`.
pub const fn links_listed(paths: &[&str], links: &[LinkMeta]) -> bool {
    let mut i = 0;
    while i < paths.len() {
        let mut found = false;
        let mut j = 0;
        while j < links.len() {
            if str_eq(links[j].path, paths[i]) {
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

/// Whether the Operation `short` of the type at `type_path` is in
/// `operations`.
pub const fn operation_listed(operations: &[OperationMeta], type_path: &str, short: &str) -> bool {
    let mut i = 0;
    while i < operations.len() {
        if str_eq(operations[i].on, type_path) && str_eq(operations[i].short, short) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether every (type path, short) pair names an Operation in
/// `operations`; empty pairs (actions) are skipped.
pub const fn operations_listed(pairs: &[(&str, &str)], operations: &[OperationMeta]) -> bool {
    let mut i = 0;
    while i < pairs.len() {
        let (type_path, short) = pairs[i];
        if !type_path.is_empty() && !operation_listed(operations, type_path, short) {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether every Operation a type lists in `ops` is in `operations`.
pub const fn type_ops_listed(ty: &TypeMeta, operations: &[OperationMeta]) -> bool {
    type_op_unlisted(ty, operations).is_none()
}

/// The first Operation of a type's `ops` missing from `operations`, if any.
pub const fn type_op_unlisted(ty: &TypeMeta, operations: &[OperationMeta]) -> Option<&'static str> {
    let mut k = 0;
    while k < ty.ops.len() {
        if !operation_listed(operations, ty.path, ty.ops[k]) {
            return Some(ty.ops[k]);
        }
        k += 1;
    }
    None
}

/// Whether `permissions` declares `permission`.
pub const fn has_permission(permissions: &[PermissionMeta], permission: &str) -> bool {
    let mut i = 0;
    while i < permissions.len() {
        if str_eq(permissions[i].name, permission) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether every attribute of a type created from `input` gets a value:
/// from an input field of the same name, or from its `init`.
pub const fn creation_covers(attrs: &[AttrMeta], input: &[&str]) -> bool {
    creation_gap(attrs, input).is_none()
}

/// The first attribute a creation from `input` leaves without a value (no
/// input field of its name, no `init`), if any.
pub const fn creation_gap(attrs: &[AttrMeta], input: &[&str]) -> Option<&'static str> {
    let mut i = 0;
    while i < attrs.len() {
        if attrs[i].init.is_none() && !contains(input, attrs[i].name) {
            return Some(attrs[i].name);
        }
        i += 1;
    }
    None
}

/// Most bytes of a compile-time error message (longer ones are cut).
pub const MESSAGE_BYTES: usize = 512;

/// A compile-time error message built from parts, so that a check made
/// during constant evaluation can name what it found (the macros use it).
#[doc(hidden)]
pub struct Message {
    buf: [u8; MESSAGE_BYTES],
    len: usize,
}

impl Message {
    /// Empty.
    pub const fn new() -> Self {
        Self {
            buf: [0; MESSAGE_BYTES],
            len: 0,
        }
    }

    /// Appends `part`.
    pub const fn push(mut self, part: &str) -> Self {
        let bytes = part.as_bytes();
        let mut i = 0;
        while i < bytes.len() && self.len < MESSAGE_BYTES {
            self.buf[self.len] = bytes[i];
            self.len += 1;
            i += 1;
        }
        self
    }

    /// Appends `number` in decimal.
    pub const fn push_number(mut self, number: u64) -> Self {
        let mut digits = [0u8; 20];
        let mut len = 0;
        let mut rest = number;
        loop {
            digits[len] = b'0' + (rest % 10) as u8;
            len += 1;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        while len > 0 && self.len < MESSAGE_BYTES {
            len -= 1;
            self.buf[self.len] = digits[len];
            self.len += 1;
        }
        self
    }

    /// The text (whole UTF-8 characters only).
    pub const fn as_str(&self) -> &str {
        let mut len = self.len;
        loop {
            let (head, _) = self.buf.split_at(len);
            if let Ok(text) = core::str::from_utf8(head) {
                return text;
            }
            len -= 1;
        }
    }
}

impl Default for Message {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether the names in `names` are all different.
pub const fn names_unique(names: &[&str]) -> bool {
    let mut i = 0;
    while i < names.len() {
        let mut j = i + 1;
        while j < names.len() {
            if str_eq(names[i], names[j]) {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// Placeholder for an action listed where an Operation is expected;
/// `catalog!` asserts this never happens, with a message naming the item.
const NOT_AN_OPERATION: OperationMeta = OperationMeta {
    name: "",
    short: "",
    on: "",
    group: "",
    sensitive: false,
    contact: false,
    links: &[],
    cites: &[],
    types: &[],
    nested: &[],
    link_views: &[],
    event: EventKind {
        subject: "",
        change: "",
    },
    kinds: &[],
    structural: None,
    system: false,
    triggers: &[],
    agents: crate::catalog::Agents::Never,
    writes_access: &[],
    unlinks: &[],
    agent_structural: None,
};

/// The Operation metadata of a write target listed as Operation.
pub const fn operation_or_placeholder(operation: Option<OperationMeta>) -> OperationMeta {
    match operation {
        Some(meta) => meta,
        None => NOT_AN_OPERATION,
    }
}

/// Everything `catalog!` lists, as `const` metadata (`DECLARATIONS`).
#[derive(Clone, Copy, Debug)]
pub struct Declarations {
    /// Listed types.
    pub types: &'static [TypeMeta],
    /// Listed Links.
    pub links: &'static [LinkMeta],
    /// Listed Operations.
    pub operations: &'static [OperationMeta],
    /// The group whose members may give and take roles.
    pub role_admin: &'static str,
    /// What runs each listed Operation (in the order of `operations`).
    pub runnables: &'static [Option<&'static crate::run::Runnable>],
    /// Listed read models (`define_read_model!`).
    pub read_models: &'static [ReadModelMeta],
    /// Listed handlers (`define_handler!`).
    pub handlers: &'static [crate::handler::HandlerRun],
    /// Listed calendars (`define_calendar!`).
    pub calendars: &'static [crate::schedule::CalendarMeta],
}

/// A read model declared with `define_read_model!`, at
/// `GET /r/{root}/views/<name>`: a list of one type's Objects or an
/// aggregate report. Calling it needs `<name>.view` (its own group), or in
/// `scope: owner` either `<name>.view_own` or `<name>.view`; what each row
/// needs depends on [`ReadScope`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadModelMeta {
    /// Name (`accounts`): its route and its action `<name>.view`.
    pub name: &'static str,
    /// The type listed, by name.
    pub on: &'static str,
    /// The type listed, by path (identity).
    pub on_path: &'static str,
    /// The group of `<name>.view`.
    pub group: &'static str,
    /// The Cedar action: `<name>.view`.
    pub view: &'static str,
    /// The attributes each row shows (empty for an aggregate: it shows
    /// groups).
    pub fields: &'static [&'static str],
    /// The attributes a call may filter on (equality; empty for an
    /// aggregate, which filters on its dimensions).
    pub filters: &'static [&'static str],
    /// Most rows a page returns (at most [`MAX_PAGE_CEILING`]; 0 for an
    /// aggregate, whose ceilings are in [`AggregateMeta`]).
    pub max_page: u32,
    /// Most rows a page examines (at least `max_page`, at most
    /// [`MAX_SCAN_CEILING`]; 0 for an aggregate).
    pub max_scan: u32,
    /// Who decides each row: `<type>.read` (`scope: read`), the owner or a
    /// manager (`scope: owner`), or groups past k distinct holders
    /// (`scope: aggregate`).
    pub scope: ReadScope,
    /// The order of the rows (the cursor is bound to it).
    pub order: ListOrder,
    /// Principal kinds that may call it (agents are governed by `agents`).
    pub callers: &'static [crate::principal::PrincipalKind],
    /// `agents: allow` (an agent acting for a person, within its
    /// delegation) or `agents: never`.
    pub agents: bool,
}

/// The `cedar_attr: owner(...)` attribute of a Link ("" if it is not an
/// owner Link: [`owner_link_of`] refuses it at compile time).
pub const fn owner_attr_of(link: &LinkMeta) -> &'static str {
    match link.owner_attr {
        Some(attr) => attr,
        None => "",
    }
}

/// Whether `link` is an owner Link from the type at `type_path` to a Person.
pub const fn owner_link_of(link: &LinkMeta, type_path: &str) -> bool {
    link.owner_attr.is_some()
        && !link.to_type
        && str_eq(link.from, type_path)
        && str_eq(link.to, "Person")
}

/// Who decides each row of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadScope {
    /// `scope: read`: each row needs `<type>.read`.
    Read,
    /// `scope: owner(<Link>)`: a row shows to its owner (by `own_group`,
    /// action `view_own`) or to a manager (by `group`, action `view`),
    /// never by `<type>.read`'s permits (its forbids still hold).
    Owner {
        /// The Link (its Rust name).
        link: &'static str,
        /// Its `cedar_attr: owner(...)` attribute.
        owner_attr: &'static str,
        /// The group of `view_own`.
        own_group: &'static str,
        /// `<name>.view_own`.
        view_own: &'static str,
    },
    /// `scope: aggregate(...)`: counts and sums by
    /// declared combinations of dimensions, per scope, with suppression.
    // Refs: plan-leitura L4.
    Aggregate(&'static AggregateMeta),
}

/// What a read model `scope: aggregate(...)` declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AggregateMeta {
    /// The owner Link whose `to` is each row's subject (its Rust name).
    pub subject: &'static str,
    /// That Link's `cedar_attr: owner(...)` attribute.
    pub subject_attr: &'static str,
    /// The type whose grants make the scopes (by name).
    pub scope_type: &'static str,
    /// The same type, by path (identity).
    pub scope_type_path: &'static str,
    /// The dimensions, as declared.
    pub dims: &'static [AggDim],
    /// The combinations a query may ask for, each a set of `dims` (by
    /// canonical name, in declaration order).
    pub combos: &'static [&'static [&'static str]],
    /// What each group measures.
    pub measures: &'static [AggMeasure],
    /// Least distinct subjects per group (at least [`MIN_K`]).
    pub k: u32,
    /// The most a single subject may weigh in a group.
    pub dominance: Dominance,
    /// How long a change of a dimension or of the subject waits before it
    /// counts (seconds, between [`MIN_GRACE_SECS`] and [`MAX_GRACE_SECS`]).
    pub grace_secs: u64,
    /// `differencing: accepted`: the residue between combos is accepted.
    pub differencing: bool,
    /// Most groups a scope answers (at most [`MAX_GROUPS_CEILING`]).
    pub max_groups: u32,
    /// Most rows a scope aggregates (at most [`MAX_AGG_ROWS_CEILING`]).
    pub max_rows: u32,
}

/// A dimension of an aggregate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggDim {
    /// An attribute of the type (`Text`, `Bool` or `Int`, never unique).
    Attr(&'static str),
    /// When the Object was created (from its UUIDv7, immutable).
    Created(Granularity),
}

impl AggDim {
    /// Its canonical name: the attribute, or `created(month)`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Attr(name) => name,
            Self::Created(Granularity::Day) => "created(day)",
            Self::Created(Granularity::Month) => "created(month)",
            Self::Created(Granularity::Year) => "created(year)",
        }
    }
}

/// How finely `created(...)` groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granularity {
    /// `AAAA-MM-DD`.
    Day,
    /// `AAAA-MM`.
    Month,
    /// `AAAA`.
    Year,
}

/// What an aggregate measures per group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggMeasure {
    /// `count`: rows.
    Count,
    /// `sum(attr)`: of a `Money` in a fixed currency, a `Qty` or an `Int`.
    Sum(&'static str),
}

/// `dominance:` of an aggregate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dominance {
    /// A group where one subject passes this share (percent) of the count
    /// or of a sum (of absolute values) is suppressed.
    Percent(u8),
    /// `dominance: accepted`: no such suppression.
    Accepted,
}

/// Least distinct subjects an aggregate's `k` may ask for.
pub const MIN_K: u32 = 5;
/// The least `dominance:` percent.
pub const MIN_DOMINANCE: u8 = 50;
/// The most `dominance:` percent.
pub const MAX_DOMINANCE: u8 = 100;
/// The shortest `grace:` (one day).
pub const MIN_GRACE_SECS: u64 = 86_400;
/// The longest `grace:` (365 days).
pub const MAX_GRACE_SECS: u64 = 365 * 86_400;
/// The most groups an aggregate's `max_groups` may answer per scope.
pub const MAX_GROUPS_CEILING: u32 = 1_000;
/// The most rows an aggregate's `max_rows` may aggregate per scope, and
/// the most rows one aggregate query reads across all its scopes. Measured
/// in the perf job: this many rows, each through a root forbid, answer
/// under 1.5 s on a CI runner.
// Refs: D-0036.
pub const MAX_AGG_ROWS_CEILING: u32 = 50_000;
/// The most scopes (the root, or one per grant) one aggregate query
/// answers: past it, the same 422 as `max_rows`.
pub const MAX_AGG_SCOPES_PER_QUERY: usize = 50;
/// The most distinct Cedar evaluations an aggregate query makes for a root
/// `forbid` on `<type>.read` (rows Cedar sees alike share one; a forbid
/// naming an Object of the type makes each row its own): past it, the same
/// 422 as `max_rows`. Measured in the perf job like `MAX_AGG_ROWS_CEILING`.
// Refs: D-0036.
pub const MAX_AGG_FORBID_EVALUATIONS: usize = 5_000;
/// The most recorded changes of `cedar_attr` Links an aggregate query reads
/// to rebuild its rows as they were `grace` ago: past it, the same
/// 422 as `max_rows`.
// Refs: D-0040.
pub const MAX_AGG_LINK_CHANGES: usize = 5_000;
/// Aggregate queries per person per hour, in a root (with its agents).
pub const MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR: u32 = 60;

/// A bound an aggregate breaks (one message each in `define_read_model!`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggregateBound {
    /// `k` under [`MIN_K`].
    K,
    /// `dominance` outside [`MIN_DOMINANCE`]..=[`MAX_DOMINANCE`].
    Dominance,
    /// `grace` outside [`MIN_GRACE_SECS`]..=[`MAX_GRACE_SECS`].
    Grace,
    /// `max_groups` outside 1..=[`MAX_GROUPS_CEILING`].
    MaxGroups,
    /// `max_rows` outside 1..=[`MAX_AGG_ROWS_CEILING`].
    MaxRows,
}

/// The first bound `meta` breaks, if any.
pub const fn aggregate_bound_broken(meta: &AggregateMeta) -> Option<AggregateBound> {
    let dominance = match meta.dominance {
        Dominance::Percent(p) => p >= MIN_DOMINANCE && p <= MAX_DOMINANCE,
        Dominance::Accepted => true,
    };
    if meta.k < MIN_K {
        return Some(AggregateBound::K);
    }
    if !dominance {
        return Some(AggregateBound::Dominance);
    }
    if meta.grace_secs < MIN_GRACE_SECS || meta.grace_secs > MAX_GRACE_SECS {
        return Some(AggregateBound::Grace);
    }
    if meta.max_groups < 1 || meta.max_groups > MAX_GROUPS_CEILING {
        return Some(AggregateBound::MaxGroups);
    }
    if meta.max_rows < 1 || meta.max_rows > MAX_AGG_ROWS_CEILING {
        return Some(AggregateBound::MaxRows);
    }
    None
}

/// The last segment of a type's path (`a::b::Order` gives `Order`): for
/// the messages of `catalog!`.
#[doc(hidden)]
pub const fn type_name_of(path: &str) -> &str {
    let bytes = path.as_bytes();
    let mut start = bytes.len();
    while start > 0 && bytes[start - 1] != b':' {
        start -= 1;
    }
    let (_, tail) = bytes.split_at(start);
    match core::str::from_utf8(tail) {
        Ok(name) => name,
        Err(_) => path,
    }
}

impl ReadModelMeta {
    /// An aggregate's `scope_type` (empty for any other read model): for
    /// the messages of `catalog!`.
    #[doc(hidden)]
    pub const fn scope_type_name(&self) -> &'static str {
        match self.scope {
            ReadScope::Aggregate(meta) => meta.scope_type,
            _ => "",
        }
    }
}

/// The aggregate of read model `index`, if it is one.
const fn aggregate_of(models: &[ReadModelMeta], index: usize) -> Option<&'static AggregateMeta> {
    match models[index].scope {
        ReadScope::Aggregate(meta) => Some(meta),
        _ => None,
    }
}

/// How the `scope_type` of an aggregate fails the chain of `parent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggregateScopeBroken {
    /// It is not an ancestor of the aggregate's type.
    NotAncestor,
    /// It appears more than once in the chain (scopes would nest).
    Repeated,
}

/// Whether the `scope_type` of aggregate `index` fails to be an ancestor
/// of its type once in the chain of `parent`. `None` for any other read
/// model.
pub const fn aggregate_scope_broken(
    types: &[TypeMeta],
    models: &[ReadModelMeta],
    index: usize,
) -> Option<AggregateScopeBroken> {
    let Some(meta) = aggregate_of(models, index) else {
        return None;
    };
    let mut seen = 0;
    let mut path = models[index].on_path;
    // The chain is at most as long as the list of types.
    let mut steps = 0;
    while steps <= types.len() {
        let mut parent = None;
        let mut t = 0;
        while t < types.len() {
            if str_eq(types[t].path, path) {
                parent = types[t].parent;
            }
            t += 1;
        }
        let Some(next) = parent else {
            break;
        };
        let mut u = 0;
        while u < types.len() {
            if str_eq(types[u].path, next) && str_eq(next, meta.scope_type_path) {
                seen += 1;
            }
            u += 1;
        }
        path = next;
        steps += 1;
    }
    match seen {
        0 => Some(AggregateScopeBroken::NotAncestor),
        1 => None,
        _ => Some(AggregateScopeBroken::Repeated),
    }
}

/// The first `grant` Link that gives the group of aggregate `index` from a
/// type other than its `scope_type` (its scopes would overlap). `None` for
/// any other read model.
pub const fn aggregate_grant_outside<'a>(
    links: &'a [LinkMeta],
    models: &[ReadModelMeta],
    index: usize,
) -> Option<&'a LinkMeta> {
    let Some(meta) = aggregate_of(models, index) else {
        return None;
    };
    let mut l = 0;
    while l < links.len() {
        let mut g = 0;
        while g < links[l].grants.len() {
            if str_eq(links[l].grants[g], models[index].group)
                && !str_eq(links[l].from, meta.scope_type_path)
            {
                return Some(&links[l]);
            }
            g += 1;
        }
        l += 1;
    }
    None
}

/// When the aggregates on the type of aggregate `index` answer more than
/// one combo in all and it lacks `differencing: accepted`: the name of an
/// aggregate on the type with combos other than its own (its own name when
/// it alone answers them). `None` otherwise, and for any other read model.
pub const fn aggregate_differencing_missing(
    models: &[ReadModelMeta],
    index: usize,
) -> Option<&'static str> {
    let Some(meta) = aggregate_of(models, index) else {
        return None;
    };
    if meta.differencing {
        return None;
    }
    let mut combos = 0;
    let mut other = models[index].name;
    let mut m = 0;
    while m < models.len() {
        if let Some(aggregate) = aggregate_of(models, m)
            && str_eq(models[m].on_path, models[index].on_path)
        {
            combos += aggregate.combos.len();
            if m != index && !aggregate.combos.is_empty() {
                other = models[m].name;
            }
        }
        m += 1;
    }
    match combos {
        0 | 1 => None,
        _ => Some(other),
    }
}

/// Another aggregate on the type of aggregate `index` with another
/// `subject`, `k`, `grace` or `dominance`: (its name, the field that
/// differs). Every aggregate of a type answers groups of the same rows
/// (the grand total `[]` at least), so one set of thresholds holds for all.
/// `None` otherwise, and for any other read model.
pub const fn aggregate_limits_differ(
    models: &[ReadModelMeta],
    index: usize,
) -> Option<(&'static str, &'static str)> {
    let Some(meta) = aggregate_of(models, index) else {
        return None;
    };
    let mut m = 0;
    while m < models.len() {
        if let Some(other) = aggregate_of(models, m)
            && str_eq(models[m].on_path, models[index].on_path)
        {
            let same_dominance = match (meta.dominance, other.dominance) {
                (Dominance::Percent(a), Dominance::Percent(b)) => a == b,
                (Dominance::Accepted, Dominance::Accepted) => true,
                _ => false,
            };
            if !str_eq(meta.subject, other.subject) {
                return Some((models[m].name, "subject"));
            }
            if meta.k != other.k {
                return Some((models[m].name, "k"));
            }
            if meta.grace_secs != other.grace_secs {
                return Some((models[m].name, "grace"));
            }
            if !same_dominance {
                return Some((models[m].name, "dominance"));
            }
        }
        m += 1;
    }
    None
}

/// Whether attribute `name` of `meta` may be a dimension: `Text`, `Bool`
/// or `Int`, and in no `unique`.
pub const fn attr_dimension_ok(meta: &TypeMeta, name: &str) -> bool {
    let mut u = 0;
    while u < meta.uniques.len() {
        let mut a = 0;
        while a < meta.uniques[u].len() {
            if str_eq(meta.uniques[u][a], name) {
                return false;
            }
            a += 1;
        }
        u += 1;
    }
    let mut i = 0;
    while i < meta.attrs.len() {
        if str_eq(meta.attrs[i].name, name) {
            return !meta.attrs[i].lookup
                && matches!(
                    meta.attrs[i].ty,
                    ValueType::Text | ValueType::Bool | ValueType::Int
                );
        }
        i += 1;
    }
    false
}

/// Whether attribute `name` of `meta` may be summed: a `Money` in a fixed
/// currency, a `Qty` or an `Int`.
pub const fn attr_summable(meta: &TypeMeta, name: &str) -> bool {
    let mut i = 0;
    while i < meta.attrs.len() {
        if str_eq(meta.attrs[i].name, name) {
            return matches!(
                meta.attrs[i].ty,
                ValueType::Money(_) | ValueType::Qty | ValueType::Int
            );
        }
        i += 1;
    }
    false
}

/// The order of a list's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListOrder {
    /// `order: id_asc`: oldest first (ids are UUIDv7).
    IdAsc,
    /// `order: id_desc`: newest first.
    IdDesc,
    /// `order: dims`: an aggregate's groups, by their dimensions (the only
    /// order of `scope: aggregate(...)`).
    Dims,
}

impl ListOrder {
    /// Its name, as written in the declaration (`id_asc`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::IdAsc => "id_asc",
            Self::IdDesc => "id_desc",
            Self::Dims => "dims",
        }
    }
}

/// Implemented by each `define_read_model!` marker.
pub trait ReadModel {
    /// Metadata.
    const META: ReadModelMeta;
}

/// Most filters a read model may declare (and so a request may send: each
/// at most once).
pub const MAX_FILTERS: usize = 8;

/// Longest value of one filter, in bytes: a longer one is a bad filter
/// (400), refused before any query.
pub const MAX_FILTER_VALUE_BYTES: usize = 256;

/// Highest `max_page` a read model may write.
pub const MAX_PAGE_CEILING: u32 = 200;

/// Highest `max_scan` a read model may write: a page examines at most this
/// many rows, whatever the caller may read. Each examined row is two Cedar
/// decisions; at this ceiling a page stays well inside the 5 s transaction
/// limit (the `perf` CI job measures it).
pub const MAX_SCAN_CEILING: u32 = 2_000;

/// First path segments the base serves itself (`/r/{root}/grants/...`,
/// `/r/{root}/views/...`, `/r/{root}/messages/...`, and `handlers`, kept
/// for the base's handler routes): no type is named after one (its routes
/// would start with it) and no Operation's own path starts with one.
pub const RESERVED_PREFIXES: [&str; 4] = ["grants", "views", "messages", "handlers"];

/// Whether `route`'s first segment (`/views/x` → `views`) is reserved.
pub const fn route_reserved(route: &str) -> bool {
    let bytes = route.as_bytes();
    let mut p = 0;
    while p < RESERVED_PREFIXES.len() {
        let prefix = RESERVED_PREFIXES[p].as_bytes();
        let fits = bytes.len() > prefix.len()
            && bytes[0] == b'/'
            && (bytes.len() == prefix.len() + 1 || bytes[prefix.len() + 1] == b'/');
        if fits && bytes_eq_at(bytes, 1, prefix) {
            return true;
        }
        p += 1;
    }
    false
}

/// Whether `bytes[at..]` starts with `prefix`.
const fn bytes_eq_at(bytes: &[u8], at: usize, prefix: &[u8]) -> bool {
    if bytes.len() < at + prefix.len() {
        return false;
    }
    let mut i = 0;
    while i < prefix.len() {
        if bytes[at + i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether a type's snake-case name (`Views` → `views`) is `snake`.
pub const fn snake_name_is(type_name: &str, snake: &str) -> bool {
    let name = type_name.as_bytes();
    let target = snake.as_bytes();
    let mut i = 0;
    let mut j = 0;
    while i < name.len() {
        let c = name[i];
        if c.is_ascii_uppercase() && i > 0 {
            if j >= target.len() || target[j] != b'_' {
                return false;
            }
            j += 1;
        }
        if j >= target.len() || target[j] != c.to_ascii_lowercase() {
            return false;
        }
        i += 1;
        j += 1;
    }
    j == target.len()
}

/// Whether `name` is some listed type's snake-case name.
pub const fn read_model_names_a_type(types: &[TypeMeta], name: &str) -> bool {
    let mut i = 0;
    while i < types.len() {
        if snake_name_is(types[i].name, name) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether a type's snake-case name is a reserved prefix.
pub const fn type_name_reserved(type_name: &str) -> bool {
    let mut p = 0;
    while p < RESERVED_PREFIXES.len() {
        if snake_name_is(type_name, RESERVED_PREFIXES[p]) {
            return true;
        }
        p += 1;
    }
    false
}

/// Whether type `meta` has attribute `name`.
pub const fn type_has_attr(meta: &TypeMeta, name: &str) -> bool {
    let mut i = 0;
    while i < meta.attrs.len() {
        if str_eq(meta.attrs[i].name, name) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether attribute `name` of `meta` may be a filter: an equality on
/// `Text`, `Bool`, `Int` or `Qty` (never money).
pub const fn attr_filterable(meta: &TypeMeta, name: &str) -> bool {
    let mut i = 0;
    while i < meta.attrs.len() {
        if str_eq(meta.attrs[i].name, name) {
            return matches!(
                meta.attrs[i].ty,
                ValueType::Text | ValueType::Bool | ValueType::Int | ValueType::Qty
            );
        }
        i += 1;
    }
    false
}

/// Whether a read model's ceilings are written and bounded.
pub const fn read_model_ceilings_ok(max_page: u32, max_scan: u32) -> bool {
    max_page >= 1
        && max_page <= MAX_PAGE_CEILING
        && max_scan >= max_page
        && max_scan <= MAX_SCAN_CEILING
}

/// Operations of the base whose names (and Event kinds) the app may not
/// take; every new name of the base starts with `aprumo`.
// Refs: plan 0.3; RV-24.
pub const BASE_OPERATIONS: [&str; 7] = [
    "role.give",
    "role.take",
    "grant.renounce",
    "identity.add",
    "identity.remove",
    "delegation.give",
    "delegation.take",
];

/// Whether `name` is the base's: it starts with `aprumo` (in any case), or
/// is one of [`BASE_OPERATIONS`].
pub const fn base_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let prefix = b"aprumo";
    let mut starts = bytes.len() >= prefix.len();
    let mut i = 0;
    while starts && i < prefix.len() {
        starts = bytes[i].to_ascii_lowercase() == prefix[i];
        i += 1;
    }
    starts || contains(&BASE_OPERATIONS, name)
}

/// The first name an app declares that is the base's ([`base_name`]):
/// types, Links, Operations, roles and their groups, read models and their
/// groups, handlers, and the groups of Operations, permissions and grants.
pub const fn base_name_taken(
    declarations: &Declarations,
    roles: &[RoleMeta],
    handlers: &[crate::handler::HandlerMeta],
) -> Option<&'static str> {
    let mut i = 0;
    while i < declarations.types.len() {
        let ty = &declarations.types[i];
        if base_name(ty.name) {
            return Some(ty.name);
        }
        let mut p = 0;
        while p < ty.permissions.len() {
            if base_name(ty.permissions[p].group) {
                return Some(ty.permissions[p].group);
            }
            p += 1;
        }
        i += 1;
    }
    let mut i = 0;
    while i < declarations.links.len() {
        let link = &declarations.links[i];
        if base_name(link.name) {
            return Some(link.name);
        }
        if let Some(group) = first_base_name(link.grants) {
            return Some(group);
        }
        i += 1;
    }
    let mut i = 0;
    while i < declarations.operations.len() {
        let op = &declarations.operations[i];
        if base_name(op.name) {
            return Some(op.name);
        }
        if base_name(op.group) {
            return Some(op.group);
        }
        i += 1;
    }
    let mut i = 0;
    while i < roles.len() {
        if base_name(roles[i].name) {
            return Some(roles[i].name);
        }
        // The base's own group a role may name (plan 0.3, R3).
        if let Some(group) = first_base_name_but_inbox(roles[i].groups) {
            return Some(group);
        }
        i += 1;
    }
    let mut i = 0;
    while i < declarations.read_models.len() {
        let model = &declarations.read_models[i];
        if base_name(model.name) {
            return Some(model.name);
        }
        if base_name(model.group) {
            return Some(model.group);
        }
        if let ReadScope::Owner { own_group, .. } = model.scope
            && base_name(own_group)
        {
            return Some(own_group);
        }
        i += 1;
    }
    let mut i = 0;
    while i < handlers.len() {
        if base_name(handlers[i].name) {
            return Some(handlers[i].name);
        }
        i += 1;
    }
    let mut i = 0;
    while i < declarations.calendars.len() {
        if base_name(declarations.calendars[i].name) {
            return Some(declarations.calendars[i].name);
        }
        i += 1;
    }
    if base_name(declarations.role_admin) {
        return Some(declarations.role_admin);
    }
    None
}

/// The first of `names` that is the base's.
const fn first_base_name(names: &[&'static str]) -> Option<&'static str> {
    let mut i = 0;
    while i < names.len() {
        if base_name(names[i]) {
            return Some(names[i]);
        }
        i += 1;
    }
    None
}

/// As [`first_base_name`], but the base's groups of one's own inbox
/// ([`crate::handler::INBOX_OWN_GROUP`]) and of one's own confirmations
/// ([`crate::handler::CONFIRMATIONS_OWN_GROUP`]) are a role's to name.
const fn first_base_name_but_inbox(names: &[&'static str]) -> Option<&'static str> {
    let mut i = 0;
    while i < names.len() {
        let own = str_eq(names[i], crate::handler::INBOX_OWN_GROUP)
            || str_eq(names[i], crate::handler::CONFIRMATIONS_OWN_GROUP);
        if base_name(names[i]) && !own {
            return Some(names[i]);
        }
        i += 1;
    }
    None
}

/// Whether no two exposed Operations share a route, and none starts with a
/// prefix of the base ([`RESERVED_PREFIXES`]).
pub const fn routes_unique(runnables: &[Option<&crate::run::Runnable>]) -> bool {
    let mut i = 0;
    while i < runnables.len() {
        let Some(Some(route)) = (match runnables[i] {
            Some(run) => Some(run.route),
            None => None,
        }) else {
            i += 1;
            continue;
        };
        if route_reserved(route) {
            return false;
        }
        let mut j = i + 1;
        while j < runnables.len() {
            if let Some(other) = runnables[j]
                && let Some(other) = other.route
                && str_eq(route, other)
            {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// An Operation cites a Link that is not the one `catalog!` lists under that
/// identity: a shadow declaration (see the limits in the crate docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "operation `{operation}` resolves Link `{link}` to a declaration other than the one in catalog!"
)]
pub struct ShadowedLink {
    /// The Operation.
    pub operation: &'static str,
    /// The Link.
    pub link: &'static str,
}

impl Declarations {
    /// Checks that every Link each Operation cites is exactly the listed one.
    /// The executor refuses to start when this fails, so a shadow
    /// declaration never decides what an Operation writes through.
    pub fn check_links(&self) -> Result<(), ShadowedLink> {
        for operation in self.operations {
            for view in operation.link_views {
                let listed = self.links.iter().find(|l| l.path == view.path);
                if listed != Some(view) {
                    return Err(ShadowedLink {
                        operation: operation.name,
                        link: view.name,
                    });
                }
            }
        }
        Ok(())
    }
}

/// A calendar the executor refuses to start with: one
/// that `define_calendar!` would refuse (written by hand), or one a handler
/// uses that is not exactly the listed calendar of its identity.
// Refs: plan 0.3; D-0069.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CalendarRefused {
    /// What is wrong, naming the calendar (and the handler, if one uses it).
    pub message: String,
}

impl Declarations {
    /// Checks every listed calendar as `define_calendar!` does
    /// ([`crate::schedule::calendar_problem`]), and that every calendar a
    /// handler uses (its `after` or its `Tick`'s `tz`) is exactly the
    /// listed one of its identity. The executor refuses to start when this
    /// fails, so a calendar written by hand meets the same rules, and the
    /// zones the worker checks at its start are all the zones it uses.
    pub fn check_calendars(&self) -> Result<(), CalendarRefused> {
        for calendar in self.calendars {
            if let Some(message) = crate::schedule::calendar_problem(calendar) {
                return Err(CalendarRefused {
                    message: message.as_str().to_owned(),
                });
            }
        }
        for handler in self.handlers {
            let Some(used) = crate::handler::calendar_of(&handler.meta) else {
                continue;
            };
            let listed = self.calendars.iter().find(|c| same_name(c.path, used.path));
            if listed != Some(used) {
                return Err(CalendarRefused {
                    message: format!(
                        "handler `{}` uses calendar `{}`, which is not the calendar the declarations list under that identity",
                        handler.meta.name, used.name
                    ),
                });
            }
        }
        Ok(())
    }
}
