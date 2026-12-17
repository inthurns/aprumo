//! The bank served over HTTP: what an app's `main` does, in order.
//!
//! The app reads its own configuration (here, environment variables; the
//! base reads none):
//!
//! ```sh
//! # A superuser, only to migrate (the first migration creates the roles).
//! export BANK_ADMIN_URL=postgres://postgres:postgres@localhost:5432/bank
//! # The roles it created log in; give them passwords once, as a superuser:
//! #   ALTER ROLE aprumo_app PASSWORD '...';
//! #   ALTER ROLE aprumo_shredder PASSWORD '...';
//! export BANK_APP_URL=postgres://aprumo_app:...@localhost:5432/bank
//! export BANK_SHREDDER_URL=postgres://aprumo_shredder:...@localhost:5432/bank
//! export BANK_ISSUER=https://idp.example          # `iss` of the tokens
//! export BANK_JWKS=https://idp.example/jwks.json  # its final URL (no redirects)
//! export BANK_AUDIENCE=https://bank.example       # this API, in every `aud`
//! export BANK_CURSOR_KEY=<64 hex digits>          # seals list cursors (a secret)
//!
//! # Once: migrate and create a root with its first admin (an identity of
//! # the issuer); prints the root's id.
//! cargo run -p bank --example server -- init <sub of the first admin>
//! # Then: serve on 127.0.0.1:8080 (tokens carry the root in the `root` claim).
//! cargo run -p bank --example server -- serve
//! ```
//!
//! Roles, identities and delegations are given in Rust (`Executor::give_role`,
//! `add_identity`, `delegate`): the `Caller` they take must come from a
//! verified token (`aprumo_axum::token::verify`), its `step_up_at` from the
//! token's `auth_time` and `acr`. Never set `step_up_at` by hand outside tests:
//! that skips the step-up.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use aprumo::id::RootId;
use aprumo::principal::{Principal, PrincipalKind};
use aprumo::wire::{parse_uuid, uuid_text};
use aprumo_axum::config::{HttpConfig, HttpSettings, Issuer, IssuerKeys, RootSource};
use aprumo_axum::cursor::CursorKey;
use aprumo_axum::pool::Pool;
use aprumo_axum::routes::{Api, router};
use aprumo_postgres::executor::{Executor, sweep_idempotency};
use aprumo_postgres::roles::Identity;
use tokio_postgres::{Client, Config, NoTls};

/// How often expired idempotency keys are deleted.
const SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);

/// Where the API listens.
const LISTEN: &str = "127.0.0.1:8080";

/// The root policies of a new root (see `policies.cedar`).
const POLICIES: &str = include_str!("../policies.cedar");

fn var(name: &str) -> Result<String, Box<dyn Error>> {
    std::env::var(name).map_err(|_| format!("{name} is not set").into())
}

/// A 32-byte key written as 64 hex digits.
fn hex_key(text: &str) -> Result<[u8; 32], Box<dyn Error>> {
    let digits = text.trim().as_bytes();
    if digits.len() != 64 || !digits.iter().all(u8::is_ascii_hexdigit) {
        return Err("a cursor key is 64 hex digits".into());
    }
    let value = |d: u8| (d as char).to_digit(16).unwrap_or_default() as u8;
    let mut key = [0u8; 32];
    for (byte, pair) in key.iter_mut().zip(digits.chunks(2)) {
        *byte = (value(pair[0]) << 4) | value(pair[1]);
    }
    Ok(key)
}

async fn connect(url: &str) -> Result<Client, Box<dyn Error>> {
    let (client, connection) = tokio_postgres::connect(url, NoTls).await?;
    tokio::spawn(connection);
    Ok(client)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["init", sub] => init(sub).await,
        ["serve"] => serve().await,
        _ => Err("usage: server init <sub> | server serve".into()),
    }
}

/// Migrates, then creates a root whose first admin (`manager`) signs in as
/// `sub` at the issuer.
async fn init(sub: &str) -> Result<(), Box<dyn Error>> {
    let mut admin = connect(&var("BANK_ADMIN_URL")?).await?;
    aprumo_postgres::migrate(&mut admin).await?;

    let executor = Executor::new(bank::DECLARATIONS, bank::catalog())?;
    let mut app = connect(&var("BANK_APP_URL")?).await?;
    let root = RootId::from_raw(aprumo_postgres::new_id()?);
    let first = Principal {
        kind: PrincipalKind::Person,
        id: aprumo_postgres::new_id()?,
    };
    let iss = var("BANK_ISSUER")?;
    executor
        .create_root(
            &mut app,
            root,
            POLICIES,
            first,
            "manager",
            Identity { iss: &iss, sub },
        )
        .await?;
    println!("root {}", uuid_text(root.raw()));
    Ok(())
}

/// Serves every root of the database; sweeps idempotency keys of `BANK_ROOT`
/// (if set) every [`SWEEP_EVERY`].
async fn serve() -> Result<(), Box<dyn Error>> {
    let executor = Executor::new(bank::DECLARATIONS, bank::catalog())?;
    let config = HttpConfig::new(HttpSettings {
        api_audience: var("BANK_AUDIENCE")?,
        issuers: vec![Issuer {
            iss: var("BANK_ISSUER")?,
            keys: IssuerKeys::Https(var("BANK_JWKS")?),
        }],
        root: RootSource::Claim("root".into()),
        step_up_acr: "urn:step-up".into(),
        step_up_window: Duration::from_secs(5 * 60),
        clock_skew: Duration::from_secs(30),
        max_token_lifetime: Duration::from_secs(60 * 60),
        // In production, the egress proxy (design B5).
        egress_proxy: std::env::var("BANK_EGRESS_PROXY").ok(),
        // 64 hex digits each, from the secret store; the previous one only
        // during a rotation.
        cursor_key: CursorKey::new(hex_key(&var("BANK_CURSOR_KEY")?)?),
        previous_cursor_key: match std::env::var("BANK_PREVIOUS_CURSOR_KEY") {
            Ok(text) => Some(CursorKey::new(hex_key(&text)?)),
            Err(_) => None,
        },
    })?;
    let app_config: Config = var("BANK_APP_URL")?.parse()?;
    // The client gets fixed answers; the reasons go to the app's logs.
    let api = Api::new(executor, config, Pool::new(app_config))
        .report_to(|failure| eprintln!("refused: {failure:?}"));
    let api = Arc::new(api);

    if let Some(root) = std::env::var("BANK_ROOT")
        .ok()
        .as_deref()
        .and_then(parse_uuid)
    {
        let mut shredder = connect(&var("BANK_SHREDDER_URL")?).await?;
        tokio::spawn(async move {
            let mut every = tokio::time::interval(SWEEP_EVERY);
            loop {
                every.tick().await;
                if let Err(error) = sweep_idempotency(&mut shredder, RootId::from_raw(root)).await {
                    eprintln!("sweeping idempotency keys: {error}");
                }
            }
        });
    }

    let listener = tokio::net::TcpListener::bind(LISTEN).await?;
    println!("listening on http://{LISTEN}");
    axum::serve(listener, router(api, &bank::DECLARATIONS)).await?;
    Ok(())
}
