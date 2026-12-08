//! Configuration, JWKS and token checks, without a database.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aprumo::wire::uuid_text;
use aprumo_axum::config::{
    ConfigError, HttpConfig, HttpSettings, Issuer, MAX_CLOCK_SKEW, MAX_STEP_UP_WINDOW, RootSource,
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
            keys: Box::new(Fixed {
                body: keys.to_string().into_bytes(),
                fetches,
            }),
        }],
        root: RootSource::Claim("root".into()),
        step_up_acr: "urn:step-up".into(),
        step_up_window: Duration::from_secs(60),
        clock_skew: Duration::from_secs(30),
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
        "exp": now() + 300,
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
        (
            "expired",
            token(&header(), &with("exp", json!(now() - 120)), &key),
        ),
        (
            "not yet",
            token(&header(), &with("nbf", json!(now() + 120)), &key),
        ),
        ("no root", token(&header(), &with("root", json!("x")), &key)),
        ("wrong signature", token(&header(), &claims(), &signing(2))),
        (
            // jku is never followed: the configured JWKS decides.
            "jku elsewhere",
            token(
                &json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "evil", "jku": "https://evil.example/jwks" }),
                &claims(),
                &signing(3),
            ),
        ),
    ];
    for (name, token) in cases {
        assert_eq!(check(&config, &token).await, Err(Invalid), "{name}");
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
            Err(Invalid)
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
    let mut twice = settings(keys(), fetches.clone());
    twice.issuers.push(Issuer {
        iss: ISS.into(),
        keys: Box::new(Fixed {
            body: Vec::new(),
            fetches: fetches.clone(),
        }),
    });
    assert_eq!(
        HttpConfig::new(twice).err(),
        Some(ConfigError::DuplicateIssuer { iss: ISS.into() })
    );
}

#[cfg(feature = "jwks-http")]
#[test]
fn the_reference_fetcher_stays_on_https_and_its_host() -> Result<(), Box<dyn std::error::Error>> {
    use aprumo_axum::keys::{HttpJwks, MAX_REDIRECTS, same_host_redirect};
    assert!(matches!(
        HttpJwks::new("http://idp.example/jwks"),
        Err(KeyError::NotHttps)
    ));
    let host = Some("idp.example");
    let same = reqwest::Url::parse("https://idp.example/other")?;
    let elsewhere = reqwest::Url::parse("https://evil.example/jwks")?;
    let plain = reqwest::Url::parse("http://idp.example/jwks")?;
    assert!(same_host_redirect(host, &same, 0));
    assert!(!same_host_redirect(host, &elsewhere, 0));
    assert!(!same_host_redirect(host, &plain, 0));
    assert!(!same_host_redirect(host, &same, MAX_REDIRECTS));
    Ok(())
}
