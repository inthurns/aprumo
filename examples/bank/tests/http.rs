//! The bank as an HTTP server, end to end: a real socket, a real client.

#[path = "../../../crates/aprumo-postgres/tests/common/mod.rs"]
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
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{ROOT_A, Role, TestDb, TestResult};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

const ISS: &str = "https://idp.example";
const AUD: &str = "https://bank.example";
const MANAGER: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x100,
};
const TELLER: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x101,
};
const CASHIER: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x102,
};

struct Fixed(Vec<u8>);

impl KeySource for Fixed {
    fn fetch(&self) -> FetchFuture<'_> {
        let body = self.0.clone();
        Box::pin(async move { Ok(body) })
    }
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[9; 32])
}

fn token(sub: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let claims = json!({
        "iss": ISS, "sub": sub, "aud": [AUD], "iat": now, "exp": now + 300, "root": uuid_text(ROOT_A.raw()),
    });
    let head = URL_SAFE_NO_PAD
        .encode(json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "bank" }).to_string());
    let signed = format!("{head}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
    let signature = key().sign(signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

/// The bank served on 127.0.0.1, ready for the manager and a teller.
async fn serve(db: &TestDb) -> Result<String, Box<dyn Error>> {
    let executor = Executor::new(bank::DECLARATIONS, bank::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            ROOT_A,
            "",
            MANAGER,
            "manager",
            Identity {
                iss: ISS,
                sub: "manager",
            },
        )
        .await?;
    let manager = Caller {
        root: ROOT_A,
        actor: Actor {
            principal: MANAGER,
            on_behalf_of: None,
        },
        step_up_at: Some(SystemTime::now()),
    };
    executor
        .give_role(&mut client, ROOT_A, manager, "teller", TELLER)
        .await?;
    // The cashier (payments only) signs in but reads no account.
    executor
        .give_role(&mut client, ROOT_A, manager, "cashier", CASHIER)
        .await?;
    executor
        .add_identity(
            &mut client,
            ROOT_A,
            manager,
            Identity {
                iss: ISS,
                sub: "cashier",
            },
            IdentityOf::Existing(CASHIER),
        )
        .await?;
    executor
        .add_identity(
            &mut client,
            ROOT_A,
            manager,
            Identity {
                iss: ISS,
                sub: "teller",
            },
            IdentityOf::Existing(TELLER),
        )
        .await?;
    let jwks = json!({ "keys": [{
        "kty": "OKP", "crv": "Ed25519", "kid": "bank", "use": "sig", "alg": "EdDSA",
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
    let api = Arc::new(Api::new(executor, config, Pool::new(db.app_config())));
    let app = router(api, &bank::DECLARATIONS);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(format!("http://{address}/r/{}", uuid_text(ROOT_A.raw())))
}

async fn post(
    http: &reqwest::Client,
    url: String,
    who: &str,
    key: &str,
    body: Value,
) -> Result<(u16, Value), Box<dyn Error>> {
    let response = http
        .post(url)
        .bearer_auth(token(who))
        .header("idempotency-key", key)
        .json(&body)
        .send()
        .await?;
    let status = response.status().as_u16();
    Ok((status, response.json().await?))
}

async fn balance(db: &TestDb, id: &str) -> Result<String, Box<dyn Error>> {
    let mut client = db.connect_as(Role::App).await?;
    let tx = begin_root(&mut client, ROOT_A).await?;
    let minor: String = tx
        .query_one(
            "SELECT attrs -> 'balance' ->> 'minor' FROM aprumo.objects WHERE id = $1::text::uuid",
            &[&id],
        )
        .await?
        .try_get(0)?;
    tx.commit().await?;
    Ok(minor)
}

#[test]
fn a_transfer_end_to_end_over_http() -> TestResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let db = TestDb::fresh().await?;
        let base = serve(&db).await?;
        let http = reqwest::Client::new();
        let manager = MANAGER.id;
        let mut ids = Vec::new();
        for (n, number) in ["001", "002"].into_iter().enumerate() {
            let (status, body) = post(
                &http,
                format!("{base}/account/open"),
                "manager",
                &format!("open-{n}"),
                json!({ "number": number, "holder": uuid_text(manager) }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            ids.push(body["id"].as_str().ok_or("no id")?.to_owned());
        }
        let (status, body) = post(
            &http,
            format!("{base}/account/{}/deposit", ids[0]),
            "manager",
            "deposit-1",
            json!({ "amount": { "minor": "10000", "currency": "BRL" } }),
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        let (status, body) = post(
            &http,
            format!("{base}/transfer/make"),
            "teller",
            "transfer-1",
            json!({ "src": ids[0], "dst": "002", "amount": { "minor": "2550", "currency": "BRL" } }),
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        assert!(body["event"].is_string() && body["id"].is_string(), "{body}");
        assert_eq!(balance(&db, &ids[0]).await?, "7450");
        assert_eq!(balance(&db, &ids[1]).await?, "2550");
        // Too much: the teller reads the source, so the invariant is named.
        let (status, body) = post(
            &http,
            format!("{base}/transfer/make"),
            "teller",
            "transfer-2",
            json!({ "src": ids[0], "dst": "002", "amount": { "minor": "999999", "currency": "BRL" } }),
        )
        .await?;
        assert_eq!((status, body), (422, json!({ "error": "invariant", "attr": "balance" })));
        db.drop().await
    })
}

#[test]
fn the_bank_openapi_document() -> Result<(), Box<dyn Error>> {
    let document = aprumo_axum::openapi::document("bank", &bank::DECLARATIONS);
    insta::assert_json_snapshot!(document);
    Ok(())
}

/// A whole GET answer: status, the headers that must not vary, the body.
async fn get(
    http: &reqwest::Client,
    url: String,
    who: &str,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), Box<dyn Error>> {
    let response = http.get(url).bearer_auth(token(who)).send().await?;
    let status = response.status().as_u16();
    let mut headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .filter(|(name, _)| name.as_str() != "date")
        .map(|(name, value)| {
            (
                name.to_string(),
                value.to_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    headers.sort();
    Ok((status, headers, response.bytes().await?.to_vec()))
}

#[test]
fn reading_an_account_over_http() -> TestResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let db = TestDb::fresh().await?;
        let base = serve(&db).await?;
        let http = reqwest::Client::new();
        let (status, body) = post(
            &http,
            format!("{base}/account/open"),
            "manager",
            "open-1",
            json!({ "number": "001", "holder": uuid_text(MANAGER.id) }),
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        let id = body["id"].as_str().ok_or("no id")?.to_owned();

        // The teller reads it: no Idempotency-Key, never cached.
        let (status, headers, bytes) = get(&http, format!("{base}/account/{id}"), "teller").await?;
        assert_eq!(status, 200);
        let body: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(
            body,
            json!({
                "id": id,
                "attrs": {
                    "number": "001",
                    "balance": { "minor": "0", "currency": "BRL" },
                    "frozen": false,
                },
            })
        );
        assert!(
            headers.contains(&("cache-control".into(), "no-store".into())),
            "{headers:?}"
        );
        assert!(
            headers.contains(&("vary".into(), "authorization".into())),
            "{headers:?}"
        );

        // Unreadable, missing, malformed, or under another root: the same
        // answer, byte for byte.
        let other_root = base.replace(&uuid_text(ROOT_A.raw()), &uuid_text(0xb));
        let refusals = [
            get(&http, format!("{base}/account/{id}"), "cashier").await?,
            get(
                &http,
                format!("{base}/account/{}", uuid_text(0xdead_beef)),
                "teller",
            )
            .await?,
            get(&http, format!("{base}/account/not-an-id"), "teller").await?,
            // The segment of a POST route (`/account/open`) is a malformed id
            // too, not a 405.
            get(&http, format!("{base}/account/open"), "teller").await?,
            get(&http, format!("{other_root}/account/{id}"), "teller").await?,
        ];
        assert_eq!(refusals[0].0, 404);
        for refused in &refusals {
            assert_eq!(refused, &refusals[0]);
        }
        // A type that does not expose reading has no GET route.
        let (status, _, _) = get(&http, format!("{base}/transfer/{id}"), "teller").await?;
        assert_eq!(status, 404);
        db.drop().await
    })
}

/// A whole GET answer to `url` with `query` (already encoded).
async fn list_page(
    http: &reqwest::Client,
    base: &str,
    query: &str,
    who: &str,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), Box<dyn Error>> {
    get(http, format!("{base}/views/accounts{query}"), who).await
}

#[test]
fn listing_accounts_over_http() -> TestResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let db = TestDb::fresh().await?;
        let base = serve(&db).await?;
        let http = reqwest::Client::new();
        for (n, number) in ["001", "002", "003"].into_iter().enumerate() {
            let (status, body) = post(
                &http,
                format!("{base}/account/open"),
                "manager",
                &format!("open-{n}"),
                json!({ "number": number, "holder": uuid_text(MANAGER.id) }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
        }

        // The teller: two pages (max_page 2), the fields only, no total.
        let (status, headers, bytes) = list_page(&http, &base, "", "teller").await?;
        assert_eq!(status, 200);
        assert!(
            headers.contains(&("cache-control".into(), "no-store".into())),
            "{headers:?}"
        );
        assert!(
            headers.contains(&("vary".into(), "authorization".into())),
            "{headers:?}"
        );
        let first: Value = serde_json::from_slice(&bytes)?;
        let rows = first["rows"].as_array().ok_or("no rows")?;
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0]["attrs"],
            json!({ "number": "001", "balance": { "minor": "0", "currency": "BRL" } })
        );
        let next = first["next"].as_str().ok_or("no next")?.to_owned();
        let (status, _, bytes) =
            list_page(&http, &base, &format!("?cursor={next}"), "teller").await?;
        assert_eq!(status, 200);
        let second: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(second["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(second["next"], serde_json::Value::Null, "{second}");
        assert!(
            second.as_object().is_some_and(|o| o.contains_key("next")),
            "{second}"
        );
        let (_, _, bytes) = list_page(&http, &base, "?number=002", "teller").await?;
        let filtered: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(filtered["rows"][0]["attrs"]["number"], "002");

        // The cashier may not view the list: the same 403 whatever it asks.
        let refusals = [
            list_page(&http, &base, "", "cashier").await?,
            list_page(&http, &base, "?number=002", "cashier").await?,
            list_page(&http, &base, "?nope=1", "cashier").await?,
            list_page(&http, &base, &format!("?cursor={next}"), "cashier").await?,
            list_page(&http, &base, "?cursor=garbage", "cashier").await?,
        ];
        assert_eq!(refusals[0].0, 403);
        for refused in &refusals {
            assert_eq!(refused, &refusals[0]);
        }

        // The teller's cursor used by another person, with other filters,
        // tampered or not a cursor: the same 400.
        let mut tampered = next.clone();
        let last = tampered.pop().ok_or("empty cursor")?;
        tampered.push(if last == 'A' { 'B' } else { 'A' });
        let bad = [
            list_page(&http, &base, &format!("?cursor={next}"), "manager").await?,
            list_page(
                &http,
                &base,
                &format!("?cursor={next}&number=002"),
                "teller",
            )
            .await?,
            list_page(&http, &base, &format!("?cursor={tampered}"), "teller").await?,
            list_page(&http, &base, "?cursor=garbage", "teller").await?,
            list_page(
                &http,
                &base,
                &format!("?cursor={next}&cursor={next}"),
                "teller",
            )
            .await?,
        ];
        assert_eq!(bad[0].0, 400);
        for refused in &bad {
            assert_eq!(refused, &bad[0]);
        }
        db.drop().await
    })
}
