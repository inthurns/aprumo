//! How the HTTP layer trusts tokens, written in code by the app (the base
//! reads no file and no environment variable).

use std::time::Duration;

use aprumo_postgres::executor::STEP_UP_WINDOW;

use crate::cursor::CursorKey;
use crate::keys::{KeyCache, KeySource};

/// Largest clock skew accepted on `exp` and `nbf`.
pub const MAX_CLOCK_SKEW: Duration = Duration::from_secs(120);

/// Longest token lifetime (`exp − iat`) an app may accept.
pub const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// Largest step-up window an app may configure (the executor's own).
pub const MAX_STEP_UP_WINDOW: Duration = STEP_UP_WINDOW;

/// Where the root of a request comes from in its token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootSource {
    /// A claim holding the root's id (text UUID).
    Claim(String),
    /// A resource indicator (RFC 8707): an `aud` entry `<prefix><root id>`.
    Resource(String),
}

/// A token issuer the API trusts, and where its keys come from.
pub struct Issuer {
    /// `iss`, an HTTPS URL.
    pub iss: String,
    /// Its JWKS.
    pub keys: IssuerKeys,
}

/// Where an issuer's JWKS comes from.
pub enum IssuerKeys {
    /// The JWKS at this HTTPS URL, fetched by [`crate::keys::HttpJwks`]:
    /// never following a redirect, through
    /// [`HttpSettings::egress_proxy`] when set.
    #[cfg(feature = "jwks-http")]
    Https(String),
    /// Any other source (the app's own).
    Source(Box<dyn KeySource>),
}

/// Every value of [`HttpConfig`], all required.
pub struct HttpSettings {
    /// The identifier of this API: every token's `aud` contains it.
    pub api_audience: String,
    /// The issuers trusted.
    pub issuers: Vec<Issuer>,
    /// Where the root comes from.
    pub root: RootSource,
    /// The `acr` a step-up yields.
    pub step_up_acr: String,
    /// How recent `auth_time` must be for a step-up (at most
    /// [`MAX_STEP_UP_WINDOW`]).
    pub step_up_window: Duration,
    /// Clock skew accepted on `exp`/`nbf`/`iat` (at most
    /// [`MAX_CLOCK_SKEW`]).
    pub clock_skew: Duration,
    /// Longest `exp − iat` accepted (at most [`MAX_TOKEN_LIFETIME`]).
    pub max_token_lifetime: Duration,
    /// The egress proxy the JWKS fetches go through (`http://` or
    /// `https://`, CONNECT), or none. Only from here: no proxy is read from
    /// the environment. In production, the egress proxy with an allowlist
    /// (design B5).
    pub egress_proxy: Option<String>,
    /// The key list cursors are sealed with (32 bytes, from the app's secret
    /// store; never logged).
    pub cursor_key: CursorKey,
    /// A second key cursors may be opened with; new ones use `cursor_key`.
    /// Rotate in three deploys, so no instance meets a cursor it cannot
    /// open: (1) the new key here, the old one still in `cursor_key`;
    /// (2) swap them; (3) after [`crate::cursor::CURSOR_TTL`], remove the
    /// old one.
    pub previous_cursor_key: Option<CursorKey>,
}

/// Why a configuration is refused at startup.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// No issuer.
    #[error("no issuer is trusted")]
    NoIssuers,
    /// An issuer that is not an HTTPS URL.
    #[error("issuer `{iss}` is not https")]
    IssuerNotHttps {
        /// The issuer.
        iss: String,
    },
    /// The same issuer twice.
    #[error("issuer `{iss}` is listed twice")]
    DuplicateIssuer {
        /// The issuer.
        iss: String,
    },
    /// No audience.
    #[error("the API audience is empty")]
    EmptyAudience,
    /// No step-up `acr`.
    #[error("the step-up acr is empty")]
    EmptyAcr,
    /// No root claim or resource prefix.
    #[error("the root source is empty")]
    EmptyRootSource,
    /// Clock skew above [`MAX_CLOCK_SKEW`].
    #[error("the clock skew is above its ceiling")]
    SkewTooLarge,
    /// Token lifetime zero or above [`MAX_TOKEN_LIFETIME`].
    #[error("the token lifetime is zero or above its ceiling")]
    TokenLifetime,
    /// Step-up window above [`MAX_STEP_UP_WINDOW`].
    #[error("the step-up window is above its ceiling")]
    StepUpWindowTooLarge,
    /// The egress proxy is not an `http://` or `https://` URL.
    #[error("the egress proxy `{proxy}` is not a valid http(s) URL")]
    BadProxy {
        /// The proxy as given, with any credentials (`user:pass@`) shown as
        /// `***@`: the error may reach a log.
        proxy: String,
    },
    /// A cursor key that is all zeros (a placeholder, not a secret), or a
    /// previous key equal to the current one.
    #[error("{0}")]
    WeakCursorKey(WeakKey),
    /// An issuer's JWKS URL is not HTTPS.
    #[error("the JWKS of issuer `{iss}` is not an https URL")]
    JwksNotHttps {
        /// The issuer.
        iss: String,
    },
}

/// Which cursor key is weak, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WeakKey {
    /// `cursor_key` is all zeros (a placeholder, not a secret).
    #[error("cursor_key is all zeros (a placeholder, not a secret)")]
    CurrentZero,
    /// `previous_cursor_key` is all zeros.
    #[error("previous_cursor_key is all zeros (a placeholder, not a secret)")]
    PreviousZero,
    /// `previous_cursor_key` is `cursor_key`: no rotation happened.
    #[error("previous_cursor_key is the same as cursor_key (rotate to a new key)")]
    PreviousIsCurrent,
}

/// The egress proxy is a valid `http(s)://` URL with a host (it is used only
/// to fetch JWKS, so without `jwks-http` any proxy is refused).
fn check_proxy(proxy: &str) -> Result<(), ConfigError> {
    let bad = || ConfigError::BadProxy {
        proxy: without_credentials(proxy),
    };
    #[cfg(feature = "jwks-http")]
    return crate::keys::egress_proxy(proxy)
        .map(|_| ())
        .map_err(|_| bad());
    #[cfg(not(feature = "jwks-http"))]
    return Err(bad());
}

/// `proxy` with the credentials of its authority (`user:pass@`) replaced
/// by `***@`.
fn without_credentials(proxy: &str) -> String {
    let Some((scheme, rest)) = proxy.split_once("://") else {
        return proxy.to_owned();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(authority_end);
    let Some((_, host)) = authority.rsplit_once('@') else {
        return proxy.to_owned();
    };
    format!("{scheme}://***@{host}{path}")
}

/// A checked configuration.
pub struct HttpConfig {
    pub(crate) api_audience: String,
    pub(crate) issuers: Vec<(String, KeyCache)>,
    pub(crate) root: RootSource,
    pub(crate) step_up_acr: String,
    pub(crate) step_up_window: Duration,
    pub(crate) clock_skew: Duration,
    pub(crate) max_token_lifetime: Duration,
    pub(crate) cursor_key: CursorKey,
    pub(crate) previous_cursor_key: Option<CursorKey>,
}

impl HttpConfig {
    /// Checks `settings`; refuses anything that would weaken validation.
    pub fn new(settings: HttpSettings) -> Result<Self, ConfigError> {
        if settings.issuers.is_empty() {
            return Err(ConfigError::NoIssuers);
        }
        if settings.api_audience.is_empty() {
            return Err(ConfigError::EmptyAudience);
        }
        if settings.step_up_acr.is_empty() {
            return Err(ConfigError::EmptyAcr);
        }
        let root_empty = match &settings.root {
            RootSource::Claim(name) | RootSource::Resource(name) => name.is_empty(),
        };
        if root_empty {
            return Err(ConfigError::EmptyRootSource);
        }
        if settings.clock_skew > MAX_CLOCK_SKEW {
            return Err(ConfigError::SkewTooLarge);
        }
        if settings.step_up_window > MAX_STEP_UP_WINDOW {
            return Err(ConfigError::StepUpWindowTooLarge);
        }
        if settings.max_token_lifetime.is_zero() || settings.max_token_lifetime > MAX_TOKEN_LIFETIME
        {
            return Err(ConfigError::TokenLifetime);
        }
        if settings.cursor_key.is_zero() {
            return Err(ConfigError::WeakCursorKey(WeakKey::CurrentZero));
        }
        if let Some(previous) = &settings.previous_cursor_key {
            if previous.is_zero() {
                return Err(ConfigError::WeakCursorKey(WeakKey::PreviousZero));
            }
            if previous.same_as(&settings.cursor_key) {
                return Err(ConfigError::WeakCursorKey(WeakKey::PreviousIsCurrent));
            }
        }
        if let Some(proxy) = &settings.egress_proxy {
            check_proxy(proxy)?;
        }
        let mut issuers: Vec<(String, KeyCache)> = Vec::new();
        for issuer in settings.issuers {
            let https = issuer
                .iss
                .strip_prefix("https://")
                .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'));
            if !https {
                return Err(ConfigError::IssuerNotHttps { iss: issuer.iss });
            }
            if issuers.iter().any(|(iss, _)| *iss == issuer.iss) {
                return Err(ConfigError::DuplicateIssuer { iss: issuer.iss });
            }
            let source = match issuer.keys {
                #[cfg(feature = "jwks-http")]
                IssuerKeys::Https(url) => {
                    let proxy = settings.egress_proxy.as_deref();
                    match crate::keys::HttpJwks::new(&url, proxy) {
                        Ok(jwks) => Box::new(jwks) as Box<dyn KeySource>,
                        Err(crate::keys::KeyError::BadProxy) => {
                            return Err(ConfigError::BadProxy {
                                proxy: without_credentials(proxy.unwrap_or_default()),
                            });
                        }
                        Err(_) => return Err(ConfigError::JwksNotHttps { iss: issuer.iss }),
                    }
                }
                IssuerKeys::Source(source) => source,
            };
            issuers.push((issuer.iss, KeyCache::new(source)));
        }
        Ok(Self {
            api_audience: settings.api_audience,
            issuers,
            root: settings.root,
            step_up_acr: settings.step_up_acr,
            step_up_window: settings.step_up_window,
            clock_skew: settings.clock_skew,
            max_token_lifetime: settings.max_token_lifetime,
            cursor_key: settings.cursor_key,
            previous_cursor_key: settings.previous_cursor_key,
        })
    }
}
