//! The HTTP layer on Postgres 17: answers that must be equal byte for byte,
//! and the attacks of the plan (M5b).

#[path = "../../aprumo-postgres/tests/common/mod.rs"]
mod common;

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::wire::uuid_text;
use aprumo_axum::config::{HttpConfig, HttpSettings, Issuer, IssuerKeys, RootSource};
use aprumo_axum::keys::{FetchFuture, KeySource};
use aprumo_axum::pool::Pool;
use aprumo_axum::routes::{Api, router};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, Executor, IdentityOf};
use aprumo_postgres::roles::Identity;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{ROOT_A, ROOT_B, Role, TestDb, TestResult, run};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use tower::ServiceExt;

mod app {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Folder {
        attrs: { name: Text, body: Text init "" },
        parent: Folder,
        permissions: { read: editing, reference: editing, create: editing },
        ops: [nest, write, share, copy, purge],
    }}
    define_link! { Share: Folder -> Person, grant(editing) }

    // Agents may nest (the `act` test, plan 0.4 C1).
    define_operation! { nest on Folder, group: editing, creates: true, agents: allow,
        input: { name: Text max 50, parent: Id },
        uses: { parent: input.parent => create },
    }
    define_operation! { write on Folder, group: editing,
        input: { body: Text max 200 },
        triggers: [noted],
        apply: |folder, input| folder.set_body(input.body.clone()),
    }
    define_operation! { share on Folder, group: editing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Share) },
        apply: |_folder, _input, who| who.link_share(),
    }
    // Reads another folder (a target with `read`).
    define_operation! { copy on Folder, group: editing,
        input: { from: Id },
        uses: { from: input.from => read },
        triggers: [reminded],
    }
    define_operation! { purge on Folder, group: admin, sensitive: true }
    define_role! { owner: [editing, admin, aprumo.inbox_own] }
    // Each write leaves one outbox row (the pending ceiling's test).
    define_handler! { noted, on: folder.write, as: causer,
        uses: { f: self => reference },
        do: |_ev, f| { guard!(f.id() == f.id())?; Ok(()) },
    }

    // Each copy leaves one row waiting an hour (the waiting ceiling's
    // test).
    define_handler! { reminded, on: folder.copy, after: 1h, as: causer,
        uses: { f: self => reference },
        do: |_ev, f| { guard!(f.id() == f.id())?; Ok(()) },
    }

    catalog! {
        types: [Folder],
        links: [Share],
        operations: [folder.nest, folder.write, folder.share, folder.copy, folder.purge],
        roles: [owner],
        handlers: [noted, reminded],
        role_admin: admin,
    }
}

const ISS: &str = "https://idp.example";
const AUD: &str = "https://api.example";
const ANA: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x300,
};

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

struct Fixed(Vec<u8>);

impl KeySource for Fixed {
    fn fetch(&self) -> FetchFuture<'_> {
        let body = self.0.clone();
        Box::pin(async move { Ok(body) })
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A token for `sub` in `root`, with `extra` claims.
fn token(sub: &str, root: u128, extra: Value) -> String {
    let mut claims = json!({
        "iss": ISS, "sub": sub, "aud": [AUD], "iat": now(), "exp": now() + 300, "root": uuid_text(root),
    });
    if let (Some(claims), Some(extra)) = (claims.as_object_mut(), extra.as_object()) {
        claims.extend(extra.clone());
    }
    let head =
        URL_SAFE_NO_PAD.encode(json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "k1" }).to_string());
    let body = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signed = format!("{head}.{body}");
    let signature = key().sign(signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

struct Server {
    router: Router,
    db: TestDb,
    top: u128,
    bruno: Principal,
    /// The agent signing in as `agent` (no delegation yet).
    agent: Principal,
    /// What the API reported (`Api::report_to`), as `Debug` text.
    reported: Arc<std::sync::Mutex<Vec<String>>>,
}

/// Ana owns the root; Bruno can sign in with no role; a top folder.
async fn server() -> Result<Server, Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            ROOT_A,
            "",
            ANA,
            "owner",
            Identity {
                iss: ISS,
                sub: "ana",
            },
        )
        .await?;
    let ana = Caller {
        root: ROOT_A,
        actor: Actor {
            principal: ANA,
            on_behalf_of: None,
        },
        step_up_at: Some(SystemTime::now()),
    };
    let (_, bruno) = executor
        .add_identity(
            &mut client,
            ROOT_A,
            ana,
            Identity {
                iss: ISS,
                sub: "bruno",
            },
            IdentityOf::New(PrincipalKind::Person),
        )
        .await?;
    let (_, agent) = executor
        .add_identity(
            &mut client,
            ROOT_A,
            ana,
            Identity {
                iss: ISS,
                sub: "agent",
            },
            IdentityOf::New(PrincipalKind::Agent),
        )
        .await?;
    let top = aprumo_postgres::new_id()?;
    let tx = begin_root(&mut client, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'Folder', '{\"name\": \"top\", \"body\": \"\"}')",
        &[&uuid_text(ROOT_A.raw()), &uuid_text(top)],
    )
    .await?;
    tx.commit().await?;

    let jwks = json!({ "keys": [{
        "kty": "OKP", "crv": "Ed25519", "kid": "k1", "use": "sig", "alg": "EdDSA",
        "x": URL_SAFE_NO_PAD.encode(key().verifying_key().as_bytes()),
    }]});
    let config = HttpConfig::new(HttpSettings {
        api_audience: AUD.into(),
        issuers: vec![Issuer {
            iss: ISS.into(),
            keys: IssuerKeys::Source(Box::new(Fixed(jwks.to_string().into_bytes()))),
        }],
        root: RootSource::Claim("root".into()),
        step_up_acr: "urn:step-up".into(),
        step_up_window: Duration::from_secs(60),
        clock_skew: Duration::from_secs(30),
        max_token_lifetime: Duration::from_secs(3600),
        egress_proxy: None,
        cursor_key: aprumo_axum::cursor::CursorKey::new([7; 32]),
        previous_cursor_key: None,
    })?;
    let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = reported.clone();
    let api = Api::new(executor, config, Pool::new(db.app_config())).report_to(move |failure| {
        if let Ok(mut seen) = sink.lock() {
            seen.push(format!("{failure:?}"));
        }
    });
    Ok(Server {
        router: router(Arc::new(api), &app::DECLARATIONS),
        db,
        top,
        bruno,
        agent,
        reported,
    })
}

/// An HTTP answer, whole.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

static NEXT_KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn fresh_key() -> String {
    format!(
        "key-{}",
        NEXT_KEY.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

async fn post(
    router: &Router,
    path: &str,
    token: Option<&str>,
    key: Option<&str>,
    body: &str,
) -> Result<Answer, Box<dyn Error>> {
    let mut request = Request::post(path).header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_owned()))?)
        .await?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 1 << 20).await?.to_vec();
    Ok(Answer {
        status,
        headers,
        body,
    })
}

/// Ana creates a folder under `parent`.
async fn nest(s: &Server, who: &str, parent: u128) -> Result<Answer, Box<dyn Error>> {
    post(
        &s.router,
        &format!("/r/{}/folder/nest", uuid_text(ROOT_A.raw())),
        Some(&token(who, ROOT_A.raw(), json!({}))),
        Some(&fresh_key()),
        &json!({ "name": "f", "parent": uuid_text(parent) }).to_string(),
    )
    .await
}

fn created(answer: &Answer) -> Result<u128, Box<dyn Error>> {
    let id = answer.json()["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or("no id")?;
    Ok(aprumo::wire::parse_uuid(&id).ok_or("bad id")?)
}

fn root_path(rest: &str) -> String {
    format!("/r/{}{rest}", uuid_text(ROOT_A.raw()))
}

#[test]
fn what_the_caller_cannot_know_is_answered_the_same_byte_for_byte() -> TestResult {
    run(async {
        let s = server().await?;
        let a = created(&nest(&s, "ana", s.top).await?)?;
        let b = created(&nest(&s, "ana", s.top).await?)?;
        // Bruno may edit A (a grant), nothing else.
        let share = post(
            &s.router,
            &root_path(&format!("/folder/{}/share", uuid_text(a))),
            Some(&token("ana", ROOT_A.raw(), json!({}))),
            Some(&fresh_key()),
            &json!({ "who": uuid_text(s.bruno.id) }).to_string(),
        )
        .await?;
        assert_eq!(share.status, StatusCode::OK, "{:?}", share.json());
        let bruno = token("bruno", ROOT_A.raw(), json!({}));
        let missing = a ^ 0xffff;

        // `self` refused vs missing: 404, the same bytes.
        let write = |id: u128| {
            let router = s.router.clone();
            let bruno = bruno.clone();
            async move {
                post(
                    &router,
                    &root_path(&format!("/folder/{}/write", uuid_text(id))),
                    Some(&bruno),
                    Some("same-key"),
                    r#"{"body": "x"}"#,
                )
                .await
            }
        };
        let refused = write(b).await?;
        assert_eq!(refused.status, StatusCode::NOT_FOUND);
        assert_eq!(refused, write(missing).await?);

        // A target without read vs missing: 409, the same bytes.
        let copy = |from: u128| {
            let router = s.router.clone();
            let bruno = bruno.clone();
            async move {
                post(
                    &router,
                    &root_path(&format!("/folder/{}/copy", uuid_text(a))),
                    Some(&bruno),
                    Some(&fresh_key()),
                    &json!({ "from": uuid_text(from) }).to_string(),
                )
                .await
            }
        };
        let unreadable = copy(b).await?;
        assert_eq!(unreadable.status, StatusCode::CONFLICT);
        assert_eq!(unreadable, copy(missing).await?);

        // Creating under an inaccessible parent vs a missing one: the same.
        let under_b = nest(&s, "bruno", b).await?;
        assert_eq!(under_b.status, StatusCode::CONFLICT);
        assert_eq!(under_b, nest(&s, "bruno", missing).await?);
        // And where he may, it works.
        assert_eq!(nest(&s, "bruno", a).await?.status, StatusCode::OK);
        s.db.drop().await
    })
}

#[test]
fn tokens_and_identities_are_checked_before_anything() -> TestResult {
    run(async {
        let s = server().await?;
        let path = root_path(&format!("/folder/{}/write", uuid_text(s.top)));
        let body = r#"{"body": "x"}"#;
        let unauthenticated = |a: &Answer| {
            a.status == StatusCode::UNAUTHORIZED
                && a.headers
                    .get("www-authenticate")
                    .and_then(|v| v.to_str().ok())
                    == Some(r#"Bearer error="invalid_token""#)
        };
        // No token; an identity not linked; alg none.
        let none = post(&s.router, &path, None, Some("k"), body).await?;
        assert!(unauthenticated(&none), "{none:?}");
        let stranger = post(
            &s.router,
            &path,
            Some(&token("carla", ROOT_A.raw(), json!({}))),
            Some("k"),
            body,
        )
        .await?;
        assert!(unauthenticated(&stranger), "{stranger:?}");
        let unsigned = {
            let head = URL_SAFE_NO_PAD
                .encode(json!({ "alg": "none", "typ": "at+jwt", "kid": "k1" }).to_string());
            let claims = json!({ "iss": ISS, "sub": "ana", "aud": [AUD], "iat": now(), "exp": now() + 300, "root": uuid_text(ROOT_A.raw()) });
            format!("{head}.{}.", URL_SAFE_NO_PAD.encode(claims.to_string()))
        };
        assert!(unauthenticated(
            &post(&s.router, &path, Some(&unsigned), Some("k"), body).await?
        ));
        // An agent claiming to act for Ana with no delegation.
        let forged = token("ana", ROOT_A.raw(), json!({ "act": { "sub": "agent" } }));
        assert!(unauthenticated(
            &post(&s.router, &path, Some(&forged), Some("k"), body).await?
        ));
        // A token for another root: the same 404 as a missing Object.
        let elsewhere = token("ana", ROOT_B.raw(), json!({}));
        let other_root = post(&s.router, &path, Some(&elsewhere), Some("k"), body).await?;
        let missing = post(
            &s.router,
            &root_path(&format!("/folder/{}/write", uuid_text(s.top ^ 0xffff))),
            Some(&token("ana", ROOT_A.raw(), json!({}))),
            Some("k-missing"),
            body,
        )
        .await?;
        assert_eq!(other_root.status, StatusCode::NOT_FOUND);
        assert_eq!(other_root, missing);
        // The scheme is case-insensitive.
        let request = Request::post(&path)
            .header(
                "authorization",
                format!("bearer {}", token("ana", ROOT_A.raw(), json!({}))),
            )
            .header("idempotency-key", "k-lower")
            .body(Body::from(body))?;
        assert_eq!(
            s.router.clone().oneshot(request).await?.status(),
            StatusCode::OK
        );
        s.db.drop().await
    })
}

#[test]
fn an_act_other_than_the_registered_one_is_401() -> TestResult {
    run(async {
        let s = server().await?;
        let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
        let mut client = s.db.connect_as(Role::App).await?;
        let ana = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: ANA,
                on_behalf_of: None,
            },
            step_up_at: Some(SystemTime::now()),
        };
        // Another agent that signs in, with no delegation from anyone.
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                ana,
                Identity {
                    iss: ISS,
                    sub: "other-agent",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        // Ana delegates `editing` to `agent`: that is the registered `act`.
        let soon = SystemTime::now() + Duration::from_secs(3600);
        executor
            .delegate(&mut client, ROOT_A, ana, s.agent, &["editing"], soon)
            .await?;
        let path = root_path("/folder/nest");
        let body = json!({ "name": "f", "parent": uuid_text(s.top) }).to_string();
        let as_token = async |sub: &str, act: Value| {
            let token = token(sub, ROOT_A.raw(), act);
            post(&s.router, &path, Some(&token), Some(&fresh_key()), &body).await
        };
        // The positive control: Ana's agent, as registered, nests.
        let registered = as_token("ana", json!({ "act": { "sub": "agent" } })).await?;
        assert_eq!(registered.status, StatusCode::OK, "{registered:?}");
        // What a stranger gets: the 401 every other case must equal, byte
        // for byte.
        let stranger = as_token("carla", json!({})).await?;
        assert_eq!(stranger.status, StatusCode::UNAUTHORIZED, "{stranger:?}");
        let cases = [
            // An agent that signs in, but Ana never delegated to it.
            ("ana", json!({ "act": { "sub": "other-agent" } })),
            // The registered agent, for someone who never delegated to it.
            ("bruno", json!({ "act": { "sub": "agent" } })),
            // An `act` naming a person (Bruno), not an agent.
            ("ana", json!({ "act": { "sub": "bruno" } })),
            // An `act` no identity is linked to.
            ("ana", json!({ "act": { "sub": "nobody" } })),
            // The registered agent as the subject, acting for Ana.
            ("agent", json!({ "act": { "sub": "ana" } })),
        ];
        for (sub, act) in cases {
            let answer = as_token(sub, act.clone()).await?;
            assert_eq!(answer, stranger, "{sub} with {act}");
        }
        // The same 401 before the body is looked at: a parent that does
        // not exist.
        let missing_parent =
            json!({ "name": "f", "parent": uuid_text(s.top ^ 0xffff) }).to_string();
        let forged = token(
            "ana",
            ROOT_A.raw(),
            json!({ "act": { "sub": "other-agent" } }),
        );
        let answer = post(
            &s.router,
            &path,
            Some(&forged),
            Some(&fresh_key()),
            &missing_parent,
        )
        .await?;
        assert_eq!(answer, stranger);
        // A GET: the same 401 as a stranger's GET.
        let inbox = root_path("/views/aprumo.inbox");
        let stranger_get = get(
            &s.router,
            &inbox,
            Some(&token("carla", ROOT_A.raw(), json!({}))),
        )
        .await?;
        assert_eq!(
            stranger_get.status,
            StatusCode::UNAUTHORIZED,
            "{stranger_get:?}"
        );
        assert_eq!(get(&s.router, &inbox, Some(&forged)).await?, stranger_get);
        // The base's other routes for people: a message, and renouncing a
        // grant (the POST 401 of the stranger).
        let message = root_path(&format!("/messages/{}", uuid_text(s.top)));
        assert_eq!(get(&s.router, &message, Some(&forged)).await?, stranger_get);
        let renounce = root_path(&format!("/grants/{}/renounce", uuid_text(s.top)));
        let renounced = post(&s.router, &renounce, Some(&forged), None, "").await?;
        assert_eq!(renounced, stranger);
        // The agent with its own `sub` and no `act`: not authenticated
        // either, there too.
        let bare_agent = token("agent", ROOT_A.raw(), json!({}));
        assert_eq!(
            get(&s.router, &inbox, Some(&bare_agent)).await?,
            stranger_get
        );
        let renounced = post(&s.router, &renounce, Some(&bare_agent), None, "").await?;
        assert_eq!(renounced, stranger);
        // The control: the registered agent is authenticated, and the
        // inbox and `renounce` refuse it (403: they are for people).
        let registered = token("ana", ROOT_A.raw(), json!({ "act": { "sub": "agent" } }));
        let forbidden = get(&s.router, &inbox, Some(&registered)).await?;
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN, "{forbidden:?}");
        let forbidden = get(&s.router, &message, Some(&registered)).await?;
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN, "{forbidden:?}");
        for mark in ["read", "archive"] {
            let path = root_path(&format!("/messages/{}/{mark}", uuid_text(s.top)));
            let forbidden = post(&s.router, &path, Some(&registered), None, "").await?;
            assert_eq!(
                forbidden.status,
                StatusCode::FORBIDDEN,
                "{mark}: {forbidden:?}"
            );
        }
        let forbidden = post(&s.router, &renounce, Some(&registered), None, "").await?;
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN, "{forbidden:?}");
        // An agent with an identity and a delegation in ROOT_B only, in a
        // token for ROOT_A.
        executor
            .create_root(
                &mut client,
                ROOT_B,
                "",
                ANA,
                "owner",
                Identity {
                    iss: ISS,
                    sub: "ana",
                },
            )
            .await?;
        let ana_b = Caller {
            root: ROOT_B,
            ..ana
        };
        let (_, agent_b) = executor
            .add_identity(
                &mut client,
                ROOT_B,
                ana_b,
                Identity {
                    iss: ISS,
                    sub: "agent-of-b",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        executor
            .delegate(&mut client, ROOT_B, ana_b, agent_b, &["editing"], soon)
            .await?;
        let other_root = as_token("ana", json!({ "act": { "sub": "agent-of-b" } })).await?;
        assert_eq!(other_root, stranger);
        // An `act` of another issuer, and an `act` with an `act` inside (an
        // RFC 8693 chain): the token is refused.
        let other_issuer = as_token(
            "ana",
            json!({ "act": { "sub": "agent", "iss": "https://other.example" } }),
        )
        .await?;
        assert_eq!(other_issuer, stranger);
        let chain = as_token(
            "ana",
            json!({ "act": { "sub": "agent", "act": { "sub": "other-agent" } } }),
        )
        .await?;
        assert_eq!(chain, stranger);
        // Once Ana takes the delegation back, the registered `act` is no
        // longer: the same 401.
        executor
            .revoke_delegation(&mut client, ROOT_A, ana, s.agent)
            .await?;
        let revoked = as_token("ana", json!({ "act": { "sub": "agent" } })).await?;
        assert_eq!(revoked, stranger);
        s.db.drop().await
    })
}

#[test]
fn bodies_and_keys_are_read_strictly() -> TestResult {
    run(async {
        let s = server().await?;
        let ana = token("ana", ROOT_A.raw(), json!({}));
        let path = root_path(&format!("/folder/{}/write", uuid_text(s.top)));
        let status = |a: Answer| a.status;
        assert_eq!(
            status(post(&s.router, &path, Some(&ana), None, r#"{"body": "x"}"#).await?),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(
                post(
                    &s.router,
                    &path,
                    Some(&ana),
                    Some("tab\tkey"),
                    r#"{"body": "x"}"#
                )
                .await?
            ),
            StatusCode::BAD_REQUEST
        );
        for body in [
            r#"{"body": "x", "body": "y"}"#,
            r#"{"body": "x", "other": 1}"#,
            r#"{"body": null}"#,
            r#"{"body": "a\u0000b"}"#,
            "not json",
        ] {
            assert_eq!(
                status(post(&s.router, &path, Some(&ana), Some(&fresh_key()), body).await?),
                StatusCode::BAD_REQUEST,
                "{body}"
            );
        }
        // The same key: the same answer; with another body: refused.
        let first = post(
            &s.router,
            &path,
            Some(&ana),
            Some("k-1"),
            r#"{"body": "x"}"#,
        )
        .await?;
        assert_eq!(first.status, StatusCode::OK);
        assert_eq!(
            post(
                &s.router,
                &path,
                Some(&ana),
                Some("k-1"),
                r#"{"body": "x"}"#
            )
            .await?,
            first
        );
        let reused = post(
            &s.router,
            &path,
            Some(&ana),
            Some("k-1"),
            r#"{"body": "y"}"#,
        )
        .await?;
        assert_eq!(reused.status, StatusCode::UNPROCESSABLE_ENTITY);
        // Only status and ids come back.
        let keys: Vec<String> = first
            .json()
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        assert_eq!(keys, ["event"]);
        // A body above the limit is refused before anything is read.
        let huge = format!(
            r#"{{"body": "{}"}}"#,
            "x".repeat(aprumo_axum::routes::MAX_BODY_BYTES)
        );
        let too_big = post(&s.router, &path, Some(&ana), Some(&fresh_key()), &huge).await?;
        assert_eq!(too_big.status, StatusCode::PAYLOAD_TOO_LARGE);
        s.db.drop().await
    })
}

#[test]
fn the_bases_keys_and_the_pending_ceiling_are_answered_fixed() -> TestResult {
    run(async {
        let s = server().await?;
        let ana = token("ana", ROOT_A.raw(), json!({}));
        let path = root_path(&format!("/folder/{}/write", uuid_text(s.top)));
        // A key of the base's own (a handler's) is never a caller's: the
        // same 400 as a malformed key.
        let reserved = post(
            &s.router,
            &path,
            Some(&ana),
            Some("aprumo/handler/v1:00"),
            r#"{"body": "x"}"#,
        )
        .await?;
        let malformed = post(
            &s.router,
            &path,
            Some(&ana),
            Some("tab\tkey"),
            r#"{"body": "x"}"#,
        )
        .await?;
        assert_eq!(reserved.status, StatusCode::BAD_REQUEST);
        assert_eq!(reserved.body, malformed.body);
        // The root at its ceiling of pending handler runs: a fixed 429.
        let mut app = s.db.connect_as(Role::App).await?;
        let tx = begin_root(&mut app, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.work_index (root, pending) VALUES ($1::text::uuid, $2)
             ON CONFLICT (root) DO UPDATE SET pending = EXCLUDED.pending",
            &[
                &uuid_text(ROOT_A.raw()),
                &aprumo_postgres::worker::MAX_PENDING_PER_ROOT,
            ],
        )
        .await?;
        tx.commit().await?;
        let full = post(
            &s.router,
            &path,
            Some(&ana),
            Some(&fresh_key()),
            r#"{"body": "y"}"#,
        )
        .await?;
        assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(full.body, br#"{"error":"too_many_pending"}"#);
        let again = post(
            &s.router,
            &path,
            Some(&ana),
            Some(&fresh_key()),
            r#"{"body": "z"}"#,
        )
        .await?;
        assert_eq!((again.status, again.body), (full.status, full.body));
        s.db.drop().await
    })
}

#[test]
fn the_waiting_ceiling_is_answered_fixed() -> TestResult {
    run(async {
        let s = server().await?;
        let ana = token("ana", ROOT_A.raw(), json!({}));
        let path = root_path(&format!("/folder/{}/copy", uuid_text(s.top)));
        let body = json!({ "from": uuid_text(s.top) }).to_string();
        let copied = post(&s.router, &path, Some(&ana), Some(&fresh_key()), &body).await?;
        assert_eq!(copied.status, StatusCode::OK);
        // The root at its ceiling of rows waiting their `after`: a fixed
        // 429, its own code.
        let mut app = s.db.connect_as(Role::App).await?;
        let tx = begin_root(&mut app, ROOT_A).await?;
        tx.execute(
            "UPDATE aprumo.work_index SET waiting = $2 WHERE root = $1::text::uuid",
            &[
                &uuid_text(ROOT_A.raw()),
                &aprumo_postgres::worker::MAX_WAITING_PER_ROOT,
            ],
        )
        .await?;
        tx.commit().await?;
        let full = post(&s.router, &path, Some(&ana), Some(&fresh_key()), &body).await?;
        assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(full.body, br#"{"error":"too_many_waiting"}"#);
        s.db.drop().await
    })
}

#[test]
fn a_sensitive_operation_asks_for_a_step_up() -> TestResult {
    run(async {
        let s = server().await?;
        let path = root_path(&format!("/folder/{}/purge", uuid_text(s.top)));
        let plain = token("ana", ROOT_A.raw(), json!({}));
        let asked = post(&s.router, &path, Some(&plain), Some(&fresh_key()), "{}").await?;
        assert_eq!(asked.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            asked
                .headers
                .get("www-authenticate")
                .and_then(|v| v.to_str().ok()),
            Some(r#"Bearer error="insufficient_user_authentication""#)
        );
        let stepped = token(
            "ana",
            ROOT_A.raw(),
            json!({ "acr": "urn:step-up", "auth_time": now() - 5 }),
        );
        assert_eq!(
            post(&s.router, &path, Some(&stepped), Some(&fresh_key()), "{}")
                .await?
                .status,
            StatusCode::OK
        );
        s.db.drop().await
    })
}

#[test]
fn a_grant_is_renounced_over_http() -> TestResult {
    run(async {
        let s = server().await?;
        let a = created(&nest(&s, "ana", s.top).await?)?;
        post(
            &s.router,
            &root_path(&format!("/folder/{}/share", uuid_text(a))),
            Some(&token("ana", ROOT_A.raw(), json!({}))),
            Some(&fresh_key()),
            &json!({ "who": uuid_text(s.bruno.id) }).to_string(),
        )
        .await?;
        let mut client = s.db.connect_as(Role::App).await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        let link: String = tx
            .query_one(
                "SELECT id::text FROM aprumo.links WHERE type = 'Share'",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        let bruno = token("bruno", ROOT_A.raw(), json!({}));
        let renounce = |link: String| {
            let router = s.router.clone();
            let bruno = bruno.clone();
            async move {
                post(
                    &router,
                    &root_path(&format!("/grants/{link}/renounce")),
                    Some(&bruno),
                    None,
                    "",
                )
                .await
            }
        };
        let missing = renounce(uuid_text(ROOT_A.raw())).await?;
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        // Someone else's grant (Ana renouncing Bruno's) looks like none.
        let ana = token("ana", ROOT_A.raw(), json!({}));
        let others = post(
            &s.router,
            &root_path(&format!("/grants/{link}/renounce")),
            Some(&ana),
            None,
            "",
        )
        .await?;
        assert_eq!(others, missing);
        assert_eq!(renounce(link.clone()).await?.status, StatusCode::OK);
        assert_eq!(renounce(link).await?, missing);
        s.db.drop().await
    })
}

#[test]
fn the_openapi_document_describes_the_routes() -> Result<(), Box<dyn Error>> {
    let document = aprumo_axum::openapi::document("folders", &app::DECLARATIONS);
    insta::assert_json_snapshot!(document);
    Ok(())
}

#[test]
fn refusals_are_reported_to_the_app_and_never_to_the_client() -> TestResult {
    run(async {
        let s = server().await?;
        // A token for another API: 401 with the fixed body; the app learns
        // why.
        let elsewhere = token(
            "ana",
            ROOT_A.raw(),
            json!({ "aud": ["https://other.example"] }),
        );
        let refused = nest_with(&s, &elsewhere).await?;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
        assert_eq!(refused.body, br#"{"error":"unauthenticated"}"#);
        // A refused `self`: the fixed 404; the app sees the executor's error.
        let missing = post(
            &s.router,
            &root_path(&format!("/folder/{}/write", uuid_text(0xdead_beef))),
            Some(&token("ana", ROOT_A.raw(), json!({}))),
            Some(&fresh_key()),
            &json!({ "body": "x" }).to_string(),
        )
        .await?;
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        let seen = s.reported.lock().map(|r| r.clone()).unwrap_or_default();
        assert_eq!(
            seen,
            vec![
                r#"Token(Invalid("audience"))"#.to_owned(),
                "Executor(NotFound)".to_owned()
            ]
        );
        s.db.drop().await
    })
}

async fn nest_with(s: &Server, token: &str) -> Result<Answer, Box<dyn Error>> {
    post(
        &s.router,
        &root_path("/folder/nest"),
        Some(token),
        Some(&fresh_key()),
        &json!({ "name": "f", "parent": uuid_text(s.top) }).to_string(),
    )
    .await
}

/// A GET, whole.
async fn get(router: &Router, path: &str, token: Option<&str>) -> Result<Answer, Box<dyn Error>> {
    let mut request = Request::get(path);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router.clone().oneshot(request.body(Body::empty())?).await?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 1 << 20).await?.to_vec();
    Ok(Answer {
        status,
        headers,
        body,
    })
}

/// A message to `to` about `about`, written as the worker writes one
/// (only the worker may, migration 0016).
async fn plant_message(s: &Server, to: Principal, about: u128) -> Result<u128, Box<dyn Error>> {
    let id = aprumo_postgres::new_id()?;
    let mut worker = s.db.connect_as(Role::Worker(3)).await?;
    let tx = begin_root(&mut worker, ROOT_A).await?;
    let root = uuid_text(ROOT_A.raw());
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Message',
                 '{\"kind\": \"noted\", \"fields\": [\"name\"], \"read\": false, \"archived\": false}')",
        &[&root, &uuid_text(id)],
    )
    .await?;
    for (link, target) in [("aprumo.MessageTo", to.id), ("aprumo.MessageAbout", about)] {
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid)",
            &[
                &root,
                &uuid_text(aprumo_postgres::new_id()?),
                &link,
                &uuid_text(id),
                &uuid_text(target),
            ],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

#[test]
fn messages_over_http_tell_nothing_of_anothers_inbox() -> TestResult {
    run(async {
        let s = server().await?;
        let own = plant_message(&s, ANA, s.top).await?;
        let others = plant_message(&s, s.bruno, s.top).await?;
        let missing = others ^ 0xffff;
        let ana = token("ana", ROOT_A.raw(), json!({}));
        let bruno = token("bruno", ROOT_A.raw(), json!({}));
        // Her inbox: her message, what it names read now.
        let inbox = get(&s.router, &root_path("/views/aprumo.inbox"), Some(&ana)).await?;
        assert_eq!(inbox.status, StatusCode::OK, "{:?}", inbox.json());
        let rows = inbox.json()["rows"].clone();
        assert_eq!(rows.as_array().map(Vec::len), Some(1));
        assert_eq!(rows[0]["id"], uuid_text(own));
        assert_eq!(rows[0]["subject"]["attrs"]["name"], "top");
        assert!(rows[0]["subject"]["attrs"].get("body").is_none());
        let message = |id: u128, who: &str| {
            let router = s.router.clone();
            let who = who.to_owned();
            async move {
                get(
                    &router,
                    &root_path(&format!("/messages/{}", uuid_text(id))),
                    Some(&who),
                )
                .await
            }
        };
        assert_eq!(message(own, &ana).await?.status, StatusCode::OK);
        // Bruno's message and none: the same 404, byte for byte, to read
        // or to mark.
        let none = message(missing, &ana).await?;
        assert_eq!(none.status, StatusCode::NOT_FOUND);
        assert_eq!(message(others, &ana).await?, none);
        let mark = |id: u128, what: &'static str| {
            let router = s.router.clone();
            let ana = ana.clone();
            async move {
                post(
                    &router,
                    &root_path(&format!("/messages/{}/{what}", uuid_text(id))),
                    Some(&ana),
                    None,
                    "",
                )
                .await
            }
        };
        for what in ["read", "archive"] {
            let none = mark(missing, what).await?;
            assert_eq!(none.status, StatusCode::NOT_FOUND);
            assert_eq!(mark(others, what).await?, none);
        }
        // Bruno has no role with `aprumo.inbox_own`: the same 403 whatever
        // he asks, his own message included.
        let refused = get(&s.router, &root_path("/views/aprumo.inbox"), Some(&bruno)).await?;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        for id in [others, own, missing] {
            assert_eq!(message(id, &bruno).await?, refused);
        }
        // Read once; twice is a conflict.
        assert_eq!(mark(own, "read").await?.status, StatusCode::OK);
        assert_eq!(mark(own, "read").await?.status, StatusCode::CONFLICT);
        // Only `cursor` in the query.
        let filtered = get(
            &s.router,
            &root_path("/views/aprumo.inbox?kind=noted"),
            Some(&ana),
        )
        .await?;
        assert_eq!(filtered.status, StatusCode::BAD_REQUEST);
        s.db.drop().await
    })
}

/// A cursor of another read model, or sealed for another caller: 400,
/// like any cursor that does not open; one of the caller's own opens.
#[test]
fn an_inbox_cursor_opens_only_for_its_caller_and_list() -> TestResult {
    run(async {
        let s = server().await?;
        let own = plant_message(&s, ANA, s.top).await?;
        let ana = token("ana", ROOT_A.raw(), json!({}));
        let key = aprumo_axum::cursor::CursorKey::new([7; 32]);
        let sealed = |actor: Actor, read_model: &str| {
            let context = aprumo_axum::cursor::Context {
                root: ROOT_A,
                actor,
                read_model,
                order: "id_desc",
                filters: &[],
            };
            aprumo_axum::cursor::seal(&key, &context, own, SystemTime::now()).map_err(|_| "seal")
        };
        let as_ana = Actor {
            principal: ANA,
            on_behalf_of: None,
        };
        let as_bruno = Actor {
            principal: s.bruno,
            on_behalf_of: None,
        };
        let page = |cursor: String| {
            let router = s.router.clone();
            let ana = ana.clone();
            async move {
                get(
                    &router,
                    &root_path(&format!("/views/aprumo.inbox?cursor={cursor}")),
                    Some(&ana),
                )
                .await
            }
        };
        let fine = page(sealed(as_ana, "aprumo.inbox")?).await?;
        assert_eq!(fine.status, StatusCode::OK, "{:?}", fine.json());
        for cursor in [sealed(as_ana, "notes")?, sealed(as_bruno, "aprumo.inbox")?] {
            assert_eq!(page(cursor).await?.status, StatusCode::BAD_REQUEST);
        }
        s.db.drop().await
    })
}

/// Without `aprumo.inbox_own`, the 403 comes before anything about the
/// request itself: a query the routes refuse, an id that is not one.
#[test]
fn the_inbox_gate_comes_before_any_400_or_404() -> TestResult {
    run(async {
        let s = server().await?;
        let others = plant_message(&s, s.bruno, s.top).await?;
        let bruno = token("bruno", ROOT_A.raw(), json!({}));
        let id = uuid_text(others);
        for path in [
            "/views/aprumo.inbox?kind=noted".to_owned(),
            "/views/aprumo.inbox?cursor=nonsense".to_owned(),
            "/messages/not-an-id".to_owned(),
            format!("/messages/{id}?cursor=x"),
        ] {
            let answer = get(&s.router, &root_path(&path), Some(&bruno)).await?;
            assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}");
        }
        for what in ["read", "archive"] {
            for path in [
                format!("/messages/not-an-id/{what}"),
                format!("/messages/{id}/{what}?x=1"),
            ] {
                let answer = post(&s.router, &root_path(&path), Some(&bruno), None, "").await?;
                assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path}");
            }
        }
        s.db.drop().await
    })
}
