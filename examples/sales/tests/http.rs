//! The sales example over HTTP, end to end (plan-leitura L3, "Pronto
//! quando"): the seller lists her sales and opens one, the regional manager
//! lists her store's orders and moves one to another seller, the director
//! lists every order; and the report "sales by region and month"
//! (plan-leitura L4): the director over the root, the regional manager a
//! block per store.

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
use aprumo_postgres::executor::{Caller, Executor, IdentityOf};
use aprumo_postgres::roles::Identity;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{ROOT_A, Role, TestDb, TestResult};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

const ISS: &str = "https://idp.example";
const AUD: &str = "https://sales.example";
const DIRECTOR: Principal = person(0x100);
const SELLER: Principal = person(0x101);
const MANAGER: Principal = person(0x102);
const OTHER_SELLER: Principal = person(0x103);

/// Sellers `s0`.. beyond the three above.
const CREW: u128 = 6;

const fn crew(n: u128) -> Principal {
    person(0x110 + n)
}

const fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

struct Fixed(Vec<u8>);

impl KeySource for Fixed {
    fn fetch(&self) -> FetchFuture<'_> {
        let body = self.0.clone();
        Box::pin(async move { Ok(body) })
    }
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[11; 32])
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
        .encode(json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "sales" }).to_string());
    let signed = format!("{head}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
    let signature = key().sign(signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

/// The sales app served on 127.0.0.1 with its root policies: the director
/// owns the root; two sellers and a regional manager sign in.
async fn serve(db: &TestDb) -> Result<String, Box<dyn Error>> {
    let executor = Executor::new(sales::DECLARATIONS, sales::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            ROOT_A,
            include_str!("../policies.cedar"),
            DIRECTOR,
            "director",
            Identity {
                iss: ISS,
                sub: "director",
            },
        )
        .await?;
    let director = Caller {
        root: ROOT_A,
        actor: Actor {
            principal: DIRECTOR,
            on_behalf_of: None,
        },
        step_up_at: Some(SystemTime::now()),
    };
    let mut people = vec![
        (SELLER, "seller", "seller".to_owned()),
        (OTHER_SELLER, "seller", "other".to_owned()),
        (MANAGER, "regional_manager", "manager".to_owned()),
    ];
    // More sellers, for the report's groups (`s0`..`s5`).
    for n in 0..CREW {
        people.push((crew(n), "seller", format!("s{n}")));
    }
    for (who, role, sub) in people {
        let sub = sub.as_str();
        executor
            .give_role(&mut client, ROOT_A, director, role, who)
            .await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                director,
                Identity { iss: ISS, sub },
                IdentityOf::Existing(who),
            )
            .await?;
    }
    let jwks = json!({ "keys": [{
        "kty": "OKP", "crv": "Ed25519", "kid": "sales", "use": "sig", "alg": "EdDSA",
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
        cursor_key: aprumo_axum::cursor::CursorKey::new([5; 32]),
        previous_cursor_key: None,
    })?;
    let api = Arc::new(Api::new(executor, config, Pool::new(db.app_config())));
    let app = router(api, &sales::DECLARATIONS);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(format!("http://{address}/r/{}", uuid_text(ROOT_A.raw())))
}

/// A POST as `who`; the new Object's id, or the status and body.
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

async fn get(
    http: &reqwest::Client,
    url: String,
    who: &str,
) -> Result<(u16, Value), Box<dyn Error>> {
    let response = http.get(url).bearer_auth(token(who)).send().await?;
    let status = response.status().as_u16();
    let body = response.json().await.unwrap_or(Value::Null);
    Ok((status, body))
}

/// The ids `who` lists in `my_sales` (one page: under `max_page`), sorted.
async fn my_sales(
    http: &reqwest::Client,
    base: &str,
    who: &str,
) -> Result<Vec<String>, Box<dyn Error>> {
    let (status, body) = get(http, format!("{base}/views/my_sales"), who).await?;
    if status != 200 {
        return Err(format!("my_sales as {who}: {status} {body}").into());
    }
    assert_eq!(body["next"], Value::Null, "{body}");
    let mut ids: Vec<String> = body["rows"]
        .as_array()
        .ok_or("no rows")?
        .iter()
        .filter_map(|r| r["id"].as_str().map(str::to_owned))
        .collect();
    ids.sort();
    Ok(ids)
}

fn sorted(ids: &[&String]) -> Vec<String> {
    let mut out: Vec<String> = ids.iter().map(|s| (*s).clone()).collect();
    out.sort();
    out
}

#[test]
fn three_personas_see_their_sales_over_http() -> TestResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let db = TestDb::fresh().await?;
        let base = serve(&db).await?;
        let http = reqwest::Client::new();

        // The director opens two stores and gives the north one to the
        // regional manager.
        let mut stores = Vec::new();
        for name in ["north", "south"] {
            let (status, body) = post(
                &http,
                format!("{base}/store/open"),
                "director",
                &format!("open-{name}"),
                json!({ "name": name }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            stores.push(body["id"].as_str().ok_or("no id")?.to_owned());
        }
        let (status, body) = post(
            &http,
            format!("{base}/store/{}/assign_manager", stores[0]),
            "director",
            "assign-north",
            json!({ "who": uuid_text(MANAGER.id) }),
        )
        .await?;
        assert_eq!(status, 200, "{body}");

        // Sales: the seller sells twice in the north and once in the south;
        // the other seller once in the north.
        let plan = [
            ("seller", 0, "web"),
            ("seller", 0, "store"),
            ("seller", 1, "web"),
            ("other", 0, "web"),
        ];
        let mut orders = Vec::new();
        for (n, (who, store, channel)) in plan.into_iter().enumerate() {
            let (status, body) = post(
                &http,
                format!("{base}/order/place"),
                who,
                &format!("place-{n}"),
                json!({
                    "store": stores[store],
                    "total": { "minor": "1500", "currency": "BRL" },
                    "region": "sp",
                    "channel": channel,
                }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            orders.push(body["id"].as_str().ok_or("no id")?.to_owned());
        }

        // The seller: her three sales, and the detail of one of them (the
        // root policy); never the other seller's.
        assert_eq!(
            my_sales(&http, &base, "seller").await?,
            sorted(&[&orders[0], &orders[1], &orders[2]])
        );
        let (status, body) = get(&http, format!("{base}/order/{}", orders[0]), "seller").await?;
        assert_eq!(status, 200, "{body}");
        let (status, _) = get(&http, format!("{base}/order/{}", orders[3]), "seller").await?;
        assert_eq!(status, 404);
        let (status, body) = get(
            &http,
            format!("{base}/views/my_sales?channel=store"),
            "seller",
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["rows"].as_array().map(Vec::len), Some(1), "{body}");

        // The regional manager: the north orders, whoever sold them; and
        // she moves one of them to the other seller.
        assert_eq!(
            my_sales(&http, &base, "manager").await?,
            sorted(&[&orders[0], &orders[1], &orders[3]])
        );
        let (status, body) = get(&http, format!("{base}/order/{}", orders[1]), "manager").await?;
        assert_eq!(status, 200, "{body}");
        let (status, body) = post(
            &http,
            format!("{base}/order/{}/reassign", orders[1]),
            "manager",
            "move-1",
            json!({ "from": uuid_text(SELLER.id), "to": uuid_text(OTHER_SELLER.id) }),
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        // Not in the south store, which is not hers.
        let (status, _) = post(
            &http,
            format!("{base}/order/{}/reassign", orders[2]),
            "manager",
            "move-2",
            json!({ "from": uuid_text(SELLER.id), "to": uuid_text(OTHER_SELLER.id) }),
        )
        .await?;
        // A refusal on `self` is the 404 of an Object that is not there.
        assert_eq!(status, 404);
        assert_eq!(
            my_sales(&http, &base, "seller").await?,
            sorted(&[&orders[0], &orders[2]])
        );
        assert_eq!(
            my_sales(&http, &base, "other").await?,
            sorted(&[&orders[1], &orders[3]])
        );

        // The director: every order.
        assert_eq!(
            my_sales(&http, &base, "director").await?,
            sorted(&[&orders[0], &orders[1], &orders[2], &orders[3]])
        );
        db.drop().await
    })
}

/// A GET as `who`: the status and the body's bytes.
async fn raw(
    http: &reqwest::Client,
    url: String,
    who: &str,
) -> Result<(u16, Vec<u8>), Box<dyn Error>> {
    let response = http.get(url).bearer_auth(token(who)).send().await?;
    let status = response.status().as_u16();
    Ok((status, response.bytes().await?.to_vec()))
}

/// The groups of a report's block as (region, count).
fn regions(block: &Value) -> Vec<(String, String)> {
    block["groups"]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .map(|g| {
                    (
                        g["dims"]["region"].as_str().unwrap_or("?").to_owned(),
                        g["measures"]["count"].as_str().unwrap_or("?").to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_report_by_region_and_month_over_http() -> TestResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let db = TestDb::fresh().await?;
        let base = serve(&db).await?;
        let http = reqwest::Client::new();

        // Two stores, both managed by the regional manager.
        let mut stores = Vec::new();
        for name in ["north", "south"] {
            let (status, body) = post(
                &http,
                format!("{base}/store/open"),
                "director",
                &format!("open-{name}"),
                json!({ "name": name }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            let store = body["id"].as_str().ok_or("no id")?.to_owned();
            let (status, body) = post(
                &http,
                format!("{base}/store/{store}/assign_manager"),
                "director",
                &format!("assign-{name}"),
                json!({ "who": uuid_text(MANAGER.id) }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            stores.push(store);
        }

        // `sul`: s0..s5 in the north, s0..s4 in the south. `norte`: two
        // sellers in the north (hidden everywhere: under 5).
        let mut sales = Vec::new();
        for n in 0..CREW {
            sales.push((format!("s{n}"), 0, "sul"));
        }
        for n in 0..5 {
            sales.push((format!("s{n}"), 1, "sul"));
        }
        sales.push(("seller".to_owned(), 0, "norte"));
        sales.push(("other".to_owned(), 0, "norte"));
        for (n, (who, store, region)) in sales.iter().enumerate() {
            let (status, body) = post(
                &http,
                format!("{base}/order/place"),
                who,
                &format!("place-{n}"),
                json!({
                    "store": stores[*store],
                    "total": { "minor": "1000", "currency": "BRL" },
                    "region": region,
                    "channel": "web",
                }),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
        }

        // The director: one block, the root; `sul` with its 11 sales.
        let (status, body) = get(
            &http,
            format!("{base}/views/sales_report?by=region"),
            "director",
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        let scopes = body["scopes"].as_array().ok_or("no scopes")?;
        assert_eq!(scopes.len(), 1, "{body}");
        assert_eq!(scopes[0]["scope"], "root");
        assert_eq!(scopes[0]["truncated"], false);
        assert_eq!(
            regions(&scopes[0]),
            vec![("sul".to_owned(), "11".to_owned())]
        );
        assert_eq!(
            scopes[0]["groups"][0]["measures"]["sum(total)"],
            json!({ "minor": "11000", "currency": "BRL" })
        );
        // By region and month, `sul` only: the month as `AAAA-MM`.
        let (status, body) = get(
            &http,
            format!("{base}/views/sales_report?by=created(month),region&region=sul"),
            "director",
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        let month = body["scopes"][0]["groups"][0]["dims"]["created(month)"]
            .as_str()
            .ok_or("no month")?
            .to_owned();
        assert!(month.len() == 7 && month.as_bytes()[4] == b'-', "{month}");

        // The regional manager: a block per store, never their union.
        let (status, body) = get(
            &http,
            format!("{base}/views/sales_report?by=region"),
            "manager",
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        let scopes = body["scopes"].as_array().ok_or("no scopes")?;
        let mut blocks: Vec<(String, Vec<(String, String)>)> = scopes
            .iter()
            .map(|b| (b["scope"].as_str().unwrap_or("?").to_owned(), regions(b)))
            .collect();
        blocks.sort();
        let mut expected = vec![
            (stores[0].clone(), vec![("sul".to_owned(), "6".to_owned())]),
            (stores[1].clone(), vec![("sul".to_owned(), "5".to_owned())]),
        ];
        expected.sort();
        assert_eq!(blocks, expected);

        // A seller has no report: 403, whatever is asked.
        for query in ["by=region", "by=nonsense"] {
            let (status, _) = get(
                &http,
                format!("{base}/views/sales_report?{query}"),
                "seller",
            )
            .await?;
            assert_eq!(status, 403, "{query}");
        }

        // Anything malformed: the same 400, byte for byte.
        let mut bodies = Vec::new();
        for query in [
            "",
            "by=region&by=region",
            "by=channel",
            "by=region&channel=web",
            "by=region&cursor=x",
            "by=region,region",
        ] {
            let (status, body) = raw(
                &http,
                format!("{base}/views/sales_report?{query}"),
                "director",
            )
            .await?;
            assert_eq!(status, 400, "{query}");
            bodies.push(body);
        }
        bodies.dedup();
        assert_eq!(bodies, vec![br#"{"error":"bad_request"}"#.to_vec()]);
        db.drop().await
    })
}

#[test]
fn the_sales_openapi_document() -> TestResult {
    // The whole document, a GET, both lists and the report: any change to
    // what clients are told shows in review.
    let document = aprumo_axum::openapi::document("sales", &sales::DECLARATIONS);
    insta::assert_json_snapshot!(document);
    Ok(())
}

#[test]
fn the_openapi_document_describes_the_report() -> TestResult {
    let document = aprumo_axum::openapi::document("sales", &sales::DECLARATIONS);
    let report = &document["paths"]["/r/{root}/views/sales_report"]["get"];
    // Its own shape: `by` among the combos, blocks of groups, 422 and 429.
    let by = report["parameters"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "by"))
        .ok_or("no by")?;
    assert_eq!(by["required"], true);
    assert_eq!(
        by["schema"]["enum"],
        json!(["region", "region,created(month)", "channel,created(month)"])
    );
    let block = &report["responses"]["200"]["content"]["application/json"]["schema"]["properties"]
        ["scopes"]["items"];
    assert_eq!(block["required"], json!(["scope", "groups", "truncated"]));
    let measures = &block["properties"]["groups"]["items"]["properties"]["measures"]["properties"];
    assert_eq!(
        measures["sum(total)"]["properties"]["currency"]["const"],
        "BRL"
    );
    for status in ["400", "403", "422", "429"] {
        assert!(report["responses"][status].is_object(), "{status}");
    }
    // Never the list's shape.
    let names: Vec<&str> = report["parameters"]
        .as_array()
        .map(|p| p.iter().filter_map(|p| p["name"].as_str()).collect())
        .unwrap_or_default();
    assert!(!names.contains(&"cursor"), "{names:?}");
    // The list keeps its own.
    let list = &document["paths"]["/r/{root}/views/my_sales"]["get"];
    assert!(
        list["responses"]["200"]["content"]["application/json"]["schema"]["properties"]["rows"]
            .is_object()
    );
    // An owner list: by `view_own` (the owner) or `view` (a manager), and
    // never a row's `read`.
    let summary = list["summary"].as_str().ok_or("no summary")?;
    assert!(summary.contains("my_sales.view_own"), "{summary}");
    assert!(summary.contains("my_sales.view`"), "{summary}");
    assert!(!summary.contains("each row needs its `read`"), "{summary}");
    // A short or empty page may still have `next`.
    let page = list["responses"]["200"]["description"]
        .as_str()
        .ok_or("no 200")?;
    assert!(page.contains("follow `next` until it is null"), "{page}");
    let refused = list["responses"]["403"]["description"]
        .as_str()
        .ok_or("no 403")?;
    assert!(refused.contains("view_own"), "{refused}");
    Ok(())
}
