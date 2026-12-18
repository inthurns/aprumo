//! The routes: one `POST` per Operation exposed over HTTP, under
//! `/r/{root}`, one `GET /r/{root}/<type>/{id}` per type with
//! `expose: http(read)`, one `GET /r/{root}/views/<name>` per read model
//! (a list or an aggregate), and the base's
//! `POST /r/{root}/grants/{id}/renounce` and one's own messages (plan 0.3,
//! R3): `GET /r/{root}/views/aprumo.inbox`, `GET /r/{root}/messages/{id}`,
//! `POST /r/{root}/messages/{id}/read` and `.../archive`.
//!
//! Read `call` top to bottom: root, token, identity, `Idempotency-Key`,
//! body, `self`, then the executor. Every refusal is one of a few fixed
//! answers; what the caller learns depends only on what it already knows
//! (design §12): a refused or missing `self` is the same 404, a failure on
//! a target the same 409, byte for byte.

use std::sync::Arc;
use std::time::SystemTime;

use aprumo::decl::Declarations;
use aprumo::decl::{AttrMeta, ReadModelMeta, ReadScope, TypeMeta};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, PrincipalKind};
use aprumo::run::Runnable;
use aprumo::wire::{EncodeError, MAX_JSON_INT, decode_input, encode_object, parse_uuid, uuid_text};
use aprumo_postgres::executor::{
    AggScope, Call, Caller, DimValue, ExecError, Executor, INBOX, ListFrom, Measured, Once,
    Outcome, RESERVED_KEY_PREFIX,
};
use aprumo_postgres::roles::Identity;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use sha2::{Digest, Sha256};

use crate::config::HttpConfig;
use crate::cursor;
use crate::pool::Pool;
use crate::token::{Invalid, Verified, verify};

/// Largest request body read, in bytes.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// What went wrong in a request, for the app's own logs. The client gets
/// the fixed answer only, never this.
#[derive(Debug)]
#[non_exhaustive]
pub enum Failure<'a> {
    /// The token was refused, and why.
    Token(&'a Invalid),
    /// No connection to the database.
    Connect,
    /// The executor refused or failed (a 500 is one of `Storage`, `Apply`,
    /// `UndeclaredEffect`, `CheckWrote`, `NoSuchRole`, `StoredValue`,
    /// `StoredPolicies`).
    Executor(&'a ExecError),
    /// A read Object could not be written as JSON (a 500).
    Encode(&'a EncodeError),
    /// A list's `next` could not be sealed into a cursor (a 500).
    Cursor,
    /// A grouped value of an aggregate does not fit JSON (an `Int` past
    /// `MAX_JSON_INT`; a 500).
    Grouped,
}

/// Where failures are reported.
type Report = Box<dyn Fn(&Failure<'_>) + Send + Sync>;

/// What every route shares.
pub struct Api {
    executor: Executor,
    config: HttpConfig,
    pool: Pool,
    report: Option<Report>,
}

impl Api {
    /// An API running `executor`'s Operations, trusting tokens as `config`
    /// says, on connections from `pool`.
    pub fn new(executor: Executor, config: HttpConfig, pool: Pool) -> Self {
        Self {
            executor,
            config,
            pool,
            report: None,
        }
    }

    /// Calls `report` with every refusal and failure (a refused token and
    /// why, a database that cannot be reached, the executor's error), for
    /// the app's logs. Without it, nothing is reported.
    pub fn report_to(mut self, report: impl Fn(&Failure<'_>) + Send + Sync + 'static) -> Self {
        self.report = Some(Box::new(report));
        self
    }

    fn report(&self, failure: Failure<'_>) {
        if let Some(report) = &self.report {
            report(&failure);
        }
    }
}

/// The router: a route per exposed Operation of `declarations`, plus the
/// base's.
pub fn router(api: Arc<Api>, declarations: &Declarations) -> Router {
    let mut router = Router::new();
    for run in declarations.runnables.iter().flatten() {
        let Some(route) = run.route else {
            continue;
        };
        let run: &'static Runnable = run;
        let path = format!("/r/{{root}}{route}");
        router = router.route(
            &path,
            post(
                move |state: State<Arc<Api>>,
                      Path(params): Path<Vec<(String, String)>>,
                      headers: HeaderMap,
                      body: Bytes| { call(state, run, params, headers, body) },
            ),
        );
    }
    // `expose: http(read)`: a GET of one Object, opt-in per type.
    for meta in declarations.types {
        let Some(route) = meta.read_route else {
            continue;
        };
        let meta: &'static TypeMeta = meta;
        let path = format!("/r/{{root}}{route}");
        router = router.route(
            &path,
            get(
                move |state: State<Arc<Api>>,
                      Path(params): Path<Vec<(String, String)>>,
                      headers: HeaderMap| async move {
                    never_cached(read(state, meta, params, headers).await)
                },
            ),
        );
        // A POST route that also matches `/<type>/{id}` (`/account/open`)
        // would win the GET with a 405: there the segment is the id, which
        // is malformed, so the GET answers like any malformed id.
        let prefix = route.trim_end_matches("{id}");
        let shadowing = declarations
            .runnables
            .iter()
            .flatten()
            .filter_map(|run| run.route)
            .filter_map(|r| r.strip_prefix(prefix).map(|segment| (r, segment)))
            .filter(|(_, segment)| !segment.contains('/') && !segment.starts_with('{'));
        for (static_route, segment) in shadowing {
            let segment = segment.to_owned();
            router = router.route(
                &format!("/r/{{root}}{static_route}"),
                get(
                    move |state: State<Arc<Api>>,
                          Path(mut params): Path<Vec<(String, String)>>,
                          headers: HeaderMap| async move {
                        params.push(("id".to_owned(), segment.clone()));
                        never_cached(read(state, meta, params, headers).await)
                    },
                ),
            );
        }
    }
    // Read models: `GET /r/{root}/views/<name>` (plan-leitura L2).
    for model in declarations.read_models {
        let model: &'static ReadModelMeta = model;
        let Some(meta) = declarations.types.iter().find(|t| t.path == model.on_path) else {
            continue;
        };
        router = router.route(
            &format!("/r/{{root}}/views/{}", model.name),
            get(
                move |state: State<Arc<Api>>,
                      Path(params): Path<Vec<(String, String)>>,
                      RawQuery(query): RawQuery,
                      headers: HeaderMap| async move {
                    never_cached(list(state, model, meta, params, query, headers).await)
                },
            ),
        );
    }
    // One's own messages (plan 0.3, R3).
    let inbox = |what: Inbox| {
        move |state: State<Arc<Api>>,
              Path(params): Path<Vec<(String, String)>>,
              RawQuery(query): RawQuery,
              headers: HeaderMap| async move {
            never_cached(messages(state, what, params, query, headers).await)
        }
    };
    router
        .route(
            &format!("/r/{{root}}/views/{INBOX}"),
            get(inbox(Inbox::List)),
        )
        .route("/r/{root}/messages/{id}", get(inbox(Inbox::Get)))
        .route("/r/{root}/messages/{id}/read", post(inbox(Inbox::Read)))
        .route(
            "/r/{root}/messages/{id}/archive",
            post(inbox(Inbox::Archive)),
        )
        .route("/r/{root}/grants/{id}/renounce", post(renounce))
        // Bodies above the limit are refused before anything is read.
        .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(api)
}

/// One call of an exposed Operation.
async fn call(
    State(api): State<Arc<Api>>,
    run: &'static Runnable,
    params: Vec<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // 1. The root of the path (malformed: not found).
    let Some(root) = param(&params, "root")
        .and_then(parse_uuid)
        .map(RootId::from_raw)
    else {
        return answer(Answer::NotFound);
    };
    // 2. The token, then its root against the path's.
    let token = match bearer(&headers) {
        Some(token) => verify(&api.config, token, SystemTime::now()).await,
        None => return answer(Answer::Unauthenticated),
    };
    let token = match token {
        Ok(token) => token,
        Err(invalid) => {
            api.report(Failure::Token(&invalid));
            return answer(Answer::Unauthenticated);
        }
    };
    if token.root != root {
        return answer(Answer::NotFound);
    }
    let Ok(mut leased) = api.pool.get().await else {
        api.report(Failure::Connect);
        return answer(Answer::Internal);
    };
    let response = run_call(
        &api,
        &mut leased.client,
        root,
        &token,
        run,
        &params,
        &headers,
        &body,
    )
    .await;
    api.pool.put(leased);
    response
}

/// Steps 3 to 7 of [`call`], on a connection.
#[allow(clippy::too_many_arguments)]
async fn run_call(
    api: &Api,
    client: &mut tokio_postgres::Client,
    root: RootId,
    token: &Verified,
    run: &'static Runnable,
    params: &[(String, String)],
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    // 3. Who calls: the identity table, never a claim.
    let caller = match caller(api, client, root, token).await {
        Ok(caller) => caller,
        Err(refusal) => return answer(refusal),
    };
    // 4. The Idempotency-Key: required, and never one of the base's own
    //    (`aprumo/...`, a handler's, plan 0.3 RV-28).
    let Some(key) = headers.get("idempotency-key").and_then(|k| k.to_str().ok()) else {
        return answer(Answer::BadRequest);
    };
    if key.starts_with(RESERVED_KEY_PREFIX) {
        return answer(Answer::BadRequest);
    }
    // 5. The body, strictly.
    if body.len() > MAX_BODY_BYTES {
        return answer(Answer::BadRequest);
    }
    let Ok(input) = decode_input(body, run.input) else {
        return answer(Answer::BadRequest);
    };
    // 6. `self`, from the path (malformed: not found, like missing).
    let this = match param(params, "id") {
        Some(id) => match parse_uuid(id) {
            Some(id) => Some(id),
            None => return answer(Answer::NotFound),
        },
        None => None,
    };
    // 7. Run.
    let once = Once {
        key,
        body_hash: Sha256::digest(body).into(),
    };
    let call = Call {
        root,
        caller,
        this,
        run,
        input,
        once: Some(once),
    };
    match api.executor.execute_call(client, call).await {
        Ok(outcome) => success(outcome, run.creates),
        Err(error) => {
            api.report(Failure::Executor(&error));
            answer(refusal(error))
        }
    }
}

/// `GET` of one Object (plan-leitura L1): root, token, identity, then the
/// executor's read. Refused, missing, malformed or under another root: the
/// same 404, byte for byte. No `Idempotency-Key`: nothing is written.
/// Next to `attrs`, `provenance` marks the values not written `direct` by
/// their own author (design §4, `wire::encode_object`): their origin and
/// how many authors, never who.
async fn read(
    State(api): State<Arc<Api>>,
    meta: &'static TypeMeta,
    params: Vec<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(root) = param(&params, "root")
        .and_then(parse_uuid)
        .map(RootId::from_raw)
    else {
        return answer(Answer::NotFound);
    };
    let token = match bearer(&headers) {
        Some(token) => verify(&api.config, token, SystemTime::now()).await,
        None => return answer(Answer::Unauthenticated),
    };
    let token = match token {
        Ok(token) => token,
        Err(invalid) => {
            api.report(Failure::Token(&invalid));
            return answer(Answer::Unauthenticated);
        }
    };
    if token.root != root {
        return answer(Answer::NotFound);
    }
    let Some(id) = param(&params, "id").and_then(parse_uuid) else {
        return answer(Answer::NotFound);
    };
    let Ok(mut leased) = api.pool.get().await else {
        api.report(Failure::Connect);
        return answer(Answer::Internal);
    };
    let response = read_on(&api, &mut leased.client, root, &token, meta, id).await;
    api.pool.put(leased);
    response
}

/// The executor's part of [`read`], on a connection.
async fn read_on(
    api: &Api,
    client: &mut tokio_postgres::Client,
    root: RootId,
    token: &Verified,
    meta: &'static TypeMeta,
    id: u128,
) -> Response {
    let caller = match caller(api, client, root, token).await {
        Ok(caller) => caller,
        Err(refusal) => return answer(refusal),
    };
    let object = match api.executor.read(client, root, caller, meta.name, id).await {
        Ok(object) => object,
        Err(error) => {
            api.report(Failure::Executor(&error));
            return answer(refusal(error));
        }
    };
    let body = match encode_object(&object, meta.attrs) {
        Ok(body) => body,
        Err(error) => {
            api.report(Failure::Encode(&error));
            return answer(Answer::Internal);
        }
    };
    let mut response = (StatusCode::OK, Body::from(body.to_string())).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// `GET /r/{root}/views/<name>?<filters>&cursor=...`: one page of a read
/// model. Root, token, identity, then the executor's list (the `view`
/// first, then the filters, then the cursor). The answer is
/// `{"rows": [{"id", "attrs"}], "next": "<cursor>" | null}`, `next` null
/// when no more remain; rows show the read model's `fields`, with
/// `provenance` for those of them it marks (`wire::encode_object`). Rows
/// and the answer may gain keys later. Never cached.
async fn list(
    State(api): State<Arc<Api>>,
    model: &'static ReadModelMeta,
    meta: &'static TypeMeta,
    params: Vec<(String, String)>,
    query: Option<String>,
    headers: HeaderMap,
) -> Response {
    let Some(root) = param(&params, "root")
        .and_then(parse_uuid)
        .map(RootId::from_raw)
    else {
        return answer(Answer::NotFound);
    };
    let token = match bearer(&headers) {
        Some(token) => verify(&api.config, token, SystemTime::now()).await,
        None => return answer(Answer::Unauthenticated),
    };
    let token = match token {
        Ok(token) => token,
        Err(invalid) => {
            api.report(Failure::Token(&invalid));
            return answer(Answer::Unauthenticated);
        }
    };
    if token.root != root {
        return answer(Answer::NotFound);
    }
    // The query: `cursor` (at most once) and the filters.
    let mut cursors = Vec::new();
    let mut filters = Vec::new();
    for (name, value) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        if name == "cursor" {
            cursors.push(value.into_owned());
        } else {
            filters.push((name.into_owned(), value.into_owned()));
        }
    }
    let Ok(mut leased) = api.pool.get().await else {
        api.report(Failure::Connect);
        return answer(Answer::Internal);
    };
    if let ReadScope::Aggregate(_) = model.scope {
        let response = aggregate_on(
            &api,
            &mut leased.client,
            root,
            &token,
            model,
            &filters,
            &cursors,
        )
        .await;
        api.pool.put(leased);
        return response;
    }
    let response = list_on(
        &api,
        &mut leased.client,
        root,
        &token,
        model,
        meta,
        &filters,
        &cursors,
    )
    .await;
    api.pool.put(leased);
    response
}

/// The executor's part of [`list`], on a connection.
#[allow(clippy::too_many_arguments)]
async fn list_on(
    api: &Api,
    client: &mut tokio_postgres::Client,
    root: RootId,
    token: &Verified,
    model: &'static ReadModelMeta,
    meta: &'static TypeMeta,
    filters: &[(String, String)],
    cursors: &[String],
) -> Response {
    let caller = match caller(api, client, root, token).await {
        Ok(caller) => caller,
        Err(refusal) => return answer(refusal),
    };
    let context = cursor::Context {
        root,
        actor: caller.actor,
        read_model: model.name,
        order: model.order.name(),
        filters,
    };
    let now = SystemTime::now();
    let mut keys = vec![&api.config.cursor_key];
    keys.extend(api.config.previous_cursor_key.as_ref());
    let from = match cursors {
        [] => ListFrom::Start,
        [text] => {
            cursor::open(&keys, &context, text, now).map_or(ListFrom::BadCursor, ListFrom::After)
        }
        _ => ListFrom::BadCursor,
    };
    let page = match api
        .executor
        .list(client, root, caller, model.name, filters, from)
        .await
    {
        Ok(page) => page,
        Err(error) => {
            api.report(Failure::Executor(&error));
            return answer(refusal(error));
        }
    };
    let shown: Vec<AttrMeta> = meta
        .attrs
        .iter()
        .filter(|a| model.fields.contains(&a.name))
        .copied()
        .collect();
    let mut rows = Vec::with_capacity(page.rows.len());
    for row in &page.rows {
        match encode_object(row, &shown) {
            Ok(json) => rows.push(json),
            Err(error) => {
                api.report(Failure::Encode(&error));
                return answer(Answer::Internal);
            }
        }
    }
    let mut body = serde_json::json!({ "rows": rows, "next": null });
    if let Some(next) = page.next {
        let Ok(sealed) = cursor::seal(&api.config.cursor_key, &context, next, now) else {
            api.report(Failure::Cursor);
            return answer(Answer::Internal);
        };
        body["next"] = serde_json::Value::String(sealed);
    }
    let mut response = (StatusCode::OK, Body::from(body.to_string())).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// `GET /r/{root}/views/<aggregate>?by=<dims>&<dim>=<value>` (plan-leitura
/// L4): `by` exactly once (comma-separated canonical names, any order;
/// empty: the grand total), filters on the combo's dimensions. The answer
/// is `{"scopes": [{"scope": "root" | "<id>", "groups": [{"dims": {...},
/// "measures": {...}}], "truncated": bool}]}`; counts and sums are decimal
/// strings, money `{"minor", "currency"}`. Anything malformed: the same
/// 400; too large: 422 `aggregate_too_large`; past the hourly ceiling: 429.
#[allow(clippy::too_many_arguments)]
async fn aggregate_on(
    api: &Api,
    client: &mut tokio_postgres::Client,
    root: RootId,
    token: &Verified,
    model: &'static ReadModelMeta,
    params: &[(String, String)],
    cursors: &[String],
) -> Response {
    let caller = match caller(api, client, root, token).await {
        Ok(caller) => caller,
        Err(refusal) => return answer(refusal),
    };
    // No cursor here; `by` once; the rest are filters (the executor
    // refuses them after the view, the same 400).
    let by: Vec<&String> = params
        .iter()
        .filter(|(n, _)| n == "by")
        .map(|(_, v)| v)
        .collect();
    let filters: Vec<(String, String)> =
        params.iter().filter(|(n, _)| n != "by").cloned().collect();
    // A malformed query still goes through the executor, so the view is
    // checked first (403 before 400): a repeated name is its 400, before
    // anything is counted or written.
    let malformed = !cursors.is_empty() || by.len() != 1;
    let combo: Vec<String> = match by.first() {
        _ if malformed => vec![String::new(), String::new()],
        Some(text) if !text.is_empty() => text.split(',').map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let aggregated = match api
        .executor
        .aggregate(client, root, caller, model.name, &combo, &filters)
        .await
    {
        Ok(aggregated) => aggregated,
        Err(error) => {
            api.report(Failure::Executor(&error));
            return answer(refusal(error));
        }
    };
    let mut scopes = Vec::with_capacity(aggregated.scopes.len());
    for block in &aggregated.scopes {
        let mut groups = Vec::with_capacity(block.groups.len());
        for group in &block.groups {
            let mut dims = serde_json::Map::new();
            for (name, value) in &group.dims {
                // An `Int` past what JSON carries exactly: never sent rounded.
                let Some(json) = dim_json(value) else {
                    api.report(Failure::Grouped);
                    return answer(Answer::Internal);
                };
                dims.insert((*name).to_owned(), json);
            }
            let measures: serde_json::Map<String, serde_json::Value> = group
                .measures
                .iter()
                .map(|(name, value)| (name.clone(), measure_json(value)))
                .collect();
            groups.push(serde_json::json!({ "dims": dims, "measures": measures }));
        }
        let scope = match block.scope {
            AggScope::Root => "root".to_owned(),
            AggScope::Object(id) => uuid_text(id),
        };
        scopes.push(
            serde_json::json!({ "scope": scope, "groups": groups, "truncated": block.truncated }),
        );
    }
    let body = serde_json::json!({ "scopes": scopes });
    let mut response = (StatusCode::OK, Body::from(body.to_string())).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// A dimension's value in the strict JSON of attributes (G5): an `Int` a
/// JSON integer with |n| <= `MAX_JSON_INT` (`None` past it), a period
/// `AAAA`, `AAAA-MM` or `AAAA-MM-DD`.
fn dim_json(value: &DimValue) -> Option<serde_json::Value> {
    Some(match value {
        DimValue::Null => serde_json::Value::Null,
        DimValue::Bool(b) => serde_json::Value::Bool(*b),
        DimValue::Int(n) if n.unsigned_abs() <= MAX_JSON_INT.unsigned_abs() => {
            serde_json::Value::from(*n)
        }
        DimValue::Int(_) => return None,
        DimValue::Text(t) | DimValue::Period(t) => serde_json::Value::String(t.clone()),
    })
}

/// A measure in strict JSON: decimal strings, money with its currency.
fn measure_json(value: &Measured) -> serde_json::Value {
    match value {
        Measured::Count(n) => serde_json::Value::String(n.to_string()),
        Measured::Sum(n) => serde_json::Value::String(n.to_string()),
        Measured::Money { minor, currency } => {
            serde_json::json!({ "minor": minor.to_string(), "currency": currency })
        }
    }
}

/// Every answer of a read, refusals included: never stored by a cache,
/// and varying by who asks.
fn never_cached(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::VARY, HeaderValue::from_static("authorization"));
    response
}

/// `grant.renounce`: the caller renounces a grant given to it.
async fn renounce(
    State(api): State<Arc<Api>>,
    Path((root, link)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(root) = parse_uuid(&root).map(RootId::from_raw) else {
        return answer(Answer::NotFound);
    };
    let token = match bearer(&headers) {
        Some(token) => verify(&api.config, token, SystemTime::now()).await,
        None => return answer(Answer::Unauthenticated),
    };
    let token = match token {
        Ok(token) => token,
        Err(invalid) => {
            api.report(Failure::Token(&invalid));
            return answer(Answer::Unauthenticated);
        }
    };
    if token.root != root {
        return answer(Answer::NotFound);
    }
    let Some(link) = parse_uuid(&link) else {
        return answer(Answer::NotFound);
    };
    let Ok(mut leased) = api.pool.get().await else {
        api.report(Failure::Connect);
        return answer(Answer::Internal);
    };
    let client = &mut leased.client;
    let response = match caller(&api, client, root, &token).await {
        Err(refusal) => answer(refusal),
        Ok(caller) => match api
            .executor
            .renounce_grant(client, root, caller, link)
            .await
        {
            Ok(event) => success(
                Outcome {
                    event,
                    created: None,
                },
                false,
            ),
            Err(error) => {
                api.report(Failure::Executor(&error));
                answer(refusal(error))
            }
        },
    };
    api.pool.put(leased);
    response
}

/// What a route of one's own messages does.
#[derive(Clone, Copy, Debug)]
enum Inbox {
    /// `GET /r/{root}/views/aprumo.inbox[?cursor=...]`: a page,
    /// `{"rows": [...], "next": <cursor> | null}`.
    List,
    /// `GET /r/{root}/messages/{id}`: one message.
    Get,
    /// `POST /r/{root}/messages/{id}/read`.
    Read,
    /// `POST /r/{root}/messages/{id}/archive`.
    Archive,
}

/// One's own messages. The same gate for all four: a token of the root,
/// then the executor's (a person, not an agent, with `aprumo.inbox_own`:
/// 403 otherwise, whatever the id or the query); another's message and
/// none are the same 404, an id that is not one too. The list takes only
/// `cursor`, the others no query (400, after the gate).
async fn messages(
    State(api): State<Arc<Api>>,
    what: Inbox,
    params: Vec<(String, String)>,
    query: Option<String>,
    headers: HeaderMap,
) -> Response {
    let Some(root) = param(&params, "root")
        .and_then(parse_uuid)
        .map(RootId::from_raw)
    else {
        return answer(Answer::NotFound);
    };
    let token = match bearer(&headers) {
        Some(token) => verify(&api.config, token, SystemTime::now()).await,
        None => return answer(Answer::Unauthenticated),
    };
    let token = match token {
        Ok(token) => token,
        Err(invalid) => {
            api.report(Failure::Token(&invalid));
            return answer(Answer::Unauthenticated);
        }
    };
    if token.root != root {
        return answer(Answer::NotFound);
    }
    // Nothing about the request is answered before the gate (review R3):
    // an id that is not one is looked for as [`NO_MESSAGE`], which no
    // message has (the same 404), and a query the route does not take is
    // a 400 the executor gives after its gate.
    let id = match what {
        Inbox::List => None,
        _ => Some(
            param(&params, "id")
                .and_then(parse_uuid)
                .unwrap_or(NO_MESSAGE),
        ),
    };
    let mut cursors = Vec::new();
    let mut refused_query = false;
    for (name, value) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        if name != "cursor" || id.is_some() {
            refused_query = true;
            continue;
        }
        cursors.push(value.into_owned());
    }
    if refused_query {
        cursors.clear();
    }
    let Ok(mut leased) = api.pool.get().await else {
        api.report(Failure::Connect);
        return answer(Answer::Internal);
    };
    let asked = Asked {
        what,
        id,
        cursors: &cursors,
        refused_query,
    };
    let response = messages_on(&api, &mut leased.client, root, &token, asked).await;
    api.pool.put(leased);
    response
}

/// The id no message has (the nil UUID: ids are UUIDv7): what an id that
/// does not parse is looked for as, so it gets the same answers as a
/// message that never was.
const NO_MESSAGE: u128 = 0;

/// What a request to [`messages`] asks.
struct Asked<'a> {
    what: Inbox,
    id: Option<u128>,
    cursors: &'a [String],
    /// A query parameter the route does not take: 400 after the gate.
    refused_query: bool,
}

/// The executor's part of [`messages`], on a connection.
async fn messages_on(
    api: &Api,
    client: &mut tokio_postgres::Client,
    root: RootId,
    token: &Verified,
    asked: Asked<'_>,
) -> Response {
    let Asked {
        what,
        id,
        cursors,
        refused_query,
    } = asked;
    let caller = match caller(api, client, root, token).await {
        Ok(caller) => caller,
        Err(refusal) => return answer(refusal),
    };
    if refused_query {
        // The executor's gate first (403), then the 400 of a page asked
        // from nowhere.
        let refused = api
            .executor
            .inbox(client, root, caller, ListFrom::BadCursor)
            .await;
        let error = match refused {
            Ok(_) => ExecError::BadCursor,
            Err(error) => error,
        };
        api.report(Failure::Executor(&error));
        return answer(refusal(error));
    }
    let context = cursor::Context {
        root,
        actor: caller.actor,
        read_model: INBOX,
        order: "id_desc",
        filters: &[],
    };
    let now = SystemTime::now();
    let result = match (what, id) {
        (Inbox::List, _) => {
            let mut keys = vec![&api.config.cursor_key];
            keys.extend(api.config.previous_cursor_key.as_ref());
            let from = match cursors {
                [] => ListFrom::Start,
                [text] => cursor::open(&keys, &context, text, now)
                    .map_or(ListFrom::BadCursor, ListFrom::After),
                _ => ListFrom::BadCursor,
            };
            api.executor
                .inbox(client, root, caller, from)
                .await
                .map(|page| {
                    let rows: Vec<serde_json::Value> =
                        page.rows.iter().map(|m| m.to_json()).collect();
                    (serde_json::json!({ "rows": rows, "next": null }), page.next)
                })
        }
        (Inbox::Get, Some(id)) => api
            .executor
            .message(client, root, caller, id)
            .await
            .map(|m| (m.to_json(), None)),
        (Inbox::Read, Some(id)) => {
            let read = api.executor.read_message(client, root, caller, id).await;
            return marked(api, read);
        }
        (Inbox::Archive, Some(id)) => {
            let archived = api.executor.archive_message(client, root, caller, id).await;
            return marked(api, archived);
        }
        (_, None) => return answer(Answer::NotFound),
    };
    let (mut body, next) = match result {
        Ok(found) => found,
        Err(error) => {
            api.report(Failure::Executor(&error));
            return answer(refusal(error));
        }
    };
    if let Some(next) = next {
        let Ok(sealed) = cursor::seal(&api.config.cursor_key, &context, next, now) else {
            api.report(Failure::Cursor);
            return answer(Answer::Internal);
        };
        body["next"] = serde_json::Value::String(sealed);
    }
    let mut response = (StatusCode::OK, Body::from(body.to_string())).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// The answer of a message marked read or archived.
fn marked(api: &Api, result: Result<u64, ExecError>) -> Response {
    match result {
        Ok(event) => success(
            Outcome {
                event,
                created: None,
            },
            false,
        ),
        Err(error) => {
            api.report(Failure::Executor(&error));
            answer(refusal(error))
        }
    }
}

/// The caller a token stands for: its subject's principal, or an agent
/// (its own identity, `act`) acting for that person.
async fn caller(
    api: &Api,
    client: &mut tokio_postgres::Client,
    root: RootId,
    token: &Verified,
) -> Result<Caller, Answer> {
    let identity = Identity {
        iss: &token.iss,
        sub: &token.sub,
    };
    let internal = |error: ExecError| {
        api.report(Failure::Executor(&error));
        Answer::Internal
    };
    let subject = api
        .executor
        .principal_for(client, root, identity)
        .await
        .map_err(internal)?
        .ok_or(Answer::Unauthenticated)?;
    let Some((act_iss, act_sub)) = &token.act else {
        return Ok(Caller {
            root,
            actor: Actor {
                principal: subject,
                on_behalf_of: None,
            },
            step_up_at: token.step_up_at,
        });
    };
    let agent = api
        .executor
        .principal_for(
            client,
            root,
            Identity {
                iss: act_iss,
                sub: act_sub,
            },
        )
        .await
        .map_err(internal)?
        .ok_or(Answer::Unauthenticated)?;
    if agent.kind != PrincipalKind::Agent || subject.kind != PrincipalKind::Person {
        return Err(Answer::Unauthenticated);
    }
    Ok(Caller {
        root,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(Delegator::Person(subject.id)),
        },
        // Agents never step up.
        step_up_at: None,
    })
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// The token of `Authorization: Bearer <token>` (the scheme in any case).
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then_some(token)
}

/// The fixed answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    BadRequest,
    Unauthenticated,
    StepUp,
    Forbidden,
    NotFound,
    Conflict,
    Invariant(&'static str),
    Unprocessable(&'static str),
    TooMany,
    TooManyPending,
    TooManyWaiting,
    Internal,
}

fn refusal(error: ExecError) -> Answer {
    match error {
        ExecError::NotFound => Answer::NotFound,
        ExecError::Conflict => Answer::Conflict,
        ExecError::Denied => Answer::Forbidden,
        ExecError::Unauthenticated => Answer::Unauthenticated,
        ExecError::StepUpRequired => Answer::StepUp,
        ExecError::InvariantViolated { attr, .. } => Answer::Invariant(attr),
        ExecError::CheckFailed => Answer::Unprocessable("check_failed"),
        ExecError::TooManyWrites => Answer::Unprocessable("too_many_writes"),
        // The paths may go through Objects the caller cannot read: how many
        // there are is not its to know.
        ExecError::TooManyReads => Answer::Conflict,
        ExecError::TooDeep => Answer::Unprocessable("too_deep"),
        ExecError::IdempotencyMismatch => Answer::Unprocessable("idempotency_key_reused"),
        ExecError::BadIdempotencyKey
        | ExecError::Input(_)
        | ExecError::BadFilter
        | ExecError::BadCursor => Answer::BadRequest,
        ExecError::AggregateTooLarge => Answer::Unprocessable("aggregate_too_large"),
        ExecError::RateLimited => Answer::TooMany,
        ExecError::TooManyPending => Answer::TooManyPending,
        ExecError::TooManyWaiting => Answer::TooManyWaiting,
        ExecError::NoSuchRole
        | ExecError::UndeclaredEffect
        | ExecError::CheckWrote
        | ExecError::Apply(_)
        | ExecError::StoredValue { .. }
        | ExecError::StoredProvenance { .. }
        | ExecError::StoredOrigin { .. }
        | ExecError::StoredPolicies { .. }
        | ExecError::Storage(_) => Answer::Internal,
    }
}

/// A fixed answer: status, `content-type: application/json`, and a fixed
/// body (and `WWW-Authenticate` for 401). Nothing else varies.
fn answer(answer: Answer) -> Response {
    let (status, body) = match answer {
        Answer::BadRequest => (
            StatusCode::BAD_REQUEST,
            r#"{"error":"bad_request"}"#.to_owned(),
        ),
        Answer::Unauthenticated | Answer::StepUp => (
            StatusCode::UNAUTHORIZED,
            r#"{"error":"unauthenticated"}"#.to_owned(),
        ),
        Answer::Forbidden => (StatusCode::FORBIDDEN, r#"{"error":"forbidden"}"#.to_owned()),
        Answer::NotFound => (StatusCode::NOT_FOUND, r#"{"error":"not_found"}"#.to_owned()),
        Answer::Conflict => (StatusCode::CONFLICT, r#"{"error":"conflict"}"#.to_owned()),
        Answer::Invariant(attr) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({ "error": "invariant", "attr": attr }).to_string(),
        ),
        Answer::Unprocessable(what) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({ "error": what }).to_string(),
        ),
        Answer::TooMany => (
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":"rate_limited"}"#.to_owned(),
        ),
        // The root reached its ceiling of pending handler runs (plan 0.3,
        // RV-22): the same bytes always.
        Answer::TooManyPending => (
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":"too_many_pending"}"#.to_owned(),
        ),
        // Its ceiling of handler runs of an `after` waiting for their time
        // (D-0068), apart from the queue: the same bytes always.
        Answer::TooManyWaiting => (
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":"too_many_waiting"}"#.to_owned(),
        ),
        Answer::Internal => (
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"error":"internal"}"#.to_owned(),
        ),
    };
    let mut response = (status, Body::from(body)).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    match answer {
        Answer::Unauthenticated => {
            headers.insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static(r#"Bearer error="invalid_token""#),
            );
        }
        Answer::StepUp => {
            headers.insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static(r#"Bearer error="insufficient_user_authentication""#),
            );
        }
        _ => {}
    }
    response
}

/// Success: status and ids only (never attributes).
fn success(outcome: Outcome, created: bool) -> Response {
    let mut body = serde_json::json!({ "event": outcome.event.to_string() });
    if let (true, Some(id)) = (created, outcome.created) {
        body["id"] = serde_json::Value::String(uuid_text(id));
    }
    let mut response = (StatusCode::OK, Body::from(body.to_string())).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

// Handlers must be Send: so must be the executor's future (no RefCell
// held across an await). This fails to compile otherwise.
#[allow(dead_code)]
fn executor_future_is_send(
    api: &'static Api,
    client: &'static mut tokio_postgres::Client,
    call: Call<'static>,
) {
    fn is_send<T: Send>(_: T) {}
    is_send(api.executor.execute_call(client, call));
}
