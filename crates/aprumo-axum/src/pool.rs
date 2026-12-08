//! A small pool of Postgres connections for the routes, as the app role.

use std::sync::Mutex;

use tokio_postgres::{Client, Config, NoTls};

/// Most idle connections kept.
pub const MAX_IDLE: usize = 16;

/// Connections as `config` says (the app role, never a superuser: the
/// executor refuses those).
pub struct Pool {
    config: Config,
    idle: Mutex<Vec<Client>>,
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
        }
    }

    /// An idle connection, or a new one. Give it back with [`Pool::put`].
    pub async fn get(&self) -> Result<Client, ConnectError> {
        let idle = self.idle.lock().ok().and_then(|mut idle| idle.pop());
        if let Some(client) = idle.filter(|c| !c.is_closed()) {
            return Ok(client);
        }
        let (client, connection) = self.config.connect(NoTls).await.map_err(|_| ConnectError)?;
        tokio::spawn(connection);
        Ok(client)
    }

    /// Gives a connection back (kept if open and there is room).
    pub fn put(&self, client: Client) {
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
