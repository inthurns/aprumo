//! Signing keys of each token issuer: a JWKS read strictly and cached.
//!
//! Only Ed25519 keys count (`kty: OKP`, `crv: Ed25519`, `use` absent or
//! `sig`, `alg` absent or `EdDSA`); other keys are ignored, and a `kid`
//! that appears twice (whatever the key type) is never used. The JWKS URL
//! comes only from the configuration: the `jku`, `x5u`, `jwk` and `x5c`
//! headers of a token are ignored.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::VerifyingKey;
use tokio::sync::{Mutex, RwLock};

/// Largest JWKS document read, in bytes.
pub const MAX_JWKS_BYTES: usize = 64 * 1024;
/// Most keys a JWKS may hold.
pub const MAX_JWKS_KEYS: usize = 16;
/// How long fetched keys are used before they must be fetched again.
pub const KEYS_TTL: Duration = Duration::from_secs(60 * 60);
/// Least time between two fetches (an unknown `kid` asks for one).
pub const MIN_RELOAD: Duration = Duration::from_secs(30);
/// Longest time a fetch may take.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

/// Why keys could not be had.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// The fetch failed (network, status, timeout).
    #[error("could not fetch the JWKS")]
    Fetch,
    /// The JWKS URL answered with a redirect, which is never followed.
    #[error("the JWKS URL redirects; configure the final URL")]
    Redirected,
    /// The egress proxy is not an `http://` or `https://` URL.
    #[error("the egress proxy is not a valid http(s) URL")]
    BadProxy,
    /// The document is larger than [`MAX_JWKS_BYTES`].
    #[error("the JWKS is too large")]
    TooLarge,
    /// The document holds more than [`MAX_JWKS_KEYS`] keys.
    #[error("the JWKS has too many keys")]
    TooManyKeys,
    /// Not a JWKS.
    #[error("not a JWKS")]
    Malformed,
    /// A JWKS URL that is not HTTPS.
    #[error("a JWKS URL must be https")]
    NotHttps,
}

/// The future a [`KeySource`] returns.
pub type FetchFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<u8>, KeyError>> + Send + 'a>>;

/// Where an issuer's JWKS comes from (the base reads and caches it).
pub trait KeySource: Send + Sync {
    /// The JWKS document, as bytes.
    fn fetch(&self) -> FetchFuture<'_>;
}

/// Reads a JWKS strictly: the usable Ed25519 keys by `kid`.
pub fn parse_jwks(bytes: &[u8]) -> Result<BTreeMap<String, VerifyingKey>, KeyError> {
    if bytes.len() > MAX_JWKS_BYTES {
        return Err(KeyError::TooLarge);
    }
    let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| KeyError::Malformed)?;
    let keys = json
        .get("keys")
        .and_then(serde_json::Value::as_array)
        .ok_or(KeyError::Malformed)?;
    if keys.len() > MAX_JWKS_KEYS {
        return Err(KeyError::TooManyKeys);
    }
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for key in keys {
        if let Some(kid) = key.get("kid").and_then(serde_json::Value::as_str) {
            *seen.entry(kid).or_default() += 1;
        }
    }
    let mut usable = BTreeMap::new();
    for key in keys {
        let Some(kid) = key.get("kid").and_then(serde_json::Value::as_str) else {
            continue;
        };
        // A kid that names two keys is ambiguous: never used.
        if seen.get(kid).copied() != Some(1) {
            continue;
        }
        let Some(verifying) = ed25519_key(key) else {
            continue;
        };
        usable.insert(kid.to_owned(), verifying);
    }
    Ok(usable)
}

/// An Ed25519 signing key, if `key` is exactly one.
fn ed25519_key(key: &serde_json::Value) -> Option<VerifyingKey> {
    let text = |name: &str| key.get(name).and_then(serde_json::Value::as_str);
    let kind_ok = text("kty") == Some("OKP") && text("crv") == Some("Ed25519");
    let use_ok =
        text("use").is_none_or(|u| u == "sig") && key.get("use").is_none_or(|u| u.is_string());
    let alg_ok =
        text("alg").is_none_or(|a| a == "EdDSA") && key.get("alg").is_none_or(|a| a.is_string());
    if !kind_ok || !use_ok || !alg_ok || key.get("d").is_some() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(text("x")?).ok()?;
    let bytes: [u8; 32] = bytes.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok()
}

/// What a cache holds.
struct Cached {
    keys: BTreeMap<String, VerifyingKey>,
    fetched_at: Option<Instant>,
    tried_at: Option<Instant>,
}

/// An issuer's keys, fetched when unknown (no more often than
/// [`MIN_RELOAD`]) and used for [`KEYS_TTL`]. A failed fetch keeps the keys
/// it had until they expire. A known key is served from the cache without
/// waiting on any fetch; one fetch runs at a time.
pub struct KeyCache {
    source: Box<dyn KeySource>,
    state: RwLock<Cached>,
    fetching: Mutex<()>,
}

impl KeyCache {
    /// A cache over `source`, empty until the first token.
    pub fn new(source: Box<dyn KeySource>) -> Self {
        Self {
            source,
            state: RwLock::new(Cached {
                keys: BTreeMap::new(),
                fetched_at: None,
                tried_at: None,
            }),
            fetching: Mutex::new(()),
        }
    }

    /// The key `kid` names, if the issuer publishes it.
    pub async fn key(&self, kid: &str) -> Option<VerifyingKey> {
        self.key_at(kid, Instant::now()).await
    }

    /// [`KeyCache::key`] as of `now` (the clock is a parameter so that expiry
    /// and reloading can be checked).
    pub async fn key_at(&self, kid: &str, now: Instant) -> Option<VerifyingKey> {
        let fresh = |state: &Cached| {
            state
                .fetched_at
                .is_some_and(|at| now.saturating_duration_since(at) < KEYS_TTL)
        };
        {
            let state = self.state.read().await;
            if fresh(&state)
                && let Some(key) = state.keys.get(kid)
            {
                return Some(*key);
            }
        }
        // One fetch at a time; others with an unknown kid wait for it.
        let _fetching = self.fetching.lock().await;
        let may_try = {
            let state = self.state.read().await;
            state
                .tried_at
                .is_none_or(|at| now.saturating_duration_since(at) >= MIN_RELOAD)
        };
        if may_try {
            self.state.write().await.tried_at = Some(now);
            let fetched = tokio::time::timeout(FETCH_TIMEOUT, self.source.fetch()).await;
            if let Ok(Ok(bytes)) = fetched
                && let Ok(keys) = parse_jwks(&bytes)
            {
                let mut state = self.state.write().await;
                state.keys = keys;
                state.fetched_at = Some(now);
            }
        }
        let state = self.state.read().await;
        if !fresh(&state) {
            return None;
        }
        state.keys.get(kid).copied()
    }
}

/// The reference [`KeySource`]: the JWKS at an HTTPS URL, at most
/// [`MAX_JWKS_BYTES`], within [`FETCH_TIMEOUT`]. A redirect is never
/// followed (design B5): a 3xx is [`KeyError::Redirected`]. No proxy is read
/// from the environment; the only proxy is the one given here (in
/// production, the egress proxy, design B5).
#[cfg(feature = "jwks-http")]
pub struct HttpJwks {
    url: reqwest::Url,
    client: reqwest::Client,
}

#[cfg(feature = "jwks-http")]
impl HttpJwks {
    /// Fetches the JWKS at `url` (HTTPS only), through `proxy` if given.
    pub fn new(url: &str, proxy: Option<&str>) -> Result<Self, KeyError> {
        Self::build(url, proxy, None)
    }

    // `extra_root`: only the tests' CA (a real TLS server in the tests).
    fn build(
        url: &str,
        proxy: Option<&str>,
        extra_root: Option<reqwest::Certificate>,
    ) -> Result<Self, KeyError> {
        let url = reqwest::Url::parse(url).map_err(|_| KeyError::NotHttps)?;
        if url.scheme() != "https" || url.host_str().is_none() {
            return Err(KeyError::NotHttps);
        }
        // `no_proxy` first: it drops the environment's proxies (and any set
        // before it); the explicit one comes after.
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .timeout(FETCH_TIMEOUT)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none());
        if let Some(proxy) = proxy {
            builder = builder.proxy(egress_proxy(proxy)?);
        }
        if let Some(root) = extra_root {
            builder = builder.add_root_certificate(root);
        }
        let client = builder.build().map_err(|_| KeyError::Fetch)?;
        Ok(Self { url, client })
    }
}

/// The egress proxy: an `http://` or `https://` URL with a host.
#[cfg(feature = "jwks-http")]
pub(crate) fn egress_proxy(proxy: &str) -> Result<reqwest::Proxy, KeyError> {
    let parsed = reqwest::Url::parse(proxy).map_err(|_| KeyError::BadProxy)?;
    let scheme_ok = matches!(parsed.scheme(), "http" | "https");
    if !scheme_ok || parsed.host_str().is_none() {
        return Err(KeyError::BadProxy);
    }
    reqwest::Proxy::all(parsed).map_err(|_| KeyError::BadProxy)
}

#[cfg(feature = "jwks-http")]
impl KeySource for HttpJwks {
    fn fetch(&self) -> FetchFuture<'_> {
        Box::pin(async move {
            let mut response = self
                .client
                .get(self.url.clone())
                .send()
                .await
                .map_err(|_| KeyError::Fetch)?;
            if response.status().is_redirection() {
                return Err(KeyError::Redirected);
            }
            if !response.status().is_success() {
                return Err(KeyError::Fetch);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| KeyError::Fetch)? {
                if body.len() + chunk.len() > MAX_JWKS_BYTES {
                    return Err(KeyError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(body)
        })
    }
}

/// The reference source against a real TLS server (a test CA, two names for
/// one server: `localhost` and `127.0.0.1` are different hosts), and a
/// CONNECT proxy.
#[cfg(all(test, feature = "jwks-http"))]
mod tls_tests {
    use super::{HttpJwks, KeyError, KeySource, MAX_JWKS_BYTES};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_rustls::TlsAcceptor;
    use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

    type Failure = Box<dyn std::error::Error + Send + Sync>;

    const CA: &[u8] = include_bytes!("../testdata/ca.der");
    const LEAF: &[u8] = include_bytes!("../testdata/leaf.der");
    const LEAF_KEY: &[u8] = include_bytes!("../testdata/leaf.key.der");
    const JWKS: &str = r#"{"keys":[]}"#;

    /// What the server answers to `GET /start`.
    #[derive(Clone, Copy)]
    enum Answer {
        /// A 302 to `https://{host}:{port}/jwks`.
        Redirect(&'static str),
        /// The JWKS.
        Jwks,
        /// A body of this many bytes, streamed with no Content-Length.
        Giant(usize),
    }

    /// Serves `/start` with `first` and anything else with the JWKS; counts
    /// requests: `[/start, other]`.
    async fn serve(first: Answer) -> Result<(u16, Arc<[AtomicUsize; 2]>), Failure> {
        // ring, as reqwest's client; post-quantum key exchange (why this is
        // deprecated) does not matter for a local test server.
        #[expect(deprecated, reason = "test server on ring, like the client")]
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let config = tokio_rustls::rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(LEAF.to_vec())],
                PrivateKeyDer::try_from(LEAF_KEY.to_vec())?,
            )?;
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let hits: Arc<[AtomicUsize; 2]> = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let counted = hits.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let hits = counted.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut request = vec![0u8; 4096];
                    let Ok(n) = tls.read(&mut request).await else {
                        return;
                    };
                    let line = String::from_utf8_lossy(&request[..n]).into_owned();
                    let answer = if line.starts_with("GET /start ") {
                        hits[0].fetch_add(1, Ordering::SeqCst);
                        first
                    } else {
                        hits[1].fetch_add(1, Ordering::SeqCst);
                        Answer::Jwks
                    };
                    let _ = respond(&mut tls, answer, port).await;
                });
            }
        });
        Ok((port, hits))
    }

    async fn respond<S: AsyncWriteExt + Unpin>(
        out: &mut S,
        answer: Answer,
        port: u16,
    ) -> std::io::Result<()> {
        match answer {
            Answer::Redirect(host) => {
                let head = format!(
                    "HTTP/1.1 302 Found\r\nLocation: https://{host}:{port}/jwks\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                out.write_all(head.as_bytes()).await?;
            }
            Answer::Jwks => {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    JWKS.len()
                );
                out.write_all(head.as_bytes()).await?;
                out.write_all(JWKS.as_bytes()).await?;
            }
            Answer::Giant(size) => {
                out.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
                )
                .await?;
                let chunk = vec![b' '; 16 * 1024];
                let mut sent = 0;
                while sent < size {
                    out.write_all(&chunk).await?;
                    sent += chunk.len();
                }
            }
        }
        out.shutdown().await
    }

    /// A CONNECT proxy on a local port; counts the tunnels it opened.
    async fn connect_proxy() -> Result<(u16, Arc<AtomicUsize>), Failure> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let tunnels = Arc::new(AtomicUsize::new(0));
        let counted = tunnels.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let counted = counted.clone();
                tokio::spawn(async move {
                    let mut head = vec![0u8; 4096];
                    let Ok(n) = client.read(&mut head).await else {
                        return;
                    };
                    let text = String::from_utf8_lossy(&head[..n]).into_owned();
                    let Some(target) = text
                        .strip_prefix("CONNECT ")
                        .and_then(|rest| rest.split(' ').next())
                    else {
                        return;
                    };
                    // The test server listens on 127.0.0.1 whatever name
                    // the client used.
                    let port = target.rsplit(':').next().unwrap_or_default();
                    let Ok(mut upstream) = TcpStream::connect(format!("127.0.0.1:{port}")).await
                    else {
                        return;
                    };
                    counted.fetch_add(1, Ordering::SeqCst);
                    if client
                        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                });
            }
        });
        Ok((port, tunnels))
    }

    fn source(url: &str, proxy: Option<&str>) -> Result<HttpJwks, KeyError> {
        let ca = reqwest::Certificate::from_der(CA).map_err(|_| KeyError::Fetch)?;
        HttpJwks::build(url, proxy, Some(ca))
    }

    #[tokio::test]
    async fn the_jwks_is_fetched_over_real_tls() -> Result<(), Failure> {
        let (port, hits) = serve(Answer::Jwks).await?;
        let body = source(&format!("https://localhost:{port}/start"), None)?
            .fetch()
            .await?;
        assert_eq!(body, JWKS.as_bytes());
        assert_eq!(hits[0].load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_redirect_is_never_followed() -> Result<(), Failure> {
        // To the same host, and to another (`127.0.0.1` is another host for
        // the same server; the certificate covers it).
        for host in ["localhost", "127.0.0.1"] {
            let (port, hits) = serve(Answer::Redirect(host)).await?;
            let fetched = source(&format!("https://localhost:{port}/start"), None)?
                .fetch()
                .await;
            assert_eq!(fetched, Err(KeyError::Redirected), "{host}");
            assert_eq!(hits[0].load(Ordering::SeqCst), 1);
            assert_eq!(hits[1].load(Ordering::SeqCst), 0, "{host} was asked");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_giant_jwks_is_cut_at_the_ceiling() -> Result<(), Failure> {
        const { assert!(MAX_JWKS_BYTES < 64 * 1024 * 1024) };
        // 64 MiB announced by nothing (no Content-Length): reading stops at
        // the ceiling instead of holding it all.
        let (port, _) = serve(Answer::Giant(64 * 1024 * 1024)).await?;
        let fetched = source(&format!("https://localhost:{port}/start"), None)?
            .fetch()
            .await;
        assert_eq!(fetched, Err(KeyError::TooLarge));
        Ok(())
    }

    #[tokio::test]
    async fn the_explicit_proxy_is_the_only_way_out() -> Result<(), Failure> {
        let (port, hits) = serve(Answer::Jwks).await?;
        let url = format!("https://localhost:{port}/start");
        // Through the configured proxy: one tunnel.
        let (proxy_port, tunnels) = connect_proxy().await?;
        let proxy = format!("http://127.0.0.1:{proxy_port}");
        source(&url, Some(&proxy))?.fetch().await?;
        assert_eq!(tunnels.load(Ordering::SeqCst), 1);
        // A proxy that is down: the fetch fails rather than going direct.
        let dead = TcpListener::bind("127.0.0.1:0").await?;
        let dead_port = dead.local_addr()?.port();
        drop(dead);
        let down = source(&url, Some(&format!("http://127.0.0.1:{dead_port}")))?
            .fetch()
            .await;
        assert_eq!(down, Err(KeyError::Fetch));
        assert_eq!(hits[0].load(Ordering::SeqCst), 1, "went around the proxy");
        // Not a URL: refused when built.
        assert!(matches!(
            source(&url, Some("socks5://127.0.0.1:1")),
            Err(KeyError::BadProxy)
        ));
        Ok(())
    }

    /// Run by `the_environments_proxy_is_ignored` in a child process with
    /// `HTTPS_PROXY`/`ALL_PROXY` pointing at a dead port: the fetch goes
    /// direct.
    #[tokio::test]
    #[ignore = "run by the_environments_proxy_is_ignored, with proxy variables set"]
    async fn child_fetches_direct_despite_proxy_variables() -> Result<(), Failure> {
        let (port, hits) = serve(Answer::Jwks).await?;
        source(&format!("https://localhost:{port}/start"), None)?
            .fetch()
            .await?;
        assert_eq!(hits[0].load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[test]
    fn the_environments_proxy_is_ignored() -> Result<(), Failure> {
        let dead = std::net::TcpListener::bind("127.0.0.1:0")?;
        let dead_port = dead.local_addr()?.port();
        drop(dead);
        let proxy = format!("http://127.0.0.1:{dead_port}");
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "keys::tls_tests::child_fetches_direct_despite_proxy_variables",
                "--ignored",
            ])
            .env("HTTPS_PROXY", &proxy)
            .env("https_proxy", &proxy)
            .env("ALL_PROXY", &proxy)
            .env("all_proxy", &proxy)
            .status()?;
        assert!(status.success());
        Ok(())
    }

    #[tokio::test]
    async fn the_test_ca_is_not_trusted_by_the_reference_source() -> Result<(), Failure> {
        // Without the test CA (as `HttpJwks::new` builds it), the server is
        // refused: the tests above trust it only through `build`.
        let (port, hits) = serve(Answer::Jwks).await?;
        let fetched = HttpJwks::new(&format!("https://localhost:{port}/start"), None)?
            .fetch()
            .await;
        assert_eq!(fetched, Err(KeyError::Fetch));
        assert_eq!(
            hits[0].load(Ordering::SeqCst) + hits[1].load(Ordering::SeqCst),
            0
        );
        Ok(())
    }
}
