//! `Executor::aggregate`: a read model `scope: aggregate(...)`
//! (plan-leitura L4), whole in this file.
//!
//! In order: who may ask (403 before anything is read), what is asked (the
//! same 400 for anything malformed), the use ceiling (429), then per scope
//! the rows (422 past `max_rows`), their values as they were `grace` ago
//! where they changed since, the groups, the suppression and the
//! truncation. Every accepted query, and the first refused by the ceiling
//! in its hour, writes one Event; the answer leaves after the commit.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::authz::{self, Decision, Request};
use aprumo::catalog::LinkKind;
use aprumo::decl::{
    AggDim, AggMeasure, AggregateMeta, Dominance, Granularity, MAX_AGG_FORBID_EVALUATIONS,
    MAX_AGG_ROWS_CEILING, MAX_AGG_SCOPES_PER_QUERY, MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR,
    ReadModelMeta, ReadScope, TypeMeta, ValueType,
};
use aprumo::event::Origin;
use aprumo::id::RootId;
use aprumo::money::REACHABLE;
use aprumo::principal::PrincipalKind;
use aprumo::wire::MAX_JSON_INT;
use serde_json::Value as Json;
use tokio_postgres::{Client, Transaction};

use super::{Authority, Caller, ExecError, Executor, human_behind, same_root, snake};
use crate::{begin_root, chain, parse_uuid, roles, uuid_text};

/// The Event every accepted query writes.
pub const AGGREGATE_EVENT: &str = "aprumo.aggregate.queried";

/// One aggregate's answer: a block per scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aggregated {
    /// The blocks, the root's alone or one per grant (by Object id).
    pub scopes: Vec<ScopeBlock>,
}

/// Where a block's rows come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AggScope {
    /// The whole root (the group by a role).
    Root,
    /// The subtree of the Object a grant was given on.
    Object(u128),
}

/// The groups of one scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeBlock {
    /// The scope.
    pub scope: AggScope,
    /// The groups that survived suppression, in the order of their
    /// dimensions, at most `max_groups`.
    pub groups: Vec<AggGroup>,
    /// More groups survived than `max_groups`.
    pub truncated: bool,
}

/// One group: its dimensions and its measures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AggGroup {
    /// The combo's dimensions, by canonical name.
    pub dims: Vec<(&'static str, DimValue)>,
    /// The measures, by canonical name (`count`, `sum(total)`).
    pub measures: Vec<(String, Measured)>,
}

/// The value of a dimension in a group.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DimValue {
    /// No value.
    Null,
    /// A `Bool`.
    Bool(bool),
    /// An `Int`.
    Int(i64),
    /// A `Text`.
    Text(String),
    /// A period of `created(...)`: `AAAA`, `AAAA-MM` or `AAAA-MM-DD`.
    Period(String),
}

/// A measure of a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Measured {
    /// `count`: rows.
    Count(u64),
    /// `sum` of an `Int` or a `Qty`.
    Sum(i128),
    /// `sum` of a `Money` in a fixed currency, in minor units.
    Money {
        /// Minor units.
        minor: i128,
        /// ISO code.
        currency: &'static str,
    },
}

/// How a query ended, as its Event says.
#[derive(Clone, Copy)]
enum Outcome {
    Ok,
    TooLarge,
    RateLimited,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::TooLarge => "too_large",
            Self::RateLimited => "rate_limited",
        }
    }
}

/// One row as it counts: its subject and its values, `grace` ago where
/// they changed since.
struct Row {
    subject: u128,
    dims: Vec<DimValue>,
    sums: Vec<i128>,
}

/// The values of a row sealed within the grace, per dimension (in the
/// order of `dims`): a group whose key falls in all of them is hidden.
type Hidden = Vec<BTreeSet<DimValue>>;

/// A scope the caller reaches, with the path its rows sit under.
struct Reached {
    scope: AggScope,
    path: Option<String>,
}

impl Executor {
    /// Read model `read_model` (`scope: aggregate(...)`) as `caller`, by
    /// combo `by` (canonical names, any order; empty: the grand total) and
    /// equality `filters` on the combo's dimensions.
    ///
    /// - `Denied`: no person behind the caller, an agent without the group
    ///   delegated, or no scope (the group by a role: the root; by a grant:
    ///   that subtree), before anything else is read.
    /// - `BadFilter`: `by` not a declared combo, repeated, or a filter on a
    ///   dimension outside it or malformed (the same 400 for all).
    /// - `RateLimited`: past [`MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR`]
    ///   for the person (with its agents) in the hour.
    /// - `AggregateTooLarge`: a scope with more than `max_rows` rows, more
    ///   than `MAX_AGG_SCOPES_PER_QUERY` scopes, more than
    ///   `MAX_AGG_ROWS_CEILING` rows or `MAX_AGG_FORBID_EVALUATIONS` Cedar
    ///   evaluations across the scopes, or a shown sum past 128 bits.
    /// - `StoredValue`: a summed or grouped value that does not read.
    pub async fn aggregate(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        read_model: &str,
        by: &[String],
        filters: &[(String, String)],
    ) -> Result<Aggregated, ExecError> {
        same_root(root, caller)?;
        let Some((model, aggregate)) =
            self.declarations
                .read_models
                .iter()
                .find_map(|m| match m.scope {
                    ReadScope::Aggregate(a) if m.name == read_model => Some((m, a)),
                    _ => None,
                })
        else {
            return Err(ExecError::NotFound);
        };
        let Some(meta) = self.type_meta(model.on) else {
            return Err(ExecError::NotFound);
        };
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        let policies = self.policies(&tx, root).await?;
        let authority = self.authority(&tx, root, caller).await?;

        // 1. Who: a person, or an agent acting for one with the group
        //    delegated; then its scopes, each allowed by Cedar.
        let person_behind = match caller.actor.principal.kind {
            PrincipalKind::Person => true,
            PrincipalKind::Agent => authority.agent.is_some() && model.agents,
            _ => false,
        };
        if !person_behind || !model.callers.contains(&PrincipalKind::Person) {
            return Err(ExecError::Denied);
        }
        let delegated = authority
            .delegated
            .as_ref()
            .is_none_or(|groups| groups.contains(model.group));
        if !delegated {
            return Err(ExecError::Denied);
        }
        let reached = self
            .scopes(&tx, root, &authority, &policies, meta, model, aggregate)
            .await?;
        if reached.is_empty() {
            return Err(ExecError::Denied);
        }

        // 2. What: the combo and the filters.
        let combo = combo_of(aggregate, by)?;
        let filters = filters_of(meta, aggregate, &combo, filters)?;

        // 3. The ceiling of use, for the person (its agents count with it).
        let person = human_behind(caller.actor);
        let queries: i32 = tx
            .query_one(
                "INSERT INTO aprumo.aggregate_queries (root, person, window_start, queries)
                 VALUES ($1::text::uuid, $2::text::uuid, date_trunc('hour', statement_timestamp()), 1)
                 ON CONFLICT (root, person, window_start)
                 DO UPDATE SET queries = aprumo.aggregate_queries.queries + 1
                 RETURNING queries",
                &[&uuid_text(root.raw()), &uuid_text(person.id)],
            )
            .await?
            .try_get(0)?;
        let ceiling = i32::try_from(MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR).unwrap_or(i32::MAX);
        if queries > ceiling {
            // Only the first refusal of the hour writes (with the counter).
            if queries == ceiling.saturating_add(1) {
                let event = event(model, &combo, &reached, &filters, Outcome::RateLimited);
                chain::append(&tx, root, draft(caller, event)).await?;
                tx.commit().await?;
            }
            return Err(ExecError::RateLimited);
        }

        // 4. Each scope's groups; past the most scopes a query answers,
        //    the same 422 (nothing read yet).
        if reached.len() > MAX_AGG_SCOPES_PER_QUERY {
            let event = event(model, &combo, &reached, &filters, Outcome::TooLarge);
            chain::append(&tx, root, draft(caller, event)).await?;
            tx.commit().await?;
            return Err(ExecError::AggregateTooLarge);
        }
        let read = format!("{}.read", snake(meta.name));
        let row_forbids = policies.forbid_names(&read);
        let mut scopes = Vec::with_capacity(reached.len());
        // Rows fetched and Cedar evaluations across every scope of the
        // query: the ceilings hold for the query, not only for each scope.
        let mut spent = Spent::default();
        for scope in &reached {
            let rows = self
                .rows(
                    &tx,
                    root,
                    caller,
                    &authority,
                    &policies,
                    meta,
                    model,
                    aggregate,
                    scope,
                    row_forbids,
                    &mut spent,
                )
                .await?;
            let Some((rows, hidden)) = rows else {
                let event = event(model, &combo, &reached, &filters, Outcome::TooLarge);
                chain::append(&tx, root, draft(caller, event)).await?;
                tx.commit().await?;
                return Err(ExecError::AggregateTooLarge);
            };
            let Some(block) = block(
                meta,
                scope.scope,
                aggregate,
                &combo,
                &filters,
                &rows,
                &hidden,
                person.id,
            ) else {
                let event = event(model, &combo, &reached, &filters, Outcome::TooLarge);
                chain::append(&tx, root, draft(caller, event)).await?;
                tx.commit().await?;
                return Err(ExecError::AggregateTooLarge);
            };
            scopes.push(block);
        }

        // 5. The Event, then the answer (after the commit).
        let event = event(model, &combo, &reached, &filters, Outcome::Ok);
        chain::append(&tx, root, draft(caller, event)).await?;
        tx.commit().await?;
        Ok(Aggregated { scopes })
    }

    /// The scopes the caller reaches: the root, by a role that holds the
    /// group; otherwise one per Object a grant of the group was given on
    /// (all of `scope_type`, so disjoint). Each passes Cedar once, on an
    /// entity of the type with its `access` attributes at their `init`:
    /// a policy on an aggregate's `view` never looks at the resource
    /// (`PolicyError::ResourceForbidOnAggregate`), so no row's values
    /// could change the answer.
    #[allow(clippy::too_many_arguments)]
    async fn scopes(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        authority: &Authority,
        policies: &authz::RootPolicies,
        meta: &'static TypeMeta,
        model: &ReadModelMeta,
        aggregate: &AggregateMeta,
    ) -> Result<Vec<Reached>, ExecError> {
        let by_role = authority
            .roles
            .iter()
            .any(|r| self.catalog.groups_of_role(r).contains(&model.group));
        let mut candidates = Vec::new();
        if by_role {
            candidates.push((AggScope::Root, None, root.raw()));
        } else {
            let grant_links: Vec<&str> = self
                .declarations
                .links
                .iter()
                .filter(|l| l.kind == LinkKind::Grant && l.grants.contains(&model.group))
                .map(|l| l.name)
                .collect();
            let rows = tx
                .query(
                    "SELECT DISTINCT o.id::text, o.path::text FROM aprumo.links l
                     JOIN aprumo.objects o ON o.root = l.root AND o.id = l.from_id
                     WHERE l.root = $1::text::uuid AND l.to_id = $2::text::uuid
                       AND l.type = ANY($3::text[]) AND o.type = $4",
                    &[
                        &uuid_text(root.raw()),
                        &uuid_text(authority.holder.id),
                        &grant_links,
                        &aggregate.scope_type,
                    ],
                )
                .await?;
            for row in &rows {
                let Some(id) = parse_uuid(&row.try_get::<_, String>(0)?) else {
                    continue;
                };
                candidates.push((AggScope::Object(id), Some(row.try_get::<_, String>(1)?), id));
            }
            candidates.sort_by_key(|(scope, _, _)| *scope);
        }
        let mut reached = Vec::new();
        for (scope, path, id) in candidates {
            let grants = match scope {
                AggScope::Root => Vec::new(),
                AggScope::Object(at) => vec![authz::Held {
                    group: model.group.to_owned(),
                    at,
                }],
            };
            let request = Request {
                caller: authz::Caller {
                    principal: authority.holder,
                    root,
                    roles: authority.roles.clone(),
                    delegated: authority.delegated.clone(),
                },
                operation: model.view.to_owned(),
                target: authz::Target {
                    type_name: model.on.to_owned(),
                    id,
                    root,
                    attrs: access_at_init(meta)?,
                    contacts: BTreeSet::new(),
                    grants,
                },
                context: BTreeMap::new(),
            };
            if !matches!(
                self.authorizer.authorize(&request, policies),
                Decision::Allow(_)
            ) {
                continue;
            }
            // An agent: also as itself, against every forbid (base and root).
            if let Some(agent) = authority.agent {
                let as_agent = Request {
                    caller: authz::Caller {
                        principal: agent,
                        root,
                        roles: Vec::new(),
                        delegated: None,
                    },
                    // As in `allows`: the agent, as itself, holds no grant.
                    target: authz::Target {
                        grants: Vec::new(),
                        ..request.target
                    },
                    ..request
                };
                // An evaluation error counts as forbidden (D-0021).
                if self.authorizer.forbidden_for_agent(&as_agent, policies) {
                    continue;
                }
            }
            reached.push(Reached { scope, path });
        }
        Ok(reached)
    }

    /// The rows of one scope as they count (`None`: past `max_rows`, or past
    /// a ceiling of the query, `spent` counting across scopes).
    /// A row without an effective subject counts for nothing; one a root
    /// `forbid` on `<type>.read` denies counts for nothing either.
    #[allow(clippy::too_many_arguments)]
    async fn rows(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        caller: Caller,
        authority: &Authority,
        policies: &authz::RootPolicies,
        meta: &'static TypeMeta,
        model: &ReadModelMeta,
        aggregate: &AggregateMeta,
        scope: &Reached,
        row_forbids: bool,
        spent: &mut Spent,
    ) -> Result<Option<(Vec<Row>, Vec<Hidden>)>, ExecError> {
        // Only what counts, as text: each attribute dimension, each summed
        // attribute (a Money's minor units), the subject Links, and the
        // whole row only when a forbid must see it.
        let dim_attrs: Vec<&'static str> = aggregate
            .dims
            .iter()
            .filter_map(|d| match d {
                AggDim::Attr(a) => Some(*a),
                AggDim::Created(_) => None,
            })
            .collect();
        let sum_attrs: Vec<&str> = aggregate
            .measures
            .iter()
            .filter_map(|m| match m {
                AggMeasure::Sum(a) => Some(*a),
                AggMeasure::Count => None,
            })
            .collect();
        let limit = i64::from(aggregate.max_rows) + 1;
        let not_access: Vec<&str> = meta
            .attrs
            .iter()
            .filter(|a| !a.access)
            .map(|a| a.name)
            .collect();
        // One column per attribute (its name a parameter), so each value
        // comes as text without decoding arrays: columns 0 id, 1 the row's
        // `access` attributes (only for a forbid: the rest is removed, $5),
        // then the dimensions, then the sums. Every query names the root
        // ($6 here) besides RLS, as the rest of the executor does.
        let root_text = uuid_text(root.raw());
        let mut columns = Vec::new();
        let mut next = 7;
        for _ in &dim_attrs {
            columns.push(format!("o.attrs ->> ${next}"));
            next += 1;
        }
        for _ in &sum_attrs {
            columns.push(format!(
                "coalesce(o.attrs -> ${next} ->> 'minor', o.attrs ->> ${next})"
            ));
            next += 1;
        }
        let sql = format!(
            "SELECT o.id::text, CASE WHEN $4 THEN (o.attrs - $5::text[])::text END{}
             FROM aprumo.objects o
             WHERE o.root = $6::text::uuid AND o.type = $1
               AND ($2::text IS NULL OR o.path OPERATOR(aprumo.<@) $2::text::aprumo.ltree)
             LIMIT $3",
            columns.iter().map(|c| format!(", {c}")).collect::<String>()
        );
        let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![
            &model.on,
            &scope.path,
            &limit,
            &row_forbids,
            &not_access,
            &root_text,
        ];
        for attr in dim_attrs.iter().chain(&sum_attrs) {
            params.push(attr);
        }
        let fetched = tx.query(&sql, &params).await?;
        spent.rows += fetched.len();
        if fetched.len() > aggregate.max_rows as usize || spent.rows > MAX_AGG_ROWS_CEILING as usize
        {
            return Ok(None);
        }
        let ids: Vec<&str> = fetched
            .iter()
            .map(|row| row.try_get::<_, &str>(0))
            .collect::<Result<_, _>>()?;
        // The Links before the record of changes (READ COMMITTED: each
        // query its own snapshot): a Link and the record of its change
        // commit together, so a Link seen here has its record seen below;
        // read the other way, a change between the two would count at once.
        // The subject Links of the rows, by the index (no join: a join's
        // plan follows statistics, and stale ones made it a scan per row).
        // A forbid also looks at the type's `cedar_attr` Links (the subject
        // is one): then all are read at once, never one query per row.
        let cedar_links = match row_forbids {
            true => self.cedar_links_of(tx, &root_text, meta, &ids).await?,
            false => BTreeMap::new(),
        };
        let mut owners_of: BTreeMap<u128, Vec<u128>> = BTreeMap::new();
        if row_forbids {
            for (from, links) in &cedar_links {
                let owners = links
                    .iter()
                    .filter(|(name, _)| name == aggregate.subject)
                    .map(|(_, to)| *to);
                owners_of.entry(*from).or_default().extend(owners);
            }
        } else {
            let links = tx
                .query(
                    "SELECT from_id::text, to_id::text FROM aprumo.links
                     WHERE root = $3::text::uuid AND type = $1
                       AND from_id = ANY($2::text[]::uuid[])",
                    &[&aggregate.subject, &ids, &root_text],
                )
                .await?;
            for link in &links {
                let (Some(from), Some(to)) = (
                    parse_uuid(link.try_get::<_, &str>(0)?),
                    parse_uuid(link.try_get::<_, &str>(1)?),
                ) else {
                    continue;
                };
                owners_of.entry(from).or_default().push(to);
            }
        }
        // What changed within `grace`: the oldest change of each attribute
        // of each row gives its value then.
        // Only of the rows fetched (at most `max_rows`); at one instant, a
        // removal (it has the old value) before a creation.
        // Summed values too, and, for a forbid, the `access` attributes
        // (D-0030).
        let access_attrs: Vec<&str> = match row_forbids {
            true => meta
                .attrs
                .iter()
                .filter(|a| a.access)
                .map(|a| a.name)
                .collect(),
            false => Vec::new(),
        };
        let mut watched = dim_attrs.clone();
        watched.extend(sum_attrs.iter().copied());
        watched.extend(access_attrs.iter().copied());
        watched.push(aggregate.subject);
        let grace = i64::try_from(aggregate.grace_secs).unwrap_or(i64::MAX);
        let changes = tx
            .query(
                "SELECT DISTINCT ON (object_id, attr) object_id::text, attr, old_value
                 FROM aprumo.dimension_changes
                 WHERE root = $4::text::uuid AND attr = ANY($1::text[])
                   AND object_id = ANY($3::text[]::uuid[])
                   AND changed_at > statement_timestamp() - make_interval(secs => $2::bigint)
                 ORDER BY object_id, attr, changed_at, old_value IS NULL",
                &[&watched, &grace, &ids, &root_text],
            )
            .await?;
        // For a forbid, every change of a `cedar_attr` Link within `grace`,
        // newest first: undone from the Links of now, they give the Links
        // of then (D-0030).
        let mut link_history: BTreeMap<u128, Vec<(String, Option<u128>, Option<u128>)>> =
            BTreeMap::new();
        if row_forbids {
            let names: Vec<&str> = self
                .catalog
                .links
                .iter()
                .filter(|l| l.from == meta.name && l.cedar_attr.is_some())
                .map(|l| l.name)
                .collect();
            let history = tx
                .query(
                    "SELECT object_id::text, attr, old_value, new_value
                     FROM aprumo.dimension_changes
                     WHERE root = $4::text::uuid AND attr = ANY($1::text[])
                       AND object_id = ANY($3::text[]::uuid[])
                       AND changed_at > statement_timestamp() - make_interval(secs => $2::bigint)
                     ORDER BY object_id, changed_at DESC, old_value IS NOT NULL",
                    &[&names, &grace, &ids, &root_text],
                )
                .await?;
            for change in &history {
                let Some(id) = parse_uuid(&change.try_get::<_, String>(0)?) else {
                    continue;
                };
                let end = |json: Option<Json>| {
                    json.as_ref()
                        .and_then(json_text)
                        .as_deref()
                        .and_then(parse_uuid)
                };
                link_history.entry(id).or_default().push((
                    change.try_get(1)?,
                    end(change.try_get(2)?),
                    end(change.try_get(3)?),
                ));
            }
        }
        // The caller as Cedar sees it on `<type>.read` (the person behind an
        // agent, with the agent's delegation), and the agent as itself:
        // built once for every row.
        let read = format!("{}.read", snake(meta.name));
        let mut row_scope = super::Scope {
            tx,
            root,
            caller: authz::Caller {
                principal: if authority.agent.is_some() {
                    authority.holder
                } else {
                    caller.actor.principal
                },
                root,
                roles: authority.roles.clone(),
                delegated: authority.delegated.clone(),
            },
            agent: authority.agent,
            policies: policies.clone(),
            held: BTreeMap::new(),
            cedar_links,
        };
        let as_agent = authority.agent.map(|agent| authz::Caller {
            principal: agent,
            root,
            roles: Vec::new(),
            delegated: None,
        });
        let mut checks = match row_forbids {
            true => Some((
                self.authorizer
                    .forbid_checks(&row_scope.caller, &read, policies),
                as_agent
                    .as_ref()
                    .map(|a| self.authorizer.forbid_checks(a, &read, policies)),
            )),
            false => None,
        };
        // Per row: (attribute, its value then).
        let mut then: BTreeMap<u128, Vec<(String, Option<Json>)>> = BTreeMap::new();
        for change in &changes {
            let Some(id) = parse_uuid(&change.try_get::<_, String>(0)?) else {
                continue;
            };
            let old: Option<Json> = change.try_get(2)?;
            then.entry(id).or_default().push((change.try_get(1)?, old));
        }
        let dim_types: Vec<Option<ValueType>> =
            dim_attrs.iter().map(|a| attr_type(meta, a)).collect();
        let first_sum = 2 + dim_attrs.len();
        let mut periods = Periods::default();
        let mut alike: BTreeMap<String, bool> = BTreeMap::new();
        let mut rows = Vec::with_capacity(fetched.len());
        // Rows sealed within the grace, with their values then.
        let mut sealed: Vec<(u128, Vec<DimValue>)> = Vec::new();
        for row in &fetched {
            let Some(id) = parse_uuid(row.try_get::<_, &str>(0)?) else {
                continue;
            };
            let owners = owners_of.get(&id).map_or(&[][..], Vec::as_slice);
            let changed = then.get(&id);
            let old_of = |attr: &str| -> Option<Option<String>> {
                changed?
                    .iter()
                    .find(|(a, _)| a == attr)
                    .map(|(_, old)| old.as_ref().and_then(json_text))
            };
            // The subject: one owner (two, from old data, count as none),
            // or its value `grace` ago, also when removed since and none
            // put back (D-0030).
            let subject = match (old_of(aggregate.subject), owners) {
                (Some(old), _) => old.as_deref().and_then(parse_uuid),
                (None, [one]) => Some(*one),
                (None, _) => None,
            };
            let Some(subject) = subject else {
                continue;
            };
            // Sealed within the grace (D-0030): forbidden now, not then.
            let mut sealed_lately = false;
            if let Some((as_caller, as_agent)) = &mut checks {
                // What a forbid reads that changed within the grace: its
                // `access` attributes then, and whether a `cedar_attr` Link
                // changed.
                let access_then: Vec<(&str, Json)> = access_attrs
                    .iter()
                    .filter_map(|attr| {
                        changed?
                            .iter()
                            .find(|(a, _)| a == attr)
                            .map(|(_, old)| (*attr, old.clone().unwrap_or(Json::Null)))
                    })
                    .collect();
                let links_moved = link_history.get(&id);
                let moved = !access_then.is_empty() || links_moved.is_some();
                // Rows alike to Cedar (the same `access` attributes, as
                // canonical jsonb text, and `cedar_attr` Links) share one
                // answer, unless a forbid names an Object of the type or
                // the row changed what a forbid reads within the grace. This
                // key skips building the request; `ForbidChecks` keeps its
                // own on what the request holds (it serves any caller).
                let access: Option<&str> = row.try_get(1)?;
                let named = as_caller.as_ref().is_none_or(|c| c.names_type(meta.name));
                let key = (!named && !moved).then(|| {
                    format!(
                        "{}{:?}",
                        access.unwrap_or(""),
                        row_scope.cedar_links.get(&id)
                    )
                });
                let known = key.as_ref().and_then(|k| alike.get(k)).copied();
                let forbidden = match known {
                    Some(answer) => answer,
                    None => {
                        self.row_forbidden(
                            &row_scope,
                            &read,
                            meta,
                            id,
                            access,
                            &[],
                            as_caller,
                            as_agent,
                        )
                        .await?
                    }
                };
                if let Some(key) = key {
                    alike.insert(key, forbidden);
                }
                // The row as it was `grace` ago: its `access` attributes
                // then and its Links then (those of now, with each change
                // since undone, newest first).
                let forbidden_then = match moved {
                    false => forbidden,
                    true => {
                        let mut links = row_scope.cedar_links.get(&id).cloned().unwrap_or_default();
                        for (name, old, new) in links_moved.into_iter().flatten() {
                            let undone = new.and_then(|to| {
                                links.iter().position(|(n, t)| n == name && *t == to)
                            });
                            if let Some(at) = undone {
                                links.remove(at);
                            }
                            if let Some(to) = old {
                                links.push((name.clone(), *to));
                            }
                        }
                        links.sort();
                        let now = row_scope.cedar_links.insert(id, links);
                        let answer = self
                            .row_forbidden(
                                &row_scope,
                                &read,
                                meta,
                                id,
                                access,
                                &access_then,
                                as_caller,
                                as_agent,
                            )
                            .await;
                        match now {
                            Some(links) => row_scope.cedar_links.insert(id, links),
                            None => row_scope.cedar_links.remove(&id),
                        };
                        answer?
                    }
                };
                // Rows Cedar sees apart, past the ceiling: the same 422.
                let evaluations = as_caller.as_ref().map_or(0, |c| c.evaluations())
                    + as_agent
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map_or(0, |c| c.evaluations());
                if spent.evaluations + evaluations > MAX_AGG_FORBID_EVALUATIONS {
                    return Ok(None);
                }
                // Forbidden then (unsealed within the grace, or still
                // sealed): out. Forbidden now only: it never counts, and its
                // groups are hidden below.
                if forbidden_then {
                    continue;
                }
                sealed_lately = forbidden;
            }
            let mut position = 0;
            let mut dims = Vec::with_capacity(aggregate.dims.len());
            for dim in aggregate.dims {
                let AggDim::Attr(attr) = dim else {
                    if let AggDim::Created(g) = dim {
                        dims.push(DimValue::Period(periods.of(id, *g)));
                    }
                    continue;
                };
                let text = match old_of(attr) {
                    Some(old) => old,
                    None => row
                        .try_get::<_, Option<&str>>(2 + position)?
                        .map(str::to_owned),
                };
                // A value that does not read is an error, never `null`.
                let value = dim_value(dim_types.get(position).copied().flatten(), text.as_deref())
                    .ok_or(ExecError::StoredValue { attr })?;
                dims.push(value);
                position += 1;
            }
            // A value missing is nothing to add; one that does not read
            // (or past what a stored value reaches) is an error, never 0.
            let mut sums = Vec::with_capacity(sum_attrs.len());
            for (i, attr) in sum_attrs.iter().enumerate() {
                // Its value `grace` ago when it changed since (D-0030): a
                // Money's minor units, as the query gives them.
                let then_sum = changed
                    .and_then(|c| c.iter().find(|(a, _)| a == attr))
                    .map(|(_, old)| old.as_ref().and_then(sum_text));
                let text: Option<String> = match then_sum {
                    Some(old) => old,
                    None => row
                        .try_get::<_, Option<&str>>(first_sum + i)?
                        .map(str::to_owned),
                };
                let Some(text) = text else {
                    sums.push(0);
                    continue;
                };
                let value = text
                    .parse::<i128>()
                    .ok()
                    .filter(|v| v.unsigned_abs() <= REACHABLE.unsigned_abs())
                    .ok_or(ExecError::StoredValue { attr })?;
                sums.push(value);
            }
            if sealed_lately {
                sealed.push((id, dims));
                continue;
            }
            rows.push(Row {
                subject,
                dims,
                sums,
            });
        }
        if let Some((as_caller, as_agent)) = &checks {
            spent.evaluations += as_caller.as_ref().map_or(0, |c| c.evaluations())
                + as_agent
                    .as_ref()
                    .and_then(Option::as_ref)
                    .map_or(0, |c| c.evaluations());
        }
        let hidden = self
            .hidden_by_sealing(
                tx, &root_text, aggregate, &dim_attrs, &dim_types, grace, sealed,
            )
            .await?;
        Ok(Some((rows, hidden)))
    }

    /// Whether a root `forbid` on `<type>.read` denies row `id` (its
    /// `access` attributes as canonical jsonb text, with `access_then`
    /// written over them), for the caller or for the agent as itself. A row
    /// that does not read, two owners (old data), or a check that does not
    /// build: forbidden (R1, as `Executor::forbids`).
    #[allow(clippy::too_many_arguments)]
    async fn row_forbidden(
        &self,
        row_scope: &super::Scope<'_, '_>,
        read: &str,
        meta: &'static TypeMeta,
        id: u128,
        access: Option<&str>,
        access_then: &[(&str, Json)],
        as_caller: &mut Option<authz::ForbidChecks<'_>>,
        as_agent: &mut Option<Option<authz::ForbidChecks<'_>>>,
    ) -> Result<bool, ExecError> {
        let attrs: Option<Json> = match access {
            Some(text) => serde_json::from_str(text).ok(),
            None => Some(Json::Null),
        };
        let Some(mut attrs) = attrs else {
            return Ok(true);
        };
        if let Some(object) = attrs.as_object_mut() {
            for (attr, value) in access_then {
                object.insert((*attr).to_owned(), value.clone());
            }
        }
        let object = super::Loaded {
            id,
            attrs: super::decode_attrs(meta, &attrs),
        };
        let request = self
            .target_request(row_scope, read, meta, &object, &[], BTreeMap::new())
            .await?;
        let Some(request) = request else {
            return Ok(true);
        };
        Ok(as_caller
            .as_mut()
            .is_none_or(|c| c.forbidden(&request.target))
            || as_agent
                .as_mut()
                .is_some_and(|agent| agent.as_mut().is_none_or(|c| c.forbidden(&request.target))))
    }

    /// The groups rows sealed within the grace hide (D-0030): for each
    /// row, per dimension, every value it had since `2 × grace` ago (its
    /// value then, and each recorded value since). Only the value of
    /// `grace` ago would not do: a row moved, then sealed just before the
    /// move leaves the grace, would bring its old group back without it.
    #[allow(clippy::too_many_arguments)]
    async fn hidden_by_sealing(
        &self,
        tx: &Transaction<'_>,
        root_text: &str,
        aggregate: &AggregateMeta,
        dim_attrs: &[&'static str],
        dim_types: &[Option<ValueType>],
        grace: i64,
        sealed: Vec<(u128, Vec<DimValue>)>,
    ) -> Result<Vec<Hidden>, ExecError> {
        if sealed.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = sealed.iter().map(|(id, _)| uuid_text(*id)).collect();
        let twice = grace.saturating_mul(2);
        let changes = tx
            .query(
                "SELECT object_id::text, attr, old_value, new_value
                 FROM aprumo.dimension_changes
                 WHERE root = $4::text::uuid AND attr = ANY($1::text[])
                   AND object_id = ANY($3::text[]::uuid[])
                   AND changed_at > statement_timestamp() - make_interval(secs => $2::bigint)",
                &[&dim_attrs, &twice, &ids, &root_text],
            )
            .await?;
        let mut hidden: BTreeMap<u128, Hidden> = sealed
            .into_iter()
            .map(|(id, dims)| (id, dims.into_iter().map(|d| BTreeSet::from([d])).collect()))
            .collect();
        for change in &changes {
            let Some(id) = parse_uuid(&change.try_get::<_, String>(0)?) else {
                continue;
            };
            let attr: String = change.try_get(1)?;
            let Some(sets) = hidden.get_mut(&id) else {
                continue;
            };
            // The dimension's place among all dimensions, and among the
            // attribute ones (for its type).
            let Some(at) = aggregate
                .dims
                .iter()
                .position(|d| matches!(d, AggDim::Attr(a) if *a == attr))
            else {
                continue;
            };
            let Some(position) = dim_attrs.iter().position(|a| *a == attr) else {
                continue;
            };
            let ty = dim_types.get(position).copied().flatten();
            for column in [2, 3] {
                let value: Option<Json> = change.try_get(column)?;
                let text = value.as_ref().and_then(json_text);
                let Some(attr) = dim_attrs.get(position).copied() else {
                    continue;
                };
                let value =
                    dim_value(ty, text.as_deref()).ok_or(ExecError::StoredValue { attr })?;
                if let Some(set) = sets.get_mut(at) {
                    set.insert(value);
                }
            }
        }
        Ok(hidden.into_values().collect())
    }
}

impl Executor {
    /// The `cedar_attr` Links from `ids` (rows of `meta`), by row; a row
    /// without any has an empty list.
    async fn cedar_links_of(
        &self,
        tx: &Transaction<'_>,
        root_text: &str,
        meta: &TypeMeta,
        ids: &[&str],
    ) -> Result<BTreeMap<u128, Vec<(String, u128)>>, ExecError> {
        let names: Vec<&str> = self
            .catalog
            .links
            .iter()
            .filter(|l| l.from == meta.name && l.cedar_attr.is_some())
            .map(|l| l.name)
            .collect();
        let mut by_row: BTreeMap<u128, Vec<(String, u128)>> = ids
            .iter()
            .filter_map(|id| parse_uuid(id))
            .map(|id| (id, Vec::new()))
            .collect();
        let rows = tx
            .query(
                "SELECT from_id::text, type, to_id::text FROM aprumo.links
                 WHERE root = $3::text::uuid AND type = ANY($1::text[])
                   AND from_id = ANY($2::text[]::uuid[])",
                &[&names, &ids, &root_text],
            )
            .await?;
        for row in &rows {
            let (Some(from), Some(to)) = (
                parse_uuid(row.try_get::<_, &str>(0)?),
                parse_uuid(row.try_get::<_, &str>(2)?),
            ) else {
                continue;
            };
            by_row
                .entry(from)
                .or_default()
                .push((row.try_get::<_, String>(1)?, to));
        }
        // In one order: rows alike share a key whatever order SQL gave.
        for links in by_row.values_mut() {
            links.sort();
        }
        Ok(by_row)
    }
}

impl Executor {
    /// The attributes of `type_name` whose changes wait the grace: each
    /// dimension and summed attribute of some aggregate on it, and, when it
    /// has one, every `access` attribute (a root `forbid` may read any).
    pub(super) fn graced_attrs(&self, type_name: &str) -> BTreeSet<&'static str> {
        let Some(meta) = self.type_meta(type_name) else {
            return BTreeSet::new();
        };
        let mut attrs: BTreeSet<&'static str> = BTreeSet::new();
        for aggregate in self.aggregates_on(meta.path) {
            attrs.extend(aggregate.dims.iter().filter_map(|d| match d {
                AggDim::Attr(attr) => Some(*attr),
                AggDim::Created(_) => None,
            }));
            attrs.extend(aggregate.measures.iter().filter_map(|m| match m {
                AggMeasure::Sum(attr) => Some(*attr),
                AggMeasure::Count => None,
            }));
        }
        if attrs.is_empty() {
            return attrs;
        }
        attrs.extend(meta.attrs.iter().filter(|a| a.access).map(|a| a.name));
        attrs
    }

    /// Whether Link `link` from the type at `type_path` is the subject of
    /// some aggregate: creating or removing it is recorded (its grace).
    pub(super) fn is_subject(&self, type_path: &str, link: &str) -> bool {
        self.aggregates_on(type_path).any(|a| a.subject == link)
    }

    /// Whether Link `link` from the type at `type_path` waits the grace: the
    /// subject, or any `cedar_attr` Link of a type with an aggregate (a root
    /// `forbid` may read it, D-0030).
    pub(super) fn is_graced_link(&self, type_path: &str, link: &str) -> bool {
        if self.aggregates_on(type_path).next().is_none() {
            return false;
        }
        self.is_subject(type_path, link)
            || self
                .catalog
                .links
                .iter()
                .any(|l| l.name == link && l.cedar_attr.is_some())
    }

    /// The aggregates on the type at `type_path`.
    fn aggregates_on<'a>(
        &'a self,
        type_path: &'a str,
    ) -> impl Iterator<Item = &'static AggregateMeta> + 'a {
        self.declarations
            .read_models
            .iter()
            .filter(move |m| m.on_path == type_path)
            .filter_map(|m| match m.scope {
                ReadScope::Aggregate(a) => Some(a),
                _ => None,
            })
    }
}

/// Records one change of a dimension (or of the subject: `attr` is the
/// Link's name, the values the principal's id) on an Object that already
/// existed, in the writing transaction. `changed_at` is the database's.
pub(super) async fn record_change(
    tx: &Transaction<'_>,
    root: RootId,
    object: u128,
    attr: &str,
    old: Option<Json>,
    new: Option<Json>,
) -> Result<(), ExecError> {
    if old == new {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO aprumo.dimension_changes (root, object_id, attr, old_value, new_value)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5)",
        &[
            &uuid_text(root.raw()),
            &uuid_text(object),
            &attr,
            &old,
            &new,
        ],
    )
    .await?;
    Ok(())
}

/// The value of a subject Link's end, as recorded.
pub(super) fn subject_json(principal: u128) -> Json {
    Json::String(uuid_text(principal))
}

/// The `access` attributes of `meta` at their `init` (the schema of the
/// type requires them on every entity).
fn access_at_init(meta: &TypeMeta) -> Result<BTreeMap<String, authz::Value>, ExecError> {
    use aprumo::decl::Init;
    let mut attrs = BTreeMap::new();
    for attr in meta.attrs.iter().filter(|a| a.access) {
        let value = match attr.init {
            Some(Init::Text(t)) => authz::Value::Text(t.to_owned()),
            Some(Init::Bool(b)) => authz::Value::Bool(b),
            Some(Init::Int(n)) => authz::Value::Long(n),
            // An `access` attribute is Text, Bool or Int, with `init`
            // (`define_type!`); fail closed all the same.
            _ => return Err(ExecError::Denied),
        };
        attrs.insert(attr.name.to_owned(), value);
    }
    Ok(attrs)
}

/// The declared combo `by` names (any order), as declared; else the 400.
fn combo_of(aggregate: &AggregateMeta, by: &[String]) -> Result<Vec<&'static str>, ExecError> {
    let asked: BTreeSet<&str> = by.iter().map(String::as_str).collect();
    if asked.len() != by.len() {
        return Err(ExecError::BadFilter);
    }
    aggregate
        .combos
        .iter()
        .find(|combo| combo.len() == asked.len() && combo.iter().all(|d| asked.contains(d)))
        .map(|combo| combo.to_vec())
        .ok_or(ExecError::BadFilter)
}

/// The filters, each on a dimension of the combo, once, well formed.
fn filters_of(
    meta: &TypeMeta,
    aggregate: &AggregateMeta,
    combo: &[&'static str],
    filters: &[(String, String)],
) -> Result<BTreeMap<&'static str, DimValue>, ExecError> {
    let mut parsed = BTreeMap::new();
    for (name, value) in filters {
        // The value goes to the Event, kept for good: the lists' ceiling.
        if value.len() > aprumo::decl::MAX_FILTER_VALUE_BYTES {
            return Err(ExecError::BadFilter);
        }
        let Some(dim) = combo.iter().find(|d| **d == name.as_str()) else {
            return Err(ExecError::BadFilter);
        };
        let Some(declared) = aggregate.dims.iter().find(|d| d.name() == *dim) else {
            return Err(ExecError::BadFilter);
        };
        let wanted = match declared {
            AggDim::Attr(attr) => parse_attr_filter(meta, attr, value),
            AggDim::Created(g) => parse_period(*g, value),
        }
        .ok_or(ExecError::BadFilter)?;
        if parsed.insert(*dim, wanted).is_some() {
            return Err(ExecError::BadFilter);
        }
    }
    Ok(parsed)
}

fn attr_type(meta: &TypeMeta, attr: &str) -> Option<ValueType> {
    meta.attrs.iter().find(|a| a.name == attr).map(|a| a.ty)
}

fn parse_attr_filter(meta: &TypeMeta, attr: &str, value: &str) -> Option<DimValue> {
    match attr_type(meta, attr)? {
        ValueType::Text => Some(DimValue::Text(value.to_owned())),
        ValueType::Bool => match value {
            "true" => Some(DimValue::Bool(true)),
            "false" => Some(DimValue::Bool(false)),
            _ => None,
        },
        ValueType::Int => value.parse().ok().map(DimValue::Int),
        _ => None,
    }
}

/// `AAAA`, `AAAA-MM` or `AAAA-MM-DD`, as `created(...)` writes it.
fn parse_period(granularity: Granularity, value: &str) -> Option<DimValue> {
    let parts: Vec<&str> = value.split('-').collect();
    let expected = match granularity {
        Granularity::Year => 1,
        Granularity::Month => 2,
        Granularity::Day => 3,
    };
    let widths = [4, 2, 2];
    let well_formed = parts.len() == expected
        && parts
            .iter()
            .zip(widths)
            .all(|(p, w)| p.len() == w && p.bytes().all(|b| b.is_ascii_digit()));
    well_formed.then(|| DimValue::Period(value.to_owned()))
}

/// A dimension's value from its text (as `->>` gives it): `None` when it
/// does not read as its type (an `Int` past what JSON carries exactly
/// included). A missing value is `Null`.
fn dim_value(ty: Option<ValueType>, text: Option<&str>) -> Option<DimValue> {
    let Some(text) = text else {
        return Some(DimValue::Null);
    };
    match ty? {
        ValueType::Text => Some(DimValue::Text(text.to_owned())),
        ValueType::Bool => match text {
            "true" => Some(DimValue::Bool(true)),
            "false" => Some(DimValue::Bool(false)),
            _ => None,
        },
        ValueType::Int => text
            .parse::<i64>()
            .ok()
            .filter(|n| n.unsigned_abs() <= MAX_JSON_INT.unsigned_abs())
            .map(DimValue::Int),
        _ => None,
    }
}

/// A summed value as the query gives it: a Money's minor units, or the
/// value itself.
fn sum_text(json: &Json) -> Option<String> {
    match json.get("minor") {
        Some(minor) => json_text(minor),
        None => json_text(json),
    }
}

/// A stored value as `->>` would give it (a recorded `old_value`).
fn json_text(json: &Json) -> Option<String> {
    match json {
        Json::Null => None,
        Json::String(t) => Some(t.clone()),
        Json::Bool(b) => Some(b.to_string()),
        Json::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    }
}

/// Periods already written, by day (rows of one day share theirs).
#[derive(Default)]
struct Periods {
    by_day: BTreeMap<(i64, u8), String>,
}

impl Periods {
    fn of(&mut self, id: u128, granularity: Granularity) -> String {
        let millis = i64::try_from(id >> 80).unwrap_or(0);
        let day = millis.div_euclid(86_400_000);
        let which = match granularity {
            Granularity::Year => 0,
            Granularity::Month => 1,
            Granularity::Day => 2,
        };
        self.by_day
            .entry((day, which))
            .or_insert_with(|| period(id, granularity))
            .clone()
    }
}

/// The period of a UUIDv7 id's creation (UTC).
fn period(id: u128, granularity: Granularity) -> String {
    let millis = i64::try_from(id >> 80).unwrap_or(0);
    let (year, month, day) = civil_from_days(millis.div_euclid(86_400_000));
    match granularity {
        Granularity::Year => format!("{year:04}"),
        Granularity::Month => format!("{year:04}-{month:02}"),
        Granularity::Day => format!("{year:04}-{month:02}-{day:02}"),
    }
}

/// Days since 1970-01-01 to a civil date (H. Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// What a query has spent across its scopes.
#[derive(Default)]
struct Spent {
    rows: usize,
    evaluations: usize,
}

/// Per group: rows, subjects' weight (rows, sum of absolute values),
/// sums; `overflow` when a sum or a weight passed 128 bits.
#[derive(Default)]
struct Tally {
    count: u64,
    by_subject: BTreeMap<u128, (u64, Vec<u128>)>,
    sums: Vec<i128>,
    overflow: bool,
}

/// The block of one scope (`None`: a group it would show has a sum past
/// what `i128` holds).
fn block(
    meta: &TypeMeta,
    scope: AggScope,
    aggregate: &AggregateMeta,
    combo: &[&'static str],
    filters: &BTreeMap<&'static str, DimValue>,
    rows: &[Row],
    hidden: &[Hidden],
    me: u128,
) -> Option<ScopeBlock> {
    let positions: Vec<usize> = combo
        .iter()
        .filter_map(|c| aggregate.dims.iter().position(|d| d.name() == *c))
        .collect();
    let sums = aggregate
        .measures
        .iter()
        .filter(|m| matches!(m, AggMeasure::Sum(_)))
        .count();
    let mut groups: BTreeMap<Vec<DimValue>, Tally> = BTreeMap::new();
    for row in rows {
        let key: Vec<DimValue> = positions.iter().map(|p| row.dims[*p].clone()).collect();
        let kept = combo
            .iter()
            .zip(&key)
            .all(|(dim, value)| filters.get(dim).is_none_or(|wanted| wanted == value));
        if !kept {
            continue;
        }
        let tally = groups.entry(key).or_default();
        tally.count += 1;
        tally.sums.resize(sums, 0);
        let weight = tally
            .by_subject
            .entry(row.subject)
            .or_insert_with(|| (0, vec![0; sums]));
        weight.0 += 1;
        for (i, value) in row.sums.iter().enumerate() {
            let sum = tally.sums[i].checked_add(*value);
            let abs = weight.1[i].checked_add(value.unsigned_abs());
            let (Some(sum), Some(abs)) = (sum, abs) else {
                tally.overflow = true;
                continue;
            };
            tally.sums[i] = sum;
            weight.1[i] = abs;
        }
    }
    let mut kept = Vec::new();
    let mut truncated = false;
    for (key, tally) in groups {
        // A group a row sealed within the grace could have counted in:
        // hidden, before anything else (D-0030).
        let sealed_in = hidden.iter().any(|values| {
            positions
                .iter()
                .zip(&key)
                .all(|(p, v)| values.get(*p).is_some_and(|set| set.contains(v)))
        });
        if sealed_in {
            continue;
        }
        // `k` needs no sum; dominance does, so a group past 128 bits that
        // `k` keeps is never weighed: a 422 if it would be shown.
        if hidden_by_k(aggregate, &tally, me) {
            continue;
        }
        if !tally.overflow && dominated(aggregate, &tally, me) {
            continue;
        }
        if kept.len() == aggregate.max_groups as usize {
            truncated = true;
            break;
        }
        if tally.overflow {
            return None;
        }
        let mut measures = Vec::new();
        let mut s = 0;
        for measure in aggregate.measures {
            match measure {
                AggMeasure::Count => {
                    measures.push(("count".to_owned(), Measured::Count(tally.count)))
                }
                AggMeasure::Sum(attr) => {
                    let total = *tally.sums.get(s)?;
                    s += 1;
                    let value = match attr_type(meta, attr) {
                        Some(ValueType::Money(currency)) => Measured::Money {
                            minor: total,
                            currency,
                        },
                        _ => Measured::Sum(total),
                    };
                    measures.push((format!("sum({attr})"), value));
                }
            }
        }
        kept.push(AggGroup {
            dims: combo.iter().copied().zip(key).collect(),
            measures,
        });
    }
    Some(ScopeBlock {
        scope,
        groups: kept,
        truncated,
    })
}

/// Whether a group is hidden by `k`: fewer than `k` subjects other than
/// the one asking.
fn hidden_by_k(aggregate: &AggregateMeta, tally: &Tally, me: u128) -> bool {
    let others = tally.by_subject.keys().filter(|s| **s != me).count();
    others < aggregate.k as usize
}

/// Whether one subject passes `dominance` of the count or of a sum (of
/// absolute values, so opposite signs never hide a dominant one). Both
/// leave out the one asking: its own rows never dilute another's weight.
fn dominated(aggregate: &AggregateMeta, tally: &Tally, me: u128) -> bool {
    let Dominance::Percent(percent) = aggregate.dominance else {
        return false;
    };
    let others: Vec<&(u64, Vec<u128>)> = tally
        .by_subject
        .iter()
        .filter(|(s, _)| **s != me)
        .map(|(_, w)| w)
        .collect();
    let count: u64 = others.iter().map(|(n, _)| n).sum();
    let over_count = others
        .iter()
        .any(|(n, _)| over(u128::from(*n), u128::from(count), percent));
    if over_count {
        return true;
    }
    (0..tally.sums.len()).any(|i| {
        let total = others
            .iter()
            .try_fold(0_u128, |t, (_, s)| t.checked_add(s[i]));
        // A total past 128 bits cannot be weighed: hidden (R1).
        let Some(total) = total else {
            return true;
        };
        total > 0 && others.iter().any(|(_, s)| over(s[i], total, percent))
    })
}

/// Whether `part` is more than `percent`% of `whole` (`percent` at most
/// 100): `part * 100 > percent * whole` is `part > ⌊percent * whole / 100⌋`,
/// which never passes 128 bits.
fn over(part: u128, whole: u128, percent: u8) -> bool {
    let percent = u128::from(percent);
    part > percent * (whole / 100) + percent * (whole % 100) / 100
}

/// The Event's fields: what was asked, never what was answered.
fn event(
    model: &ReadModelMeta,
    combo: &[&'static str],
    reached: &[Reached],
    filters: &BTreeMap<&'static str, DimValue>,
    outcome: Outcome,
) -> BTreeMap<String, Vec<u8>> {
    let mut scopes: Vec<String> = reached
        .iter()
        .map(|r| match r.scope {
            AggScope::Root => "root".to_owned(),
            AggScope::Object(id) => format!("{id:032x}"),
        })
        .collect();
    scopes.sort();
    // A JSON object, so a value holding `,` or `=` reads back as itself.
    let filters: serde_json::Map<String, serde_json::Value> = filters
        .iter()
        .map(|(name, value)| ((*name).to_owned(), canonical(value).into()))
        .collect();
    let filters = serde_json::Value::Object(filters).to_string().into_bytes();
    BTreeMap::from([
        ("read_model".to_owned(), model.name.as_bytes().to_vec()),
        ("combo".to_owned(), combo.join(",").into_bytes()),
        ("scopes".to_owned(), scopes.join(",").into_bytes()),
        ("filters".to_owned(), filters),
        ("outcome".to_owned(), outcome.name().as_bytes().to_vec()),
    ])
}

/// A dimension's value as text (a filter, an Event field).
pub fn canonical(value: &DimValue) -> String {
    match value {
        DimValue::Null => "null".to_owned(),
        DimValue::Bool(b) => b.to_string(),
        DimValue::Int(n) => n.to_string(),
        DimValue::Text(t) | DimValue::Period(t) => t.clone(),
    }
}

fn draft(caller: Caller, fields: BTreeMap<String, Vec<u8>>) -> aprumo::event::Draft {
    let mut draft = roles::structural_draft(AGGREGATE_EVENT, caller.actor, None, fields);
    draft.origin = Origin::System;
    draft
}
