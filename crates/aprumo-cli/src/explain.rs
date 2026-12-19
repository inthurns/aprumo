//! `base explain <operation>`: what an Operation locks, reads, needs and
//! writes, from the app's compiled declarations (no database).

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use aprumo::authz::{Authorizer, Gift, RootPolicies};
use aprumo::catalog::{Agents, Catalog, LinkKind};
use aprumo::decl::{
    AggMeasure, AggregateMeta, Declarations, Dominance, EventKind, MAX_AGG_FORBID_EVALUATIONS,
    MAX_AGG_LINK_CHANGES, MAX_AGG_ROWS_CEILING, MAX_AGG_SCOPES_PER_QUERY,
    MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR, OperationMeta, ReadModelMeta, ReadScope, Structural,
};
use aprumo::handler::{self, Authority, On};
use aprumo::principal::PrincipalKind;
use aprumo::run::{InputField, InputKind, Mode, Origin, PathStep, Runnable, Target};
use aprumo::schedule::{After, CalendarMeta, Date, LocalMinute, TickMeta, Weekday};
use aprumo_postgres::executor::{
    AGGREGATE_EVENT, MAX_DEPTH, MAX_READS, MAX_WRITES, Strength, target_strength,
};

/// The explanation of `operation` (an Operation, a read model, a handler or
/// a calendar), or `None` if the app has no such name. Deterministic for
/// the same declarations, but for the next firing of a `Tick` handler,
/// which is counted from now (see [`explain_at`]).
pub fn explain(
    operation: &str,
    declarations: &Declarations,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
) -> Option<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    explain_at(operation, declarations, catalog, policies, now)
}

/// [`explain`], with the next firing of a `Tick` counted from `now`
/// (seconds since 1970-01-01 UTC). Deterministic.
pub fn explain_at(
    operation: &str,
    declarations: &Declarations,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
    now: i64,
) -> Option<String> {
    let found = declarations
        .runnables
        .iter()
        .flatten()
        .find(|r| r.meta.name == operation);
    let Some(run) = found else {
        return explain_read(operation, declarations, catalog, policies)
            .or_else(|| explain_list(operation, declarations, catalog, policies))
            .or_else(|| explain_handler(operation, declarations, now))
            .or_else(|| explain_calendar(operation, declarations));
    };
    let decl = catalog.operations.iter().find(|o| o.name == operation)?;
    let group = run.meta.group;
    let mut out = String::new();
    let line = |out: &mut String, text: String| {
        out.push_str(&text);
        out.push('\n');
    };

    line(
        &mut out,
        format!("operation {} on {}", run.meta.name, run.self_type.name),
    );
    line(&mut out, format!("  group: {group}"));
    let roles: Vec<&str> = catalog
        .roles
        .iter()
        .filter(|r| r.groups.contains(&group))
        .map(|r| r.name)
        .collect();
    line(&mut out, format!("  roles with it: {}", list(&roles)));
    let grants: Vec<String> = catalog
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&group))
        .map(|l| format!("{} (on the subtree of its {})", l.name, l.from))
        .collect();
    line(&mut out, format!("  grants of it: {}", list(&grants)));
    let callers: Vec<&str> = decl.callers.iter().map(|k| kind_name(*k)).collect();
    line(&mut out, format!("  callers: {}", callers.join(", ")));
    line(
        &mut out,
        format!("  agents: {}", agents_line(&run.meta, decl.agents)),
    );
    line(
        &mut out,
        format!(
            "  sensitive: {}",
            if decl.sensitive {
                "yes (a person, stepped up; never an agent)"
            } else {
                "no"
            }
        ),
    );
    match run.route {
        Some(route) => line(
            &mut out,
            format!("  route: POST /r/{{root}}{route} (Idempotency-Key required)"),
        ),
        None => line(&mut out, "  route: none (expose: none)".to_owned()),
    }
    if run.creates {
        let parent = run.self_type.parent.unwrap_or("none");
        line(
            &mut out,
            format!(
                "  creates: a new {} (id made by the server; parent: {parent})",
                run.self_type.name
            ),
        );
    }

    line(&mut out, "  input:".to_owned());
    if run.input.is_empty() {
        line(&mut out, "    (none)".to_owned());
    }
    for field in run.input {
        line(&mut out, format!("    {}", input_field(field)));
    }

    let gives_membership = run
        .targets
        .iter()
        .flat_map(|t| t.modes)
        .any(|m| matches!(m, Mode::Link(l) | Mode::Unlink(l) if l.kind == LinkKind::MemberOf));
    line(&mut out, "  locks:".to_owned());
    line(
        &mut out,
        format!(
            "    first, the root's membership lock: {}",
            if gives_membership {
                "exclusive (it gives or takes a member_of)"
            } else {
                "shared (roles are read)"
            }
        ),
    );
    line(
        &mut out,
        format!(
            "    then rows in id order (at most {MAX_READS} Objects, chains of at most {MAX_DEPTH}):"
        ),
    );
    let self_lock = if run.creates {
        "new, not stored yet"
    } else {
        "FOR NO KEY UPDATE"
    };
    line(&mut out, format!("    self: {self_lock}"));
    for target in run.targets {
        line(
            &mut out,
            format!(
                "    {}: {}",
                target.name,
                lock_name(target_strength(target.modes))
            ),
        );
        if !target.steps.is_empty() {
            line(
                &mut out,
                format!(
                    "    Objects {}'s path goes through: FOR SHARE (resolved again after locking)",
                    target.name
                ),
            );
        }
    }
    line(
        &mut out,
        "    ancestors of every Object authorized: FOR SHARE (their grants count)".to_owned(),
    );

    line(&mut out, "  targets:".to_owned());
    if run.targets.is_empty() {
        line(&mut out, "    (none)".to_owned());
    }
    for target in run.targets {
        line(
            &mut out,
            format!(
                "    {}: {} => {}",
                target.name,
                path(target),
                modes(target.modes)
            ),
        );
        for need in needs(target) {
            line(&mut out, format!("      needs {need}"));
        }
        for passed in through(target, run.self_type.name) {
            line(&mut out, format!("      {passed}"));
        }
    }

    line(&mut out, "  authorization:".to_owned());
    line(
        &mut out,
        format!(
            "    refused before any Object (403) unless a role, a grant or a root permit can give group {group}"
        ),
    );
    line(
        &mut out,
        format!("    {}: the rule of group {group}", run.meta.name),
    );
    if run.creates {
        line(
            &mut out,
            format!(
                "    on the new {}: {}.create, as it will be stored",
                run.self_type.name,
                snake(run.self_type.name)
            ),
        );
    }
    let link_writes = run
        .targets
        .iter()
        .flat_map(|t| t.modes)
        .any(|m| matches!(m, Mode::Link(_) | Mode::Unlink(_)));
    if link_writes {
        line(
            &mut out,
            "    Links written: \"do not escalate\" for grants and cedar_attr (role(...) never to oneself); never by an agent acting for a role".to_owned(),
        );
    }
    if decl.agents != Agents::Never {
        line(
            &mut out,
            "    an agent acting for a person: the person as the principal (within the delegation), the agent, as itself, against every forbid of the base and of the root but the owner one".to_owned(),
        );
    }
    match policies {
        None => line(
            &mut out,
            "    root policies: not given (--policies <file>)".to_owned(),
        ),
        Some(policies) => {
            for action in actions(run, operation) {
                for policy in policies.naming(&action) {
                    let effect = if policy.permit { "permit" } else { "forbid" };
                    let reads: Vec<&str> = policy.reads.iter().map(String::as_str).collect();
                    line(
                        &mut out,
                        format!(
                            "    root policy #{} on {action}: {effect}, reads {}",
                            policy.index,
                            list(&reads)
                        ),
                    );
                }
            }
        }
    }

    line(
        &mut out,
        format!("  possible writes (at most {MAX_WRITES} Objects and Links):"),
    );
    for effect in effects(run) {
        line(&mut out, format!("    {effect}"));
    }
    line(
        &mut out,
        format!(
            "    Events: {}; then one per Object written (`<Type>.<change>` for one change, `<Type>.updated` for several, `<Type>.created`) and one per Link (`<Link>.created`/`.removed`), all caused by it",
            run.meta.name
        ),
    );
    reactions(&mut out, run.meta.name, declarations);
    let _ = writeln!(out);
    Some(out)
}

/// The kinds Operation `name` can generate, each with where it comes from,
/// and the handlers it wakes (its `triggers`).
fn reactions(out: &mut String, name: &str, declarations: &Declarations) {
    let ops = declarations.operations;
    let Some(index) = ops.iter().position(|o| o.name == name) else {
        return;
    };
    let kinds: Vec<String> = generated_kinds(ops, index)
        .iter()
        .map(|kind| format!("{kind} ({})", kind_source(kind, ops, index, declarations)))
        .collect();
    out.push_str(&format!(
        "  kinds handlers may listen to (an over-approximation): {}\n",
        list(&kinds)
    ));
    let woken: Vec<String> = declarations
        .handlers
        .iter()
        .filter(|h| handler::wakes(ops, index, &h.meta.on))
        .map(|h| {
            format!(
                "{} (on {}, {})",
                h.meta.name,
                h.meta.on,
                authority(&h.meta.authority)
            )
        })
        .collect();
    out.push_str(&format!(
        "  handlers it wakes (its `triggers`; each runs after the commit, in a transaction of its own): {}\n",
        list(&woken)
    ));
}

/// Every kind Operation `index` can generate: its own Event, then what it
/// writes, then what the Operations it writes through write.
fn generated_kinds(ops: &[OperationMeta], index: usize) -> Vec<EventKind> {
    let mut kinds = vec![ops[index].event];
    let mut pending = vec![(index, handler::MAX_NESTING_DEPTH)];
    while let Some((at, depth)) = pending.pop() {
        for kind in ops[at].kinds {
            if !kinds.contains(kind) {
                kinds.push(*kind);
            }
        }
        if depth == 0 {
            continue;
        }
        pending.extend(
            ops[at]
                .nested
                .iter()
                .filter_map(|n| handler::operation_index(ops, *n))
                .map(|inner| (inner, depth - 1)),
        );
    }
    kinds
}

/// Whether `kind` is an Operation's own Event, a Link's or an Object's.
// Refs: plan 0.3; RV-2.
fn kind_source(
    kind: &EventKind,
    ops: &[OperationMeta],
    index: usize,
    declarations: &Declarations,
) -> &'static str {
    if *kind == ops[index].event {
        return "Operation";
    }
    if declarations.links.iter().any(|l| l.name == kind.subject) {
        return "Link";
    }
    "Object"
}

fn authority(authority: &Authority) -> String {
    match authority {
        Authority::Causer => "as causer".to_owned(),
        Authority::System { owner, .. } => format!("as system for {owner}"),
    }
}

/// `base explain <handler>`: what it listens to, who it acts as, what it
/// reads and calls, and which Operations wake it.
fn explain_handler(name: &str, declarations: &Declarations, now: i64) -> Option<String> {
    let found = declarations.handlers.iter().find(|h| h.meta.name == name)?;
    let meta = &found.meta;
    let ops = declarations.operations;
    let op_name = |(path, short): (&str, &str)| {
        ops.iter()
            .find(|o| o.on == path && o.short == short)
            .map_or_else(|| format!("?.{short}"), |o| o.name.to_owned())
    };
    let mut out = format!("handler {}\n", meta.name);
    match &meta.on {
        On::Event(_) => out.push_str(&format!(
            "  on: {} ({}; kinds are case-sensitive)\n",
            meta.on,
            meta.source.name()
        )),
        On::Tick(tick) => {
            out.push_str(&format!("  on: {} ({})\n", meta.on, meta.source.name()));
            out.push_str(&format!("  {}\n", next_firing(tick, now)));
        }
    }
    match meta.after {
        None => {}
        Some(After::Duration { secs }) => out.push_str(&format!(
            "  after: {secs} s after its Event (the row waits; then the worker runs it)\n"
        )),
        Some(After::BusinessDays { days, calendar }) => out.push_str(&format!(
            "  after: {days} business days of calendar {} after its Event, at the same local time ({}); {}\n",
            calendar.name,
            calendar.zone,
            last_holiday(calendar)
        )),
    }
    match meta.authority {
        Authority::Causer => out.push_str(
            "  as: causer (who caused the Event, with the authority it holds when the handler runs; never a step-up, so no sensitive Operation)\n",
        ),
        Authority::System { owner, ops: ceiling } => {
            let ceiling: Vec<String> = ceiling.iter().map(|op| op_name(*op)).collect();
            out.push_str(&format!(
                "  as: system, with the groups of role {owner}; ops (the exact ceiling): {}\n",
                list(&ceiling)
            ));
        }
    }
    out.push_str("  reads (again, when it runs):\n");
    if found.targets.is_empty() {
        out.push_str("    (none)\n");
    }
    for target in found.targets {
        out.push_str(&format!(
            "    {}: {} => {}\n",
            target.name,
            path(target),
            modes(target.modes)
        ));
    }
    let calls: Vec<String> = meta.calls.iter().map(|op| op_name(*op)).collect();
    out.push_str(&format!("  calls (op!, in order): {}\n", list(&calls)));
    // Each `deliver`: a message to a person's inbox, read again (as she may
    // see it then) whenever she opens it.
    for deliver in meta.delivers {
        let channel = match deliver.channel {
            handler::Channel::Inbox => "inbox",
        };
        out.push_str(&format!(
            "  delivers (to each person who may read what it reads): fields [{}], channel {channel}; only to a person, never by an agent's run in 0.3\n",
            deliver.fields.join(", ")
        ));
    }
    let woken_by: Vec<&str> = (0..ops.len())
        .filter(|i| handler::wakes(ops, *i, &meta.on))
        .map(|i| ops[i].name)
        .collect();
    out.push_str(&format!("  woken by: {}\n", list(&woken_by)));
    out.push_str("  a guard! that does not hold ends it with no effect (skipped, not an error)\n");
    Some(out)
}

/// The next firing of `tick` after `now` (seconds since 1970), as the
/// worker would count it. In a calendar's zone, only the local
/// time: the instant is the database's to tell.
// Refs: D5; RV-35.
fn next_firing(tick: &TickMeta, now: i64) -> String {
    let day = now.div_euclid(86_400);
    let minute = u16::try_from(now.rem_euclid(86_400) / 60).unwrap_or(0);
    let start = Date::from_days_since_epoch(day).and_then(|d| LocalMinute::new(d, minute));
    let Some(start) = start else {
        return "next firing: (now is outside the calendar's years)".to_owned();
    };
    let Some(zone) = tick.zone else {
        return match tick.cron.next_after(start) {
            Some(next) => format!("next firing: {next} UTC (missed firings fire once)"),
            None => "next firing: none (the cron names no minute left)".to_owned(),
        };
    };
    format!(
        "next firing: the first minute of its cron after now in {} (local time; the worker reads the zone from the database; missed firings fire once); {}",
        zone.zone,
        last_holiday(zone)
    )
}

/// What a calendar's holidays file covers.
fn last_holiday(calendar: &CalendarMeta) -> String {
    match calendar.last_holiday() {
        Some(last) => format!(
            "its holidays end at {last}: after that every day outside its weekend is a business day"
        ),
        None => {
            "its holidays file is empty: every day outside its weekend is a business day".to_owned()
        }
    }
}

/// `base explain <calendar>`: its weekend, zone and holidays.
// Refs: D5.
fn explain_calendar(name: &str, declarations: &Declarations) -> Option<String> {
    let calendar = declarations.calendars.iter().find(|c| c.name == name)?;
    let weekend: Vec<String> = (0..7u8)
        .filter_map(Weekday::from_index)
        .filter(|d| calendar.in_weekend(*d))
        .map(|d| format!("{d:?}").to_lowercase())
        .collect();
    let mut out = format!("calendar {}\n", calendar.name);
    out.push_str(&format!("  weekend: {}\n", list(&weekend)));
    out.push_str(&format!(
        "  zone: {} (checked against the database when a worker starts)\n",
        calendar.zone
    ));
    out.push_str(&format!(
        "  holidays: {}; {}\n",
        calendar.holiday_count(),
        last_holiday(calendar)
    ));
    let users: Vec<&str> = declarations
        .handlers
        .iter()
        .filter(|h| handler::calendar_of(&h.meta).is_some_and(|c| c.path == calendar.path))
        .map(|h| h.meta.name)
        .collect();
    out.push_str(&format!("  used by: {}\n", list(&users)));
    Some(out)
}

fn list<T: AsRef<str>>(items: &[T]) -> String {
    if items.is_empty() {
        return "none".to_owned();
    }
    items
        .iter()
        .map(AsRef::as_ref)
        .collect::<Vec<_>>()
        .join(", ")
}

fn kind_name(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Person => "Person",
        PrincipalKind::Agent => "Agent",
        PrincipalKind::Integration => "Integration",
        PrincipalKind::Contact => "Contact",
        PrincipalKind::System => "System",
        PrincipalKind::External => "External",
    }
}

fn lock_name(strength: Strength) -> &'static str {
    match strength {
        Strength::KeyShare => "FOR KEY SHARE",
        Strength::Share => "FOR SHARE",
        Strength::Update => "FOR NO KEY UPDATE",
    }
}

fn input_field(field: &InputField) -> String {
    let kind = match field.kind {
        InputKind::Id => "Id".to_owned(),
        InputKind::Ids { max } => format!("[Id] max {max}"),
        InputKind::Text { max } => format!("Text max {max}"),
        InputKind::Bool => "Bool".to_owned(),
        InputKind::Int => "Int".to_owned(),
        InputKind::Money(currency) => format!(
            "Money{}",
            currency.map(|c| format!("({c})")).unwrap_or_default()
        ),
        InputKind::MoneyDelta(currency) => {
            format!(
                "Money{}+",
                currency.map(|c| format!("({c})")).unwrap_or_default()
            )
        }
        InputKind::Qty => "Qty".to_owned(),
        InputKind::QtyDelta => "Qty+".to_owned(),
    };
    let optional = if field.optional { "?" } else { "" };
    let personal = if field.personal { " personal" } else { "" };
    format!("{}{optional}: {kind}{personal}", field.name)
}

fn path(target: &Target) -> String {
    let mut out = match target.origin {
        Origin::SelfObject => "self".to_owned(),
        Origin::Parent => "parent".to_owned(),
        Origin::Actor => "actor".to_owned(),
        Origin::Input(field) => format!("input.{field}"),
        Origin::Lookup {
            type_name,
            attr,
            input,
        } => format!("root.{type_name}[{attr} == input.{input}]"),
        Origin::List {
            type_name,
            input,
            max,
        } => format!("input.{input}[] in root.{type_name} max {max}"),
    };
    for step in target.steps {
        match step {
            PathStep::Parent => out.push_str(".parent"),
            PathStep::Children(ty) => {
                let _ = write!(out, ".children({ty})");
            }
            PathStep::Links(link) => {
                let _ = write!(out, ".links({})", link.name);
            }
            PathStep::To => out.push_str(".to"),
        }
    }
    out
}

fn modes(modes: &[Mode]) -> String {
    modes
        .iter()
        .map(|mode| match mode {
            Mode::Read => "read".to_owned(),
            Mode::Reference => "reference".to_owned(),
            Mode::Create => "create".to_owned(),
            Mode::Link(link) => format!("link({})", link.name),
            Mode::Unlink(link) => format!("unlink({})", link.name),
            Mode::Action { type_name, action } => format!("{}.{action}", snake(type_name)),
            Mode::Operation(run) => run.meta.name.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// What a target's path goes through (whose Links, children or parent it
/// follows): `read` on each, other than `self` (design §12).
fn through(target: &Target, self_type: &str) -> Vec<String> {
    let (mut prefix, mut ty) = match target.origin {
        Origin::SelfObject => ("self".to_owned(), Some(self_type)),
        Origin::Parent => ("parent".to_owned(), None),
        Origin::Actor => ("actor".to_owned(), None),
        Origin::Input(field) => (format!("input.{field}"), None),
        Origin::Lookup {
            type_name,
            attr,
            input,
        } => (
            format!("root.{type_name}[{attr} == input.{input}]"),
            Some(type_name),
        ),
        Origin::List {
            type_name, input, ..
        } => (format!("input.{input}[]"), Some(type_name)),
    };
    let mut out = Vec::new();
    for step in target.steps {
        let passes = !matches!(step, PathStep::To) && prefix != "self";
        if passes {
            let read = ty.map_or("<its type>.read".to_owned(), |t| {
                format!("{}.read", snake(t))
            });
            out.push(format!(
                "goes through {prefix}: needs {read} there (refused looks like missing: 409)"
            ));
        }
        match step {
            PathStep::Parent => {
                prefix.push_str(".parent");
                ty = None;
            }
            PathStep::Children(child) => {
                let _ = write!(prefix, ".children({child})");
                ty = Some(child);
            }
            PathStep::Links(link) => {
                let _ = write!(prefix, ".links({})", link.name);
                ty = None;
            }
            PathStep::To => prefix.push_str(".to"),
        }
    }
    out
}

/// The Cedar actions each mode of a target needs.
fn needs(target: &Target) -> Vec<String> {
    let ty = target.type_name.map(snake);
    let on = |permission: &str| match &ty {
        Some(ty) => format!("{ty}.{permission}"),
        None => format!("<its type>.{permission} (a principal is always referable)"),
    };
    target
        .modes
        .iter()
        .map(|mode| match mode {
            Mode::Read => on("read"),
            Mode::Reference => format!("{} (or read)", on("reference")),
            Mode::Create => format!("{} (or read): the new Object's parent", on("reference")),
            Mode::Link(link) | Mode::Unlink(link) => {
                let requires: Vec<String> = link
                    .requires
                    .iter()
                    .map(|(_, op)| (*op).to_owned())
                    .collect();
                format!(
                    "Link {}: its end type, requires {}",
                    link.name,
                    list(&requires)
                )
            }
            Mode::Action { type_name, action } => format!("{}.{action}", snake(type_name)),
            Mode::Operation(run) => format!("{} (as if called; no uses of its own)", run.meta.name),
        })
        .collect()
}

fn effects(run: &Runnable) -> Vec<String> {
    let mut out = Vec::new();
    if run.creates {
        out.push(format!("{} (new)", run.self_type.name));
    } else {
        out.push(format!(
            "{} self: attributes, if apply sets them",
            run.self_type.name
        ));
    }
    for target in run.targets {
        for mode in target.modes {
            let effect = match mode {
                Mode::Action { type_name, action } => {
                    format!("{type_name} {}: {action}", target.name)
                }
                Mode::Operation(nested) => format!(
                    "{} {}: {} (runs its check and apply there)",
                    nested.self_type.name, target.name, nested.meta.short
                ),
                Mode::Link(link) => format!("{} to {}: created", link.name, target.name),
                Mode::Unlink(link) => format!("{} to {}: removed", link.name, target.name),
                Mode::Read | Mode::Reference | Mode::Create => continue,
            };
            out.push(effect);
        }
    }
    out
}

/// The Cedar actions an execution asks for: the Operation, `<type>.create`
/// when it creates, and each permission its targets need.
pub(crate) fn actions(run: &Runnable, operation: &str) -> Vec<String> {
    let mut out = vec![operation.to_owned()];
    if run.creates {
        out.push(format!("{}.create", snake(run.self_type.name)));
    }
    for target in run.targets {
        let Some(ty) = target.type_name.map(snake) else {
            continue;
        };
        for mode in target.modes {
            let action = match mode {
                Mode::Read => format!("{ty}.read"),
                Mode::Reference | Mode::Create => format!("{ty}.reference"),
                Mode::Action { action, .. } => format!("{ty}.{action}"),
                Mode::Operation(nested) => nested.meta.name.to_owned(),
                Mode::Link(_) | Mode::Unlink(_) => continue,
            };
            if !out.contains(&action) {
                out.push(action);
            }
        }
    }
    out
}

pub(crate) fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// `base explain <type>.read`: who reads one Object, and its `GET` route.
// Refs: plan-leitura L1.
fn explain_read(
    action: &str,
    declarations: &Declarations,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
) -> Option<String> {
    let (meta, read) = declarations.types.iter().find_map(|meta| {
        meta.permissions
            .iter()
            .find(|p| p.name == "read" && p.full == action)
            .map(|p| (meta, p))
    })?;
    let group = read.group;
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(format!("read {action} on {}", meta.name));
    line(format!("  group: {group}"));
    let roles: Vec<&str> = catalog
        .roles
        .iter()
        .filter(|r| r.groups.contains(&group))
        .map(|r| r.name)
        .collect();
    line(format!("  roles with it: {}", list(&roles)));
    let grants: Vec<String> = catalog
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&group))
        .map(|l| format!("{} (on the subtree of its {})", l.name, l.from))
        .collect();
    line(format!("  grants of it: {}", list(&grants)));
    match meta.read_route {
        Some(route) => line(format!(
            "  route: GET /r/{{root}}{route} (no Idempotency-Key; never cached)"
        )),
        None => line("  route: none (add `expose: http(read)` to the type)".to_owned()),
    }
    line("  writes: nothing (a read-only transaction)".to_owned());
    line("  an agent: within its delegation; a Contact: only what is linked to it".to_owned());
    line("  refused, missing, of another type or root, malformed id: the same 404".to_owned());
    match policies {
        None => line("  root policies: not given (--policies <file>)".to_owned()),
        Some(policies) => {
            let naming = policies.naming(action);
            if naming.is_empty() {
                line("  root policies: none name it".to_owned());
            }
            for n in naming {
                let effect = if n.permit { "permit" } else { "forbid" };
                let reads: Vec<&str> = n.reads.iter().map(String::as_str).collect();
                line(format!(
                    "  root policy #{}: {effect}, reads {}",
                    n.index,
                    list(&reads)
                ));
            }
        }
    }
    Some(out)
}

/// `base explain <read model>` (or `<read model>.view`): who lists it, what
/// each row needs, its route, filters and ceilings.
// Refs: plan-leitura L2.
fn explain_list(
    name: &str,
    declarations: &Declarations,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
) -> Option<String> {
    let model = declarations.read_models.iter().find(|m| {
        let own = matches!(m.scope, ReadScope::Owner { view_own, .. } if view_own == name);
        m.name == name || m.view == name || own
    })?;
    if let ReadScope::Owner {
        link,
        owner_attr,
        own_group,
        view_own,
    } = model.scope
    {
        let owned = Owned {
            link,
            owner_attr,
            own_group,
            view_own,
        };
        return Some(explain_owned_list(
            model,
            &owned,
            declarations,
            catalog,
            policies,
        ));
    }
    if let ReadScope::Aggregate(aggregate) = model.scope {
        return Some(explain_aggregate(model, aggregate, catalog, policies));
    }
    let read = declarations
        .types
        .iter()
        .find(|t| t.path == model.on_path)?
        .permissions
        .iter()
        .find(|p| p.name == "read")?;
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(format!("read model {} on {}", model.name, model.on));
    line(format!(
        "  route: GET /r/{{root}}/views/{} (no Idempotency-Key; never cached)",
        model.name
    ));
    line(format!(
        "  calling it: {} (group {})",
        model.view, model.group
    ));
    let callers: Vec<String> = model.callers.iter().map(|k| format!("{k:?}")).collect();
    line(format!(
        "    callers: {}; agents: {}",
        callers.join(", "),
        if model.agents {
            "allow (within their delegation)"
        } else {
            "never"
        }
    ));
    line(format!(
        "  scope: read (each row also needs {}); order: {}",
        read.full,
        model.order.name()
    ));
    let roles: Vec<&str> = catalog
        .roles
        .iter()
        .filter(|r| r.groups.contains(&model.group))
        .map(|r| r.name)
        .collect();
    line(format!("    roles with it: {}", list(&roles)));
    let grants: Vec<String> = catalog
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&model.group))
        .map(|l| format!("{} (lists only the subtree of its {})", l.name, l.from))
        .collect();
    line(format!("    grants of it: {}", list(&grants)));
    line("    no chance of it anywhere: 403 before any Object, whatever is asked".to_owned());
    let read_grants: Vec<String> = catalog
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&read.group))
        .map(|l| format!("{} (rows under its {})", l.name, l.from))
        .collect();
    line(format!(
        "    grants of the rows' read: {}",
        list(&read_grants)
    ));
    line(format!(
        "  each row: {} and {} (group {}), Cedar row by row; with the view and no readable row, an empty list",
        model.view, read.full, read.group
    ));
    line(
        "  candidates: a role or a root permit, the whole type; a grant, its subtree (by path)"
            .to_owned(),
    );
    line(format!("  fields: {}", list(model.fields)));
    line(format!(
        "  filters (equality): {}",
        if model.filters.is_empty() {
            "none".to_owned()
        } else {
            model.filters.join(", ")
        }
    ));
    line(format!(
        "  a page: at most {} rows, {} examined; in {} order; an encrypted cursor (15 min); no total",
        model.max_page,
        model.max_scan,
        model.order.name()
    ));
    line("  writes: nothing (a read-only transaction)".to_owned());
    match policies {
        None => line("  root policies: not given (--policies <file>)".to_owned()),
        Some(policies) => {
            for action in [model.view, read.full] {
                for n in policies.naming(action) {
                    let effect = if n.permit { "permit" } else { "forbid" };
                    let reads: Vec<&str> = n.reads.iter().map(String::as_str).collect();
                    line(format!(
                        "  root policy #{}: {effect} {action}, reads {}",
                        n.index,
                        list(&reads)
                    ));
                }
            }
        }
    }
    Some(out)
}

/// `base explain` of a read model `scope: aggregate(...)`: who asks and over which scopes, what is asked, what hides a group,
/// the ceilings, what each query writes, and the residues it accepts.
fn explain_aggregate(
    model: &ReadModelMeta,
    aggregate: &AggregateMeta,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
) -> String {
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(format!(
        "read model {} on {} (aggregate)",
        model.name, model.on
    ));
    line(format!(
        "  route: GET /r/{{root}}/views/{}?by=<combo>&<dim>=<value> (no Idempotency-Key; never cached)",
        model.name
    ));
    line(format!(
        "  calling it: {} (group {})",
        model.view, model.group
    ));
    line(format!(
        "    callers: Person; agents: {}",
        if model.agents {
            "allow (with the group delegated; the Event names agent and person)"
        } else {
            "never"
        }
    ));
    line("    an agent for a role (no person behind it): 403".to_owned());
    let roles: Vec<&str> = catalog
        .roles
        .iter()
        .filter(|r| r.groups.contains(&model.group))
        .map(|r| r.name)
        .collect();
    line(format!(
        "  scopes: by a role, the whole root: {}",
        list(&roles)
    ));
    let grants: Vec<String> = catalog
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&model.group))
        .map(|l| l.name.to_owned())
        .collect();
    line(format!(
        "    without one, a block per grant on a {} (disjoint subtrees, never their union): {}",
        aggregate.scope_type,
        list(&grants)
    ));
    line("    no scope: 403 before anything is read, whatever is asked".to_owned());
    let dims: Vec<&str> = aggregate.dims.iter().map(|d| d.name()).collect();
    line(format!("  dimensions: {}", dims.join(", ")));
    let combos: Vec<String> = aggregate
        .combos
        .iter()
        .map(|c| format!("[{}]", c.join(", ")))
        .collect();
    line(format!(
        "  combos (`by`, any order; empty: the grand total): {}",
        combos.join(" ")
    ));
    line("    filters: equality on the combo's dimensions; anything else, the same 400".to_owned());
    let measures: Vec<String> = aggregate
        .measures
        .iter()
        .map(|m| match m {
            AggMeasure::Count => "count (rows)".to_owned(),
            AggMeasure::Sum(attr) => format!("sum({attr})"),
        })
        .collect();
    line(format!("  measures: {}", measures.join(", ")));
    line(format!(
        "  subject: {} (one per row; none, two from old data, or removed within the grace with none put back: the row counts for nothing)",
        aggregate.subject
    ));
    let dominance = match aggregate.dominance {
        Dominance::Percent(p) => {
            format!("one subject past {p}% of the count or of a sum (of absolute values)")
        }
        Dominance::Accepted => "dominance accepted (no check)".to_owned(),
    };
    line(format!(
        "  a group hides with: fewer than {} distinct subjects besides whoever asks; {dominance}, whoever asks left out",
        aggregate.k
    ));
    let grace = match aggregate.grace_secs % 86_400 {
        0 => format!("{}d", aggregate.grace_secs / 86_400),
        _ => format!("{}s", aggregate.grace_secs),
    };
    line(format!(
        "  grace: {grace}; a change of a dimension, a summed value, the subject, an access attribute or a cedar_attr Link counts after it (a new row one creates as one's own, at once; in someone else's name, after it)"
    ));
    line(format!(
        "  ceilings: {} groups (then truncated: true), {} rows a scope, {MAX_AGG_SCOPES_PER_QUERY} scopes and {MAX_AGG_ROWS_CEILING} rows a query (then 422 aggregate_too_large), {} queries a person an hour (then 429)",
        aggregate.max_groups, aggregate.max_rows, MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR
    ));
    line(format!(
        "  rows a root forbid on the type's read denies, now or as they were before the grace: left out, Cedar row by row (rows it sees alike share one evaluation; past {MAX_AGG_FORBID_EVALUATIONS}, 422); a row sealed within the grace hides its whole scope (no group, in every combo: groups [], truncated false) until the grace passes; past {MAX_AGG_LINK_CHANGES} cedar_attr Link changes within the grace to undo, 422"
    ));
    line("  sums: exact (128 bits; past them, 422 aggregate_too_large)".to_owned());
    line(format!(
        "  writes: one Event {AGGREGATE_EVENT} per accepted query, 422 and the first 429 of an hour, and the hourly counter"
    ));
    line(format!(
        "  residues: {}; a new row of one's own counts at once; grace delays a change, never erases it (two queries across its end tell the row apart); a scope emptied by a sealing tells a row of it was sealed, and whoever may seal may keep a scope hidden; a root policy edited and the asker's own roles or agent count at once; a 422 tells a scope is large (or how varied its rows are to a forbid); each query writes an Event (never poll)",
        if aggregate.differencing {
            "subtracting combos may reveal a hidden group (differencing: accepted)"
        } else {
            "one combo, no subtraction"
        }
    ));
    let read = format!("{}.read", snake(model.on));
    match policies {
        None => line("  root policies: not given (--policies <file>)".to_owned()),
        Some(policies) => {
            if policies.forbid_names(&read) {
                line(format!(
                    "  a root forbid names {read}: rows pass Cedar one by one"
                ));
            }
            for n in policies.naming(model.view) {
                line(format!(
                    "  root policy #{}: forbid {} (on the whole action)",
                    n.index, model.view
                ));
            }
        }
    }
    out
}

/// The owner side of a read model `scope: owner(<Link>)`.
struct Owned {
    link: &'static str,
    owner_attr: &'static str,
    own_group: &'static str,
    view_own: &'static str,
}

/// `base explain` of a read model `scope: owner(<Link>)`:
/// its two actions, who reaches each, what each row needs, who may move
/// the owner, and its route, filters and ceilings.
// Refs: plan-leitura L3.
fn explain_owned_list(
    model: &ReadModelMeta,
    owned: &Owned,
    declarations: &Declarations,
    catalog: &Catalog,
    policies: Option<&RootPolicies>,
) -> String {
    let read = declarations
        .types
        .iter()
        .find(|t| t.path == model.on_path)
        .and_then(|t| t.permissions.iter().find(|p| p.name == "read"))
        .map(|p| p.full);
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(format!("read model {} on {}", model.name, model.on));
    line(format!(
        "  route: GET /r/{{root}}/views/{} (no Idempotency-Key; never cached)",
        model.name
    ));
    line(format!(
        "  calling it: {} (group {}) or {} (group {})",
        owned.view_own, owned.own_group, model.view, model.group
    ));
    let callers: Vec<String> = model.callers.iter().map(|k| format!("{k:?}")).collect();
    line(format!(
        "    callers: {}; agents: {}",
        callers.join(", "),
        if model.agents {
            "allow (within their delegation)"
        } else {
            "never"
        }
    ));
    line(format!(
        "  scope: owner({}), the owner in `{}`; order: {}",
        owned.link,
        owned.owner_attr,
        model.order.name()
    ));
    let with = |group: &str| -> Vec<&str> {
        catalog
            .roles
            .iter()
            .filter(|r| r.groups.contains(&group))
            .map(|r| r.name)
            .collect()
    };
    line(format!(
        "    the owner, by {}: roles {}",
        owned.own_group,
        list(&with(owned.own_group))
    ));
    let grants: Vec<String> = catalog
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&model.group))
        .map(|l| format!("{} (only the subtree of its {})", l.name, l.from))
        .collect();
    line(format!(
        "    a manager, by {}: roles {}; grants {}",
        model.group,
        list(&with(model.group)),
        list(&grants)
    ));
    let both: Vec<&str> = catalog
        .roles
        .iter()
        .filter(|r| r.groups.contains(&owned.own_group) && r.groups.contains(&model.group))
        .map(|r| r.name)
        .collect();
    if !both.is_empty() {
        line(format!(
            "    roles with both groups: {} (they see the whole root by {})",
            list(&both),
            model.group
        ));
    }
    line("    no chance of either anywhere: 403 before any Object, whatever is asked".to_owned());
    let forbids = match read {
        Some(read) => format!("and no forbid on {read} (its permits never show a row here)"),
        None => format!("(`{}` declares no read: no forbid of it applies)", model.on),
    };
    line(format!(
        "  each row: (its owner and {}) or {}, {forbids}, Cedar row by row",
        owned.view_own, model.view
    ));
    line(
        "  candidates: rows the caller owns; a role, the whole type; a grant, its subtree (by path)"
            .to_owned(),
    );
    // Every owner read model over the same Link adds its manager group.
    let mut managers: Vec<&str> = catalog
        .owned_views
        .iter()
        .filter(|o| o.on == model.on && o.owner_attr == owned.owner_attr)
        .filter_map(|o| {
            declarations
                .read_models
                .iter()
                .find(|m| m.view == o.view)
                .map(|m| m.group)
        })
        .collect();
    managers.sort_unstable();
    managers.dedup();
    let unlocked = match policies.map(|p| {
        Authorizer::new(catalog.clone())
            .ok()
            .and_then(|a| a.gift_groups(&Gift::CedarAttr(owned.owner_attr), p).ok())
    }) {
        None => format!(
            "the groups root policies unlock through `{}` (pass --policies to list them)",
            owned.owner_attr
        ),
        Some(Some(groups)) if groups.is_empty() => format!(
            "no group the root policies unlock through `{}`",
            owned.owner_attr
        ),
        Some(Some(groups)) => format!(
            "{} (unlocked through `{}` by the root policies)",
            list(&groups.iter().collect::<Vec<_>>()),
            owned.owner_attr
        ),
        Some(None) => "every group (the policies did not load)".to_owned(),
    };
    line(format!(
        "  moving the owner ({}): oneself, only on an Object being created; otherwise, held on that Object (role or grant): {}; and {unlocked}",
        owned.link,
        list(&managers),
    ));
    line(format!("  fields: {}", list(model.fields)));
    line(format!(
        "  filters (equality): {}",
        if model.filters.is_empty() {
            "none".to_owned()
        } else {
            model.filters.join(", ")
        }
    ));
    line(format!(
        "  a page: at most {} rows, {} examined; in {} order; an encrypted cursor (15 min); no total",
        model.max_page,
        model.max_scan,
        model.order.name()
    ));
    line("  writes: nothing (a read-only transaction)".to_owned());
    match policies {
        None => line("  root policies: not given (--policies <file>)".to_owned()),
        Some(policies) => {
            for action in [Some(owned.view_own), Some(model.view), read]
                .into_iter()
                .flatten()
            {
                for n in policies.naming(action) {
                    let effect = if n.permit { "permit" } else { "forbid" };
                    let reads: Vec<&str> = n.reads.iter().map(String::as_str).collect();
                    line(format!(
                        "  root policy #{}: {effect} {action}, reads {}",
                        n.index,
                        list(&reads)
                    ));
                }
            }
        }
    }
    out
}

/// What `agents:` means for an Operation (plan 0.4): `never`, `allowed`
/// (refused at run time when it writes an `access` attribute), or `confirm`
/// with what makes it need a person.
fn agents_line(meta: &OperationMeta, agents: Agents) -> String {
    match agents {
        Agents::Never => "never".to_owned(),
        // `agents: allow` compiles with an `access` write, its own or a
        // nested one's, and is refused at run time (plan 0.4, until C4).
        Agents::Allow => match (meta.writes_access.first().copied(), meta.agent_structural) {
            (Some(attr), _) | (None, Some(Structural::Access { attr, .. })) => format!(
                "refused at run time (writes access `{attr}`; agents do not write access in this release)"
            ),
            (None, Some(Structural::Nested(op))) => format!(
                "refused at run time (writes access through `{op}`; agents do not write access in this release)"
            ),
            (None, Some(Structural::Link(_)) | None) => "allowed".to_owned(),
        },
        Agents::Confirm => {
            let why = match meta.agent_structural {
                Some(Structural::Link(link)) => {
                    let removes = meta
                        .link_views
                        .iter()
                        .any(|l| l.name == link && meta.unlinks.contains(&l.path));
                    let verb = if removes { "removes" } else { "creates" };
                    format!("{verb} structural Link `{link}`")
                }
                Some(Structural::Access { attr, .. }) => format!("writes access `{attr}`"),
                Some(Structural::Nested(op)) => format!("writes through `{op}`"),
                None => "a person confirms each call".to_owned(),
            };
            format!("confirm — 202 on the call ({why})")
        }
    }
}
