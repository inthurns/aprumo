//! A small pool of Postgres connections for the routes, as the app role.
//!
//! Connections are plain (`NoTls`): the database is reached on a private
//! network or a local socket; TLS to the database is the app's to add.

use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use tokio_postgres::{Client, Config, NoTls};

/// Most idle connections kept.
pub const MAX_IDLE: usize = 16;

/// Most connections open at once: requests beyond it wait for one.
pub const MAX_CONNECTIONS: usize = 32;

/// Connections as `config` says: log in as `aprumo_app` (or a role that is a
/// member of it, and of no role or grant that gets around row-level
/// security). The executor refuses any other login, see
/// `aprumo_postgres::UnsafeReason`.
pub struct Pool {
    config: Config,
    idle: Mutex<Vec<Client>>,
    open: Arc<Semaphore>,
}

/// A connection taken from the pool, counted against [`MAX_CONNECTIONS`]
/// until given back with [`Pool::put`] (or dropped).
pub struct Leased {
    /// The connection.
    pub client: Client,
    _permit: OwnedSemaphorePermit,
}

/// The connection failed.
#[derive(Debug, thiserror::Error)]
#[error("could not connect to the database")]
pub struct ConnectError;

impl Pool {
    /// A pool connecting with `config`.
    pub fn new(config: Config) -> Self {
        Self {
            config,
            idle: Mutex::new(Vec::new()),
            open: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
        }
    }

    /// An idle connection, or a new one, within [`MAX_CONNECTIONS`]. Give
    /// it back with [`Pool::put`].
    pub async fn get(&self) -> Result<Leased, ConnectError> {
        let permit = self
            .open
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ConnectError)?;
        let idle = self.idle.lock().ok().and_then(|mut idle| idle.pop());
        if let Some(client) = idle.filter(|c| !c.is_closed()) {
            return Ok(Leased {
                client,
                _permit: permit,
            });
        }
        let (client, connection) = self.config.connect(NoTls).await.map_err(|_| ConnectError)?;
        tokio::spawn(connection);
        Ok(Leased {
            client,
            _permit: permit,
        })
    }

    /// Gives a connection back (kept if open and there is room).
    pub fn put(&self, leased: Leased) {
        let client = leased.client;
        if client.is_closed() {
            return;
        }
        if let Ok(mut idle) = self.idle.lock()
            && idle.len() < MAX_IDLE
        {
            idle.push(client);
        }
    }
}
