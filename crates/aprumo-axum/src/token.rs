//! Access tokens: a JWT signed with EdDSA, checked strictly.
//!
//! Header: `alg` exactly `EdDSA`, `typ` `at+jwt` (RFC 9068), a `kid` the
//! issuer publishes; `jku`, `x5u`, `jwk` and `x5c` are never followed.
//! Claims: `iss` among the configured issuers, `aud` containing the API's
//! identifier, `exp` (and `nbf`, if any) within the configured skew, `iat`
//! not in the future with `exp − iat` within the configured lifetime, `sub`,
//! the root (a claim or a resource indicator), and optionally `acr` with
//! `auth_time` (a step-up) and `act` (an agent acting for `sub`, RFC 8693;
//! one agent, never a chain of actors).
// Refs: plan M5b.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aprumo::id::RootId;
use aprumo::wire::parse_uuid;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::Signature;
use serde_json::Value;

use crate::config::{HttpConfig, RootSource};

/// Largest token read, in bytes.
pub const MAX_TOKEN_BYTES: usize = 8 * 1024;

/// What a valid token says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    /// The issuer.
    pub iss: String,
    /// The subject (whom the identity table maps to a principal).
    pub sub: String,
    /// The root the token is for.
    pub root: RootId,
    /// When the subject stepped up, if within the window.
    pub step_up_at: Option<SystemTime>,
    /// An agent acting for the subject: its issuer and subject.
    pub act: Option<(String, String)>,
}

/// A token is refused (always the same answer to the client), with why,
/// for the server's own logs ([`crate::routes::Api::report_to`]).
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid token: {0}")]
pub struct Invalid(pub &'static str);

/// Checks `token` against `config` at `now`.
pub async fn verify(
    config: &HttpConfig,
    token: &str,
    now: SystemTime,
) -> Result<Verified, Invalid> {
    if token.len() > MAX_TOKEN_BYTES {
        return Err(Invalid("too_long"));
    }
    let mut parts = token.split('.');
    let (Some(header_b64), Some(payload_b64), Some(signature_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Invalid("not_three_parts"));
    };
    let header = json_part(header_b64)?;
    let claims = json_part(payload_b64)?;

    // Header: the algorithm is pinned, never chosen by the token.
    let text = |v: &Value, name: &str| v.get(name).and_then(Value::as_str).map(str::to_owned);
    if text(&header, "alg").as_deref() != Some("EdDSA") {
        return Err(Invalid("alg"));
    }
    let typ = text(&header, "typ").map(|t| t.to_ascii_lowercase());
    if !matches!(typ.as_deref(), Some("at+jwt" | "application/at+jwt")) {
        return Err(Invalid("typ"));
    }
    let kid = text(&header, "kid").ok_or(Invalid("kid"))?;
    // No extension is understood: a `crit` header is refused (RFC 7515).
    if header.get("crit").is_some() {
        return Err(Invalid("crit"));
    }

    // The issuer's key, then the signature, before trusting any claim.
    let iss = text(&claims, "iss").ok_or(Invalid("iss"))?;
    let (_, cache) = config
        .issuers
        .iter()
        .find(|(known, _)| *known == iss)
        .ok_or(Invalid("unknown_issuer"))?;
    let key = cache.key(&kid).await.ok_or(Invalid("unknown_kid"))?;
    let signature = URL_SAFE_NO_PAD
        .decode(signature_b64)
        .map_err(|_| Invalid("signature_encoding"))?;
    let signature = Signature::from_slice(&signature).map_err(|_| Invalid("signature_encoding"))?;
    let signed = format!("{header_b64}.{payload_b64}");
    key.verify_strict(signed.as_bytes(), &signature)
        .map_err(|_| Invalid("signature"))?;

    // Time, audience, subject, root.
    let now_secs = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Invalid("clock"))?
        .as_secs();
    let skew = config.clock_skew.as_secs();
    let exp = claims
        .get("exp")
        .and_then(Value::as_u64)
        .ok_or(Invalid("exp"))?;
    if now_secs > exp.saturating_add(skew) {
        return Err(Invalid("expired"));
    }
    // `iat` is required: not in the future, and the token lives at most
    // the configured lifetime.
    let iat = claims
        .get("iat")
        .and_then(Value::as_u64)
        .ok_or(Invalid("iat"))?;
    if iat > now_secs.saturating_add(skew) || exp < iat {
        return Err(Invalid("iat_future"));
    }
    if exp - iat > config.max_token_lifetime.as_secs() {
        return Err(Invalid("lifetime"));
    }
    if let Some(nbf) = claims.get("nbf") {
        let nbf = nbf.as_u64().ok_or(Invalid("nbf"))?;
        if now_secs.saturating_add(skew) < nbf {
            return Err(Invalid("not_yet_valid"));
        }
    }
    let audiences: Vec<String> = match claims.get("aud") {
        Some(Value::String(aud)) => vec![aud.clone()],
        Some(Value::Array(auds)) => auds
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => return Err(Invalid("aud")),
    };
    if !audiences.contains(&config.api_audience) {
        return Err(Invalid("audience"));
    }
    let sub = text(&claims, "sub")
        .filter(|s| usable(s))
        .ok_or(Invalid("sub"))?;
    let root = match &config.root {
        RootSource::Claim(name) => text(&claims, name).as_deref().and_then(parse_uuid),
        RootSource::Resource(prefix) => {
            let roots: Vec<u128> = audiences
                .iter()
                .filter_map(|a| a.strip_prefix(prefix.as_str()))
                .filter_map(parse_uuid)
                .collect();
            // One root per token.
            match roots.as_slice() {
                [root] => Some(*root),
                _ => None,
            }
        }
    }
    .map(RootId::from_raw)
    .ok_or(Invalid("root"))?;

    // A step-up: the configured acr, with a recent auth_time.
    let step_up_at = match (
        text(&claims, "acr"),
        claims.get("auth_time").and_then(Value::as_u64),
    ) {
        (Some(acr), Some(at)) if acr == config.step_up_acr => {
            let at = UNIX_EPOCH + Duration::from_secs(at);
            let age = now.duration_since(at).unwrap_or(Duration::MAX);
            (age <= config.step_up_window).then_some(at)
        }
        _ => None,
    };

    // An agent acting for the subject.
    let act = match claims.get("act") {
        None => None,
        Some(act) => {
            let act_sub = text(act, "sub")
                .filter(|s| usable(s))
                .ok_or(Invalid("act_sub"))?;
            // The agent is the token issuer's: an `act` naming another
            // issuer is refused.
            if text(act, "iss").is_some_and(|act_iss| act_iss != iss) {
                return Err(Invalid("act"));
            }
            // One agent acts for the subject: a chain of actors (an `act`
            // inside the `act`, RFC 8693 §4.1) is refused, never cut short.
            if act.get("act").is_some() {
                return Err(Invalid("act_chain"));
            }
            Some((iss.clone(), act_sub))
        }
    };
    Ok(Verified {
        iss,
        sub,
        root,
        step_up_at,
        act,
    })
}

/// A token part: one JSON object, read strictly (a repeated key is
/// refused, as in a body).
fn json_part(part: &str) -> Result<Value, Invalid> {
    let bytes = URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| Invalid("part_encoding"))?;
    let object = aprumo::wire::parse_object(&bytes).map_err(|_| Invalid("part_json"))?;
    Ok(Value::Object(object))
}

/// A subject: not empty, no NUL, at most the identity table's length.
fn usable(subject: &str) -> bool {
    !subject.is_empty() && subject.len() <= 255 && !subject.contains('\0')
}
