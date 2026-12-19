//! Configuration, JWKS and token checks, without a database.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aprumo::wire::uuid_text;
use aprumo_axum::config::{
    ConfigError, HttpConfig, HttpSettings, Issuer, IssuerKeys, MAX_CLOCK_SKEW, MAX_STEP_UP_WINDOW,
    RootSource,
};
use aprumo_axum::keys::{
    FetchFuture, KeyError, KeySource, MAX_JWKS_BYTES, MAX_JWKS_KEYS, parse_jwks,
};
use aprumo_axum::token::{Invalid, verify};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

const ISS: &str = "https://idp.example";
const AUD: &str = "https://api.example";
const ROOT: u128 = 0xa;

fn signing(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn jwk(kid: &str, key: &SigningKey) -> Value {
    json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "kid": kid,
        "use": "sig",
        "alg": "EdDSA",
        "x": URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes()),
    })
}

/// A key source serving a fixed JWKS, counting fetches.
struct Fixed {
    body: Vec<u8>,
    fetches: Arc<AtomicUsize>,
}

impl KeySource for Fixed {
    fn fetch(&self) -> FetchFuture<'_> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let body = self.body.clone();
        Box::pin(async move { Ok(body) })
    }
}

fn settings(keys: Value, fetches: Arc<AtomicUsize>) -> HttpSettings {
    HttpSettings {
        api_audience: AUD.into(),
        issuers: vec![Issuer {
            iss: ISS.into(),
            keys: IssuerKeys::Source(Box::new(Fixed {
                body: keys.to_string().into_bytes(),
                fetches,
            })),
        }],
        root: RootSource::Claim("root".into()),
        step_up_acr: "urn:step-up".into(),
        step_up_window: Duration::from_secs(60),
        clock_skew: Duration::from_secs(30),
        max_token_lifetime: Duration::from_secs(3600),
        egress_proxy: None,
        cursor_key: aprumo_axum::cursor::CursorKey::new([7; 32]),
        previous_cursor_key: None,
    }
}

fn config() -> Result<(HttpConfig, Arc<AtomicUsize>), ConfigError> {
    let fetches = Arc::new(AtomicUsize::new(0));
    let keys = json!({ "keys": [jwk("k1", &signing(1))] });
    Ok((HttpConfig::new(settings(keys, fetches.clone()))?, fetches))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn claims() -> Value {
    json!({
        "iss": ISS,
        "sub": "ana",
        "aud": [AUD],
        "iat": now(), "exp": now() + 300,
        "root": uuid_text(ROOT),
    })
}

fn token(header: &Value, claims: &Value, key: &SigningKey) -> String {
    let head = URL_SAFE_NO_PAD.encode(header.to_string());
    let body = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signed = format!("{head}.{body}");
    let signature = key.sign(signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

fn header() -> Value {
    json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "k1" })
}

async fn check(config: &HttpConfig, token: &str) -> Result<aprumo_axum::token::Verified, Invalid> {
    verify(config, token, SystemTime::now()).await
}

#[tokio::test]
async fn a_valid_token_passes() -> Result<(), Box<dyn std::error::Error>> {
    let (config, _) = config()?;
    let verified = check(&config, &token(&header(), &claims(), &signing(1))).await?;
    assert_eq!(verified.sub, "ana");
    assert_eq!(verified.root.raw(), ROOT);
    assert_eq!(verified.step_up_at, None);
    Ok(())
}

#[tokio::test]
async fn tokens_are_refused_for_each_broken_rule() -> Result<(), Box<dyn std::error::Error>> {
    let (config, _) = config()?;
    let key = signing(1);
    let with = |field: &str, value: Value| {
        let mut c = claims();
        c[field] = value;
        c
    };
    let header_with = |field: &str, value: Value| {
        let mut h = header();
        h[field] = value;
        h
    };
    let unsigned = {
        let head = URL_SAFE_NO_PAD
            .encode(json!({ "alg": "none", "typ": "at+jwt", "kid": "k1" }).to_string());
        let body = URL_SAFE_NO_PAD.encode(claims().to_string());
        format!("{head}.{body}.")
    };
    let cases: Vec<(&str, String)> = vec![
        ("alg none", unsigned),
        (
            "alg HS256",
            token(&header_with("alg", json!("HS256")), &claims(), &key),
        ),
        (
            "typ JWT",
            token(&header_with("typ", json!("JWT")), &claims(), &key),
        ),
        (
            "no typ",
            token(&json!({ "alg": "EdDSA", "kid": "k1" }), &claims(), &key),
        ),
        (
            "unknown kid",
            token(&header_with("kid", json!("k9")), &claims(), &key),
        ),
        (
            "issuer not listed",
            token(&header(), &with("iss", json!("https://evil.example")), &key),
        ),
        (
            "another API",
            token(
                &header(),
                &with("aud", json!(["https://other.example"])),
                &key,
            ),
        ),
        ("expired", {
            let mut c = with("exp", json!(now() - 120));
            c["iat"] = json!(now() - 200);
            token(&header(), &c, &key)
        }),
        (
            "not yet",
            token(&header(), &with("nbf", json!(now() + 120)), &key),
        ),
        ("no root", token(&header(), &with("root", json!("x")), &key)),
        ("wrong signature", token(&header(), &claims(), &signing(2))),
        (
            // jku is never followed: the configured key of `k1` decides, so a
            // token signed by the key the jku would serve fails.
            "jku elsewhere",
            token(
                &json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "k1", "jku": "https://evil.example/jwks" }),
                &claims(),
                &signing(3),
            ),
        ),
        (
            "crit",
            token(&header_with("crit", json!(["b64"])), &claims(), &key),
        ),
        (
            "act of another issuer",
            token(
                &header(),
                &with(
                    "act",
                    json!({ "sub": "bot", "iss": "https://other.example" }),
                ),
                &key,
            ),
        ),
        (
            // A chain of actors (RFC 8693): only one agent acts for `sub`.
            "act with an act inside",
            token(
                &header(),
                &with("act", json!({ "sub": "bot", "act": { "sub": "other" } })),
                &key,
            ),
        ),
        (
            "NUL in sub",
            token(&header(), &with("sub", json!("a\u{0}b")), &key),
        ),
    ];
    for (name, token) in cases {
        assert!(
            matches!(check(&config, &token).await, Err(Invalid(_))),
            "{name}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_step_up_counts_only_with_the_acr_and_a_recent_auth_time()
-> Result<(), Box<dyn std::error::Error>> {
    let (config, _) = config()?;
    let key = signing(1);
    let mut stepped = claims();
    stepped["acr"] = json!("urn:step-up");
    stepped["auth_time"] = json!(now() - 10);
    assert!(
        check(&config, &token(&header(), &stepped, &key))
            .await?
            .step_up_at
            .is_some()
    );
    stepped["auth_time"] = json!(now() - 600);
    assert!(
        check(&config, &token(&header(), &stepped, &key))
            .await?
            .step_up_at
            .is_none()
    );
    stepped["acr"] = json!("urn:password");
    stepped["auth_time"] = json!(now() - 10);
    assert!(
        check(&config, &token(&header(), &stepped, &key))
            .await?
            .step_up_at
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn unknown_kids_in_a_burst_fetch_the_jwks_once() -> Result<(), Box<dyn std::error::Error>> {
    let (config, fetches) = config()?;
    let key = signing(1);
    for n in 0..20 {
        let mut h = header();
        h["kid"] = json!(format!("unknown-{n}"));
        assert_eq!(
            check(&config, &token(&h, &claims(), &key)).await,
            Err(Invalid("unknown_kid"))
        );
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    Ok(())
}

#[test]
fn a_jwks_is_read_strictly() -> Result<(), Box<dyn std::error::Error>> {
    let ed = jwk("k1", &signing(1));
    // An RSA key with the same kid: the kid is ambiguous, never used.
    let rsa = json!({ "kty": "RSA", "kid": "k1", "n": "AQAB", "e": "AQAB" });
    let keys = parse_jwks(json!({ "keys": [ed.clone(), rsa] }).to_string().as_bytes())?;
    assert!(keys.is_empty());
    // Other key types are ignored, Ed25519 ones kept.
    let other = json!({ "kty": "EC", "crv": "P-256", "kid": "k2", "x": "AA", "y": "AA" });
    let keys = parse_jwks(
        json!({ "keys": [ed.clone(), other] })
            .to_string()
            .as_bytes(),
    )?;
    assert_eq!(keys.len(), 1);
    // A private key, a key for encryption or another alg: not used.
    let mut private = ed.clone();
    private["d"] = json!("AA");
    let mut encryption = ed.clone();
    encryption["use"] = json!("enc");
    let mut other_alg = ed.clone();
    other_alg["alg"] = json!("ES256");
    for key in [private, encryption, other_alg] {
        assert!(parse_jwks(json!({ "keys": [key] }).to_string().as_bytes())?.is_empty());
    }
    // Too large, too many keys.
    let huge = vec![b' '; MAX_JWKS_BYTES + 1];
    assert_eq!(parse_jwks(&huge), Err(KeyError::TooLarge));
    let many: Vec<Value> = (0..=MAX_JWKS_KEYS)
        .map(|n| jwk(&format!("k{n}"), &signing(1)))
        .collect();
    assert_eq!(
        parse_jwks(json!({ "keys": many }).to_string().as_bytes()),
        Err(KeyError::TooManyKeys)
    );
    Ok(())
}

#[test]
fn each_unsafe_configuration_is_refused_at_startup() {
    let fetches = Arc::new(AtomicUsize::new(0));
    let keys = || json!({ "keys": [] });
    let refused = |change: &dyn Fn(&mut HttpSettings)| {
        let mut s = settings(keys(), fetches.clone());
        change(&mut s);
        HttpConfig::new(s).err()
    };
    assert_eq!(
        refused(&|s| s.issuers.clear()),
        Some(ConfigError::NoIssuers)
    );
    assert_eq!(
        refused(&|s| s.issuers[0].iss = "http://idp.example".into()),
        Some(ConfigError::IssuerNotHttps {
            iss: "http://idp.example".into()
        })
    );
    assert_eq!(
        refused(&|s| s.api_audience.clear()),
        Some(ConfigError::EmptyAudience)
    );
    assert_eq!(
        refused(&|s| s.step_up_acr.clear()),
        Some(ConfigError::EmptyAcr)
    );
    assert_eq!(
        refused(&|s| s.root = RootSource::Claim(String::new())),
        Some(ConfigError::EmptyRootSource)
    );
    assert_eq!(
        refused(&|s| s.clock_skew = MAX_CLOCK_SKEW + Duration::from_secs(1)),
        Some(ConfigError::SkewTooLarge)
    );
    assert_eq!(
        refused(&|s| s.step_up_window = MAX_STEP_UP_WINDOW + Duration::from_secs(1)),
        Some(ConfigError::StepUpWindowTooLarge)
    );
    assert_eq!(
        refused(&|s| s.max_token_lifetime =
            aprumo_axum::config::MAX_TOKEN_LIFETIME + Duration::from_secs(1)),
        Some(ConfigError::TokenLifetime)
    );
    assert_eq!(
        refused(&|s| s.max_token_lifetime = Duration::ZERO),
        Some(ConfigError::TokenLifetime)
    );
    let mut twice = settings(keys(), fetches.clone());
    twice.issuers.push(Issuer {
        iss: ISS.into(),
        keys: IssuerKeys::Source(Box::new(Fixed {
            body: Vec::new(),
            fetches: fetches.clone(),
        })),
    });
    assert_eq!(
        HttpConfig::new(twice).err(),
        Some(ConfigError::DuplicateIssuer { iss: ISS.into() })
    );
}

#[cfg(feature = "jwks-http")]
#[test]
fn the_reference_fetcher_and_its_proxy_are_checked_at_startup() {
    use aprumo_axum::keys::HttpJwks;
    assert!(matches!(
        HttpJwks::new("http://idp.example/jwks", None),
        Err(KeyError::NotHttps)
    ));
    let fetches = Arc::new(AtomicUsize::new(0));
    let with = |keys: IssuerKeys, proxy: Option<&str>| {
        let mut settings = settings(json!({"keys": []}), fetches.clone());
        settings.issuers[0].keys = keys;
        settings.egress_proxy = proxy.map(str::to_owned);
        HttpConfig::new(settings).err()
    };
    assert_eq!(
        with(IssuerKeys::Https("http://idp.example/jwks".into()), None),
        Some(ConfigError::JwksNotHttps { iss: ISS.into() })
    );
    for proxy in ["socks5://proxy:1080", "proxy:3128", "http://"] {
        assert_eq!(
            with(
                IssuerKeys::Https("https://idp.example/jwks".into()),
                Some(proxy)
            ),
            Some(ConfigError::BadProxy {
                proxy: proxy.into()
            }),
            "{proxy}"
        );
    }
    // A cursor key that is all zeros, or a rotation to the same key.
    let mut zero = settings(json!({"keys": []}), fetches.clone());
    zero.cursor_key = aprumo_axum::cursor::CursorKey::new([0; 32]);
    assert_eq!(
        HttpConfig::new(zero).err(),
        Some(ConfigError::WeakCursorKey(
            aprumo_axum::config::WeakKey::CurrentZero
        ))
    );
    let mut zero_before = settings(json!({"keys": []}), fetches.clone());
    zero_before.previous_cursor_key = Some(aprumo_axum::cursor::CursorKey::new([0; 32]));
    assert_eq!(
        HttpConfig::new(zero_before).err(),
        Some(ConfigError::WeakCursorKey(
            aprumo_axum::config::WeakKey::PreviousZero
        ))
    );
    let mut same = settings(json!({"keys": []}), fetches.clone());
    same.previous_cursor_key = Some(aprumo_axum::cursor::CursorKey::new([7; 32]));
    assert_eq!(
        HttpConfig::new(same).err(),
        Some(ConfigError::WeakCursorKey(
            aprumo_axum::config::WeakKey::PreviousIsCurrent
        ))
    );
    // Credentials in a refused proxy never reach the error (or a log).
    assert_eq!(
        with(
            IssuerKeys::Https("https://idp.example/jwks".into()),
            Some("socks5://user:secret@proxy:1080/x")
        ),
        Some(ConfigError::BadProxy {
            proxy: "socks5://***@proxy:1080/x".into()
        })
    );
    // Checked even when no issuer fetches over HTTPS.
    let fixed = IssuerKeys::Source(Box::new(Fixed {
        body: Vec::new(),
        fetches: fetches.clone(),
    }));
    assert_eq!(
        with(fixed, Some("ftp://proxy")),
        Some(ConfigError::BadProxy {
            proxy: "ftp://proxy".into()
        })
    );
    assert_eq!(
        with(
            IssuerKeys::Https("https://idp.example/jwks".into()),
            Some("http://egress.internal:3128")
        ),
        None
    );
}

#[tokio::test]
async fn a_repeated_key_in_a_token_part_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let (config, _) = config()?;
    let head = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","alg":"EdDSA","typ":"at+jwt","kid":"k1"}"#);
    let body = URL_SAFE_NO_PAD.encode(claims().to_string());
    let signed = format!("{head}.{body}");
    let signature = signing(1).sign(signed.as_bytes());
    let token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    assert!(matches!(check(&config, &token).await, Err(Invalid(_))));
    Ok(())
}

#[tokio::test]
async fn an_act_of_the_same_issuer_names_the_agent() -> Result<(), Box<dyn std::error::Error>> {
    let (config, _) = config()?;
    let mut c = claims();
    c["act"] = json!({ "sub": "bot", "iss": ISS });
    let verified = check(&config, &token(&header(), &c, &signing(1))).await?;
    assert_eq!(verified.act, Some((ISS.to_owned(), "bot".to_owned())));
    Ok(())
}

#[tokio::test]
async fn the_root_can_come_from_a_resource_indicator() -> Result<(), Box<dyn std::error::Error>> {
    let fetches = Arc::new(AtomicUsize::new(0));
    let mut s = settings(json!({ "keys": [jwk("k1", &signing(1))] }), fetches);
    s.root = RootSource::Resource("https://api.example/r/".into());
    let config = HttpConfig::new(s)?;
    let resource = |root: u128| format!("https://api.example/r/{}", uuid_text(root));
    let mut c = claims();
    c["aud"] = json!([AUD, resource(ROOT)]);
    let verified = check(&config, &token(&header(), &c, &signing(1))).await?;
    assert_eq!(verified.root.raw(), ROOT);
    // Two roots in one token: refused.
    c["aud"] = json!([AUD, resource(ROOT), resource(ROOT + 1)]);
    assert_eq!(
        check(&config, &token(&header(), &c, &signing(1))).await,
        Err(Invalid("root"))
    );
    Ok(())
}

/// A source that answers once, then fails.
struct AnswersOnce {
    body: Vec<u8>,
    fetches: Arc<AtomicUsize>,
}

impl KeySource for AnswersOnce {
    fn fetch(&self) -> FetchFuture<'_> {
        let n = self.fetches.fetch_add(1, Ordering::SeqCst);
        let body = self.body.clone();
        Box::pin(async move {
            if n == 0 {
                Ok(body)
            } else {
                Err(KeyError::Fetch)
            }
        })
    }
}

#[tokio::test]
async fn cached_keys_outlive_a_failed_reload_until_they_expire() {
    use aprumo_axum::keys::{KEYS_TTL, KeyCache, MIN_RELOAD};
    use std::time::Instant;
    let fetches = Arc::new(AtomicUsize::new(0));
    let cache = KeyCache::new(Box::new(AnswersOnce {
        body: json!({ "keys": [jwk("k1", &signing(1))] })
            .to_string()
            .into_bytes(),
        fetches: fetches.clone(),
    }));
    let start = Instant::now();
    assert!(cache.key_at("k1", start).await.is_some());
    // An unknown kid before MIN_RELOAD does not fetch again.
    assert!(
        cache
            .key_at("k9", start + Duration::from_secs(1))
            .await
            .is_none()
    );
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    // After MIN_RELOAD it does; the fetch fails, k1 stays.
    let later = start + MIN_RELOAD + Duration::from_secs(1);
    assert!(cache.key_at("k9", later).await.is_none());
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
    assert!(cache.key_at("k1", later).await.is_some());
    // Past their lifetime, with no successful reload, keys are gone.
    let expired = start + KEYS_TTL + Duration::from_secs(1);
    assert!(cache.key_at("k1", expired).await.is_none());
}

#[tokio::test]
async fn iat_is_required_and_bounds_the_lifetime() -> Result<(), Box<dyn std::error::Error>> {
    let (config, _) = config()?;
    let key = signing(1);
    // The configured lifetime is one hour.
    let mut no_iat = claims();
    if let Some(c) = no_iat.as_object_mut() {
        c.remove("iat");
    }
    let mut future = claims();
    future["iat"] = json!(now() + 120);
    let mut too_long = claims();
    let at = now();
    too_long["iat"] = json!(at);
    too_long["exp"] = json!(at + 3601);
    for (name, why, c) in [
        ("no iat", "iat", no_iat),
        ("iat in the future", "iat_future", future),
        ("lives too long", "lifetime", too_long),
    ] {
        assert_eq!(
            check(&config, &token(&header(), &c, &key)).await,
            Err(Invalid(why)),
            "{name}"
        );
    }
    let mut within = claims();
    let at = now();
    within["iat"] = json!(at);
    within["exp"] = json!(at + 3600);
    assert!(
        check(&config, &token(&header(), &within, &key))
            .await
            .is_ok()
    );
    Ok(())
}
