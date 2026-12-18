//! The OpenAPI 3.1 description of the routes, from the `input:` blocks.

use aprumo::decl::{
    AggDim, AggMeasure, AggregateMeta, Declarations, MAX_AGG_FORBID_EVALUATIONS,
    MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR, ReadModelMeta, ReadScope, TypeMeta, ValueType,
};
use aprumo::run::{InputField, InputKind, Runnable};
use aprumo::wire::MAX_JSON_INT;
use aprumo_postgres::worker::{MAX_PENDING_PER_ROOT, MAX_WAITING_PER_ROOT};
use serde_json::{Map, Value, json};

/// The OpenAPI document of `declarations`' exposed Operations.
pub fn document(title: &str, declarations: &Declarations) -> Value {
    let mut paths = Map::new();
    for run in declarations.runnables.iter().flatten() {
        let Some(route) = run.route else {
            continue;
        };
        paths.insert(
            format!("/r/{{root}}{route}"),
            json!({ "post": operation(run) }),
        );
    }
    // `expose: http(read)`: a GET of one Object (with any POST on the
    // same path kept).
    for meta in declarations.types {
        let Some(route) = meta.read_route else {
            continue;
        };
        let path = paths
            .entry(format!("/r/{{root}}{route}"))
            .or_insert_with(|| json!({}));
        path["get"] = read(meta);
    }
    // Read models: one GET each.
    for model in declarations.read_models {
        let Some(meta) = declarations.types.iter().find(|t| t.path == model.on_path) else {
            continue;
        };
        let get = match model.scope {
            ReadScope::Aggregate(aggregate) => aggregate_view(model, meta, aggregate),
            ReadScope::Read | ReadScope::Owner { .. } => list(model, meta),
        };
        paths.insert(
            format!("/r/{{root}}/views/{}", model.name),
            json!({ "get": get }),
        );
    }
    paths.insert(
        "/r/{root}/grants/{id}/renounce".to_owned(),
        json!({ "post": {
            "operationId": "grant.renounce",
            "summary": "Renounce a grant given to the caller.",
            "parameters": [path_param("root"), path_param("id")],
            "responses": responses(false),
        }}),
    );
    // One's own messages (plan 0.3, R3).
    let message = json!({
        "type": "object",
        "properties": {
            "id": { "type": "string", "format": "uuid" },
            "kind": { "type": "string", "description": "The handler that delivered it." },
            "read": { "type": "boolean" },
            "archived": { "type": "boolean" },
            "subject": {
                "description": "What it is about, read now with the caller's authorization: the attributes the message names (none when the caller only references it), or null when the caller may not see it.",
                "oneOf": [
                    { "type": "null" },
                    {
                        "type": "object",
                        "properties": {
                            "type": { "type": "string", "description": "The Object's type." },
                            "id": { "type": "string", "format": "uuid" },
                            "attrs": { "type": "object", "description": "The attributes the message names, as the caller reads them now." },
                            "provenance": { "type": "object", "description": "As in a read: each shown attribute not written only by whoever wrote it." },
                        },
                        "required": ["type", "id", "attrs"],
                        "additionalProperties": false,
                    },
                ],
            },
        },
        "required": ["id", "kind", "read", "archived", "subject"],
        "additionalProperties": false,
    });
    let page = json!({
        "type": "object",
        "properties": {
            "rows": { "type": "array", "items": message.clone(), "maxItems": aprumo_postgres::executor::INBOX_MAX_PAGE },
            "next": { "type": ["string", "null"] },
        },
        "required": ["rows", "next"],
        "additionalProperties": false,
    });
    let gate = "Not a person with `aprumo.inbox_own`, or an agent: before anything about the request is looked at.";
    let ok = |schema: Value| {
        json!({
            "200": { "description": "OK", "content": { "application/json": { "schema": schema } } },
            "400": { "description": "A query parameter the route does not take, or a cursor that does not open (another read model, another caller, expired)." },
            "401": { "description": "Unauthenticated" },
            "403": { "description": gate },
            "404": { "description": "Not found (another person's message, or none)" },
        })
    };
    paths.insert(
        format!("/r/{{root}}/views/{}", aprumo_postgres::executor::INBOX),
        json!({ "get": {
            "operationId": "aprumo.inbox",
            "summary": "The caller's own messages not archived, newest first.",
            "parameters": [path_param("root"), { "name": "cursor", "in": "query", "required": false, "schema": { "type": "string" } }],
            "responses": ok(page),
        }}),
    );
    paths.insert(
        "/r/{root}/messages/{id}".to_owned(),
        json!({ "get": {
            "operationId": "aprumo.message",
            "summary": "One of the caller's own messages.",
            "parameters": [path_param("root"), path_param("id")],
            "responses": ok(message),
        }}),
    );
    for (action, summary, again) in [
        (
            "read",
            "Mark one of the caller's messages read.",
            "Already read.",
        ),
        (
            "archive",
            "Archive one of the caller's messages.",
            "Already archived.",
        ),
    ] {
        paths.insert(
            format!("/r/{{root}}/messages/{{id}}/{action}"),
            json!({ "post": {
                "operationId": format!("aprumo.message.{action}"),
                "summary": summary,
                "parameters": [path_param("root"), path_param("id")],
                "responses": {
                    "200": { "description": "Done: the Event's sequence.", "content": { "application/json": { "schema": { "type": "object", "properties": { "event": { "type": "string", "pattern": POSITIVE } }, "required": ["event"] } } } },
                    "400": { "description": "A query parameter (the route takes none)." },
                    "401": { "description": "Unauthenticated" },
                    "403": { "description": gate },
                    "404": { "description": "Not found (another person's message, or none)" },
                    "409": { "description": again },
                    "500": { "description": "An internal error (nothing was written)." },
                },
            }}),
        );
    }
    json!({
        "openapi": "3.1.0",
        "info": { "title": title, "version": env!("CARGO_PKG_VERSION") },
        "paths": paths,
        "components": {
            "securitySchemes": {
                "bearer": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT (at+jwt, EdDSA)" }
            }
        },
        "security": [{ "bearer": [] }],
    })
}

fn operation(run: &Runnable) -> Value {
    let mut parameters = vec![path_param("root")];
    if !run.creates {
        parameters.push(path_param("id"));
    }
    parameters.push(json!({
        "name": "Idempotency-Key",
        "in": "header",
        "required": true,
        "schema": { "type": "string", "minLength": 1, "maxLength": aprumo_postgres::executor::IDEMPOTENCY_KEY_MAX, "pattern": "^[\\x20-\\x7e]+$" },
    }));
    let properties: Map<String, Value> = run
        .input
        .iter()
        .map(|field| (field.name.to_owned(), schema(field)))
        .collect();
    let required: Vec<&str> = run
        .input
        .iter()
        .filter(|f| !f.optional)
        .map(|f| f.name)
        .collect();
    json!({
        "operationId": run.meta.name,
        "parameters": parameters,
        "requestBody": {
            "required": true,
            "content": { "application/json": { "schema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            }}},
        },
        "responses": responses(run.creates),
    })
}

/// `provenance` of an Object: for each attribute marked (not written
/// `direct` by its own author) among those `shown`, its origin and how
/// many authors (`"2"`, `"many"`), never who.
fn provenance_schema(meta: &TypeMeta, shown: impl Fn(&str) -> bool) -> Value {
    let entry = json!({
        "type": "object",
        "properties": {
            "origin": { "type": "string", "enum": ["direct", "by_agent", "system", "imported"] },
            "authors": { "type": "string", "description": "How many authors, in decimal, or `many`." },
        },
        "required": ["origin", "authors"],
        "additionalProperties": false,
    });
    let properties: Map<String, Value> = meta
        .attrs
        .iter()
        .filter(|attr| shown(attr.name))
        .map(|attr| (attr.name.to_owned(), entry.clone()))
        .collect();
    json!({ "type": "object", "properties": properties, "additionalProperties": false })
}

/// The GET of one Object: its declared attributes and, for those it marks,
/// their provenance, as `wire::encode_object` writes them.
fn read(meta: &TypeMeta) -> Value {
    let properties: Map<String, Value> = meta
        .attrs
        .iter()
        .map(|attr| (attr.name.to_owned(), value_schema(attr.ty)))
        .collect();
    let error = |description: &str| json!({ "description": description });
    json!({
        // `expose: http(read)` needs a declared `read`: its full name.
        "operationId": meta.permissions.iter().find(|p| p.name == "read").map(|p| p.full),
        "summary": format!("Read one {} (who may `read` it).", meta.name),
        "parameters": [path_param("root"), path_param("id")],
        "responses": {
            "200": { "description": "The Object (never cached).", "content": { "application/json": { "schema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "attrs": { "type": "object", "properties": properties, "additionalProperties": false },
                    "provenance": provenance_schema(meta, |_| true),
                },
                "required": ["id", "attrs"],
                "additionalProperties": false,
            }}}},
            "401": error("Not authenticated."),
            "403": error("The root cannot be read (its policies are missing or invalid), whatever the Object."),
            "404": error("No such Object, not readable, or a malformed id (the same answer)."),
            "500": error("An internal error."),
        },
    })
}

/// The GET of a read model: a page of rows with its `fields`.
fn list(model: &ReadModelMeta, meta: &TypeMeta) -> Value {
    let properties: Map<String, Value> = meta
        .attrs
        .iter()
        .filter(|a| model.fields.contains(&a.name))
        .map(|attr| (attr.name.to_owned(), value_schema(attr.ty)))
        .collect();
    let mut parameters = vec![path_param("root")];
    for filter in model.filters {
        let ty = meta.attrs.iter().find(|a| a.name == *filter).map(|a| a.ty);
        let schema = match ty {
            Some(ValueType::Bool) => json!({ "type": "string", "enum": ["true", "false"] }),
            Some(ValueType::Int) => {
                json!({ "type": "string", "pattern": "^-?(0|[1-9][0-9]*)$", "description": "A 64-bit integer, canonical decimal." })
            }
            Some(ValueType::Qty) => {
                json!({ "type": "string", "pattern": "^-?(0|[1-9][0-9]*)$", "description": "An integer, canonical decimal." })
            }
            _ => json!({ "type": "string" }),
        };
        let mut schema = schema;
        schema["maxLength"] = json!(aprumo::decl::MAX_FILTER_VALUE_BYTES);
        parameters.push(json!({
            "name": filter, "in": "query", "required": false,
            "description": "Equality on the attribute (its canonical text). It does not narrow what a page examines: follow `next`.",
            "schema": schema,
        }));
    }
    parameters.push(json!({
        "name": "cursor", "in": "query", "required": false,
        "description": "The `next` of the page before (opaque; bound to the caller, the read model, its order and the filters; expires).",
        "schema": { "type": "string" },
    }));
    let error = |description: &str| json!({ "description": description });
    // Who may list, and what each row needs, by scope.
    let (who, refused) = match model.scope {
        ReadScope::Owner { view_own, .. } => (
            format!(
                "the owner of each row by `{view_own}`, a manager by `{}`; no row needs its `read`, and a forbid on the type's `read` hides it",
                model.view
            ),
            format!(
                "No chance of `{view_own}` nor of `{}`, whatever is asked.",
                model.view
            ),
        ),
        ReadScope::Read | ReadScope::Aggregate(_) => (
            format!("who may `{}`; each row needs its `read`", model.view),
            "No chance of the read model's view, whatever is asked.".to_owned(),
        ),
    };
    json!({
        "operationId": model.view,
        "summary": format!(
            "List {} ({who}). At most {} rows a page, {} examined.",
            meta.name, model.max_page, model.max_scan
        ),
        "parameters": parameters,
        "responses": {
            "200": { "description": "A page (never cached). It may hold fewer rows than the ceiling, or none, and still have `next` (filters apply after each row's decision and do not narrow what a page examines): follow `next` until it is null. No total. A row may hold `provenance` (as in the GET of one Object). Rows and the page may gain keys in later versions: ignore unknown keys.", "content": { "application/json": { "schema": {
                "type": "object",
                "properties": {
                    "rows": { "type": "array", "maxItems": model.max_page, "items": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "format": "uuid" },
                            "attrs": { "type": "object", "properties": properties, "additionalProperties": false },
                            "provenance": provenance_schema(meta, |name| model.fields.contains(&name)),
                        },
                        "required": ["id", "attrs"],
                        "additionalProperties": true,
                    }},
                    "next": { "type": ["string", "null"] },
                },
                "required": ["rows", "next"],
                "additionalProperties": true,
            }}}},
            "400": error("A filter not declared, repeated or malformed, or a cursor refused."),
            "401": error("Not authenticated."),
            "403": error(&refused),
            "404": error("A malformed root, or a token of another root."),
            "500": error("An internal error."),
        },
    })
}

/// A read model `scope: aggregate(...)`: `by`, equality filters on the
/// dimensions, and blocks of groups.
fn aggregate_view(model: &ReadModelMeta, meta: &TypeMeta, aggregate: &AggregateMeta) -> Value {
    let combos: Vec<String> = aggregate.combos.iter().map(|c| c.join(",")).collect();
    let mut parameters = vec![
        path_param("root"),
        json!({
            "name": "by", "in": "query", "required": true,
            "description": "A declared combo: its dimensions, comma-separated, in any order (empty: the grand total).",
            "schema": { "type": "string", "enum": combos },
        }),
    ];
    let mut dims = Map::new();
    for dim in aggregate.dims {
        let (filter, value) = match dim {
            AggDim::Attr(attr) => {
                let ty = meta.attrs.iter().find(|a| a.name == *attr).map(|a| a.ty);
                match ty {
                    Some(ValueType::Bool) => (
                        json!({ "type": "string", "enum": ["true", "false"] }),
                        json!({ "type": ["boolean", "null"] }),
                    ),
                    Some(ValueType::Int) => (
                        json!({ "type": "string", "pattern": DECIMAL }),
                        json!({ "type": ["integer", "null"], "minimum": -MAX_JSON_INT, "maximum": MAX_JSON_INT }),
                    ),
                    _ => (
                        json!({ "type": "string" }),
                        json!({ "type": ["string", "null"] }),
                    ),
                }
            }
            AggDim::Created(_) => (
                json!({ "type": "string", "pattern": "^[0-9]{4}(-[0-9]{2}){0,2}$" }),
                json!({ "type": "string", "description": "`AAAA`, `AAAA-MM` or `AAAA-MM-DD` (UTC), from the id's time." }),
            ),
        };
        parameters.push(json!({
            "name": dim.name(), "in": "query", "required": false,
            "description": "Equality on a dimension of the combo asked (any other: 400).",
            "schema": filter,
        }));
        dims.insert(dim.name().to_owned(), value);
    }
    let mut measures = Map::new();
    for measure in aggregate.measures {
        match measure {
            AggMeasure::Count => {
                measures.insert(
                    "count".to_owned(),
                    json!({ "type": "string", "pattern": DECIMAL }),
                );
            }
            AggMeasure::Sum(attr) => {
                let ty = meta.attrs.iter().find(|a| a.name == *attr).map(|a| a.ty);
                let schema = match ty {
                    Some(ValueType::Money(code)) => money(DECIMAL, Some(code)),
                    _ => json!({ "type": "string", "pattern": DECIMAL }),
                };
                measures.insert(format!("sum({attr})"), schema);
            }
        }
    }
    let error = |description: &str| json!({ "description": description });
    json!({
        "operationId": model.view,
        "summary": format!(
            "Aggregate {} by a declared combo (who may `{}`). A group with fewer than {} distinct subjects besides the caller, or with a dominant one, is hidden. At most {} groups a block.",
            meta.name, model.view, aggregate.k, aggregate.max_groups
        ),
        "parameters": parameters,
        "responses": {
            "200": { "description": "One block per scope (the root, or each Object a grant was given on; never their union). Never cached. Each query writes an Event: do not poll.", "content": { "application/json": { "schema": {
                "type": "object",
                "properties": {
                    "scopes": { "type": "array", "items": {
                        "type": "object",
                        "properties": {
                            "scope": { "type": "string", "description": "`root` or the Object's id." },
                            "groups": { "type": "array", "maxItems": aggregate.max_groups, "items": {
                                "type": "object",
                                "properties": {
                                    "dims": { "type": "object", "properties": dims, "additionalProperties": false },
                                    "measures": { "type": "object", "properties": measures, "additionalProperties": false },
                                },
                                "required": ["dims", "measures"],
                            }},
                            "truncated": { "type": "boolean" },
                        },
                        "required": ["scope", "groups", "truncated"],
                    }},
                },
                "required": ["scopes"],
            }}}},
            "400": error("`by` missing, repeated or not a declared combo, a filter outside the combo, or any other parameter (the same answer)."),
            "401": error("Not authenticated."),
            "403": error("No scope: no role with the group and no grant of it, whatever is asked."),
            "404": error("A malformed root, or a token of another root."),
            "422": error(&format!("`aggregate_too_large`: a scope holds more than {} rows, a shown sum passes 128 bits, or a root forbid on the type's read must weigh more than {MAX_AGG_FORBID_EVALUATIONS} rows apart.", aggregate.max_rows)),
            "429": error(&format!("`rate_limited`: more than {MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR} queries by the person (with its agents) in the clock hour.")),
            "500": error("An internal error."),
        },
    })
}

fn value_schema(ty: ValueType) -> Value {
    match ty {
        ValueType::Text => json!({ "type": "string" }),
        ValueType::Bool => json!({ "type": "boolean" }),
        ValueType::Int => {
            json!({ "type": "integer", "minimum": -MAX_JSON_INT, "maximum": MAX_JSON_INT })
        }
        ValueType::Qty => json!({ "type": "string", "pattern": DECIMAL }),
        ValueType::Money(code) => money(DECIMAL, Some(code)),
        ValueType::AnyMoney => money(DECIMAL, None),
    }
}

fn path_param(name: &str) -> Value {
    json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } })
}

const DECIMAL: &str = "^-?(0|[1-9][0-9]*)$";
const POSITIVE: &str = "^[1-9][0-9]*$";

fn money(pattern: &str, currency: Option<&str>) -> Value {
    let currency = match currency {
        Some(code) => json!({ "type": "string", "const": code }),
        None => json!({ "type": "string", "pattern": "^[A-Z]{3}$" }),
    };
    json!({
        "type": "object",
        "properties": { "minor": { "type": "string", "pattern": pattern, "maxLength": 40 }, "currency": currency },
        "required": ["minor", "currency"],
        "additionalProperties": false,
    })
}

fn schema(field: &InputField) -> Value {
    match field.kind {
        InputKind::Id => json!({ "type": "string", "format": "uuid" }),
        InputKind::Ids { max } => {
            json!({ "type": "array", "items": { "type": "string", "format": "uuid" }, "maxItems": max, "uniqueItems": true })
        }
        InputKind::Text { max } => json!({ "type": "string", "maxLength": max }),
        InputKind::Bool => json!({ "type": "boolean" }),
        InputKind::Int => json!({
            "type": "integer",
            "minimum": -MAX_JSON_INT,
            "maximum": MAX_JSON_INT,
            "description": "A JSON integer literal: no fraction (`1.0`) and no exponent (`1e2`).",
        }),
        InputKind::Money(currency) => money(DECIMAL, currency),
        InputKind::MoneyDelta(currency) => money(POSITIVE, currency),
        InputKind::Qty => json!({ "type": "string", "pattern": DECIMAL }),
        InputKind::QtyDelta => json!({ "type": "string", "pattern": POSITIVE }),
    }
}

fn responses(creates: bool) -> Value {
    let mut ok = json!({ "event": { "type": "string", "pattern": POSITIVE } });
    if creates {
        ok["id"] = json!({ "type": "string", "format": "uuid" });
    }
    let error = |description: &str| json!({ "description": description });
    json!({
        "200": { "description": "Done: the Event's sequence (and the created Object's id).", "content": { "application/json": { "schema": { "type": "object", "properties": ok, "required": ["event"] } } } },
        "400": error("Malformed body or Idempotency-Key (one starting with `aprumo/` is the base's own)."),
        "401": error("Not authenticated, or a step-up is required (WWW-Authenticate)."),
        "403": error("Not allowed, whatever the Object."),
        "404": error("No such Object, or not allowed on it (the same answer)."),
        "409": error("A target is missing, not readable, or in conflict (the same answer)."),
        "422": error("An invariant or a limit, or an Idempotency-Key reused for another call."),
        "429": error(&format!("`too_many_pending`: the root holds {MAX_PENDING_PER_ROOT} handler runs due; `too_many_waiting`: it holds {MAX_WAITING_PER_ROOT} runs of an `after` waiting for their time. Nothing was written.")),
        "500": error("An internal error (nothing was written)."),
    })
}
