//! Postgres storage for aprumo.
//!
//! Owns the base schema (`aprumo.*`), its migrations and the per-root
//! transaction. Isolation between roots is enforced by Postgres itself:
//! every root table forces row-level security keyed on the transaction-local
//! setting `app.root`, foreign keys are composite `(root, id)`, and Events are
//! append-only. [`chain`] stores the Event chain. See the crate README for
//! the roles and the required server log settings.
//!
//! Tests in this crate run against a real Postgres 17 server, never a mock.
//! Point them at one with `APRUMO_TEST_DATABASE_URL`, for example:
//!
//! ```text
//! docker run -d --rm -p 5432:5432 -e POSTGRES_PASSWORD=postgres postgres:17
//! export APRUMO_TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres
//! cargo nextest run -p aprumo-postgres
//! ```
//!
//! Use `cargo nextest`: one test changes the server-wide roles and must run
//! alone, which `.config/nextest.toml` arranges.

use aprumo::event::ChainError;
use aprumo::id::RootId;
use tokio_postgres::{Client, Transaction};

pub mod chain;
pub mod executor;
pub mod roles;

/// Role that owns every table of the base. Cannot log in.
pub const OWNER_ROLE: &str = "aprumo_owner";
/// Role the application logs in as. Never bypasses row-level security.
pub const APP_ROLE: &str = "aprumo_app";
/// The only role allowed to delete redactable Event values.
pub const SHREDDER_ROLE: &str = "aprumo_shredder";
/// Roles a login must not reach (besides superusers and `BYPASSRLS` or
/// `REPLICATION` roles): each one escapes row-level security. `begin_root`
/// refuses a session whose login is a member of any.
pub const ESCAPING_ROLES: [&str; 4] = [
    OWNER_ROLE,
    "pg_read_server_files",
    "pg_write_server_files",
    "pg_execute_server_program",
];

/// Base migrations, applied in order. Each runs once, in one transaction.
const MIGRATIONS: [(i32, &str); 11] = [
    (1, include_str!("../migrations/0001_root_isolation.sql")),
    (2, include_str!("../migrations/0002_event_chain.sql")),
    (3, include_str!("../migrations/0003_event_cause.sql")),
    (4, include_str!("../migrations/0004_root_policies.sql")),
    (5, include_str!("../migrations/0005_link_unique.sql")),
    (6, include_str!("../migrations/0006_parent_immutable.sql")),
    (
        7,
        include_str!("../migrations/0007_identities_idempotency.sql"),
    ),
    (8, include_str!("../migrations/0008_root_lock_id.sql")),
    (9, include_str!("../migrations/0009_object_path.sql")),
    (10, include_str!("../migrations/0010_owner_slot.sql")),
    (11, include_str!("../migrations/0011_aggregate.sql")),
];

/// Advisory lock key that serializes concurrent migrators on one database.
const MIGRATION_LOCK: i64 = 0x6170_7275_6d6f_0001;

/// Longest a transaction may stay open, and stay idle, in milliseconds. The
/// migration sets the same 5 s on the base roles.
const TRANSACTION_LIMIT_MS: i64 = 5_000;

/// SQLSTATE raised when `app.root` changed during a transaction.
const ROOT_CHANGED: &str = "AP001";
/// SQLSTATE raised on any change to an append-only table.
const APPEND_ONLY: &str = "AP002";
/// SQLSTATE raised when a value is erased before its erasure entry exists.
const ERASURE_NOT_LISTED: &str = "AP003";
/// SQLSTATE raised when a value is stored for a field already erased.
const VALUE_ERASED: &str = "AP004";

/// Errors from the storage layer.
///
/// Database errors keep only the SQLSTATE and schema names. Postgres puts row
/// values in the message and detail fields (for example the duplicated key of
/// a unique violation), so those are never kept, logged or shown (design B1).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// `app.root` was changed before commit; the transaction was rolled back.
    #[error("app.root changed during the transaction")]
    RootChanged,
    /// The transaction did not see the root it was opened for.
    #[error("the transaction is not bound to the expected root")]
    RootNotApplied,
    /// The session cannot be isolated; `reason` says why.
    #[error("the session weakens isolation ({reason}); refusing to open a root transaction")]
    UnsafeSession {
        /// What makes the session unsafe.
        reason: UnsafeReason,
    },
    /// An append-only table refused an update, delete or truncate.
    #[error("append-only table refused the change (table {table:?})")]
    AppendOnly {
        /// Table that refused the change.
        table: Option<String>,
    },
    /// Any other error reported by the server.
    #[error("database error {code} (table {table:?}, constraint {constraint:?})")]
    Database {
        /// SQLSTATE code.
        code: String,
        /// Table involved, when the server names one.
        table: Option<String>,
        /// Constraint involved, when the server names one.
        constraint: Option<String>,
    },
    /// A value was erased without an entry on the signed erasure list.
    #[error("value erased without an erasure entry")]
    ErasureNotListed,
    /// A value was stored for a field already on the erasure list.
    #[error("the field was erased; its value cannot be stored again")]
    ValueErased,
    /// Appending requires READ COMMITTED: under a stricter level the chain
    /// head would be read from a snapshot older than the chain lock.
    #[error("appending to the event chain requires READ COMMITTED")]
    UnsupportedIsolation,
    /// The Event chain does not verify: the alarm. Names the Event and field.
    #[error("event chain broken: {0}")]
    Chain(#[from] ChainError),
    /// A principal id already stands for a principal of another kind in
    /// this root.
    #[error("principal kind mismatch")]
    PrincipalKind,
    /// The role is not one of the catalog's roles.
    #[error("no such role")]
    NoSuchRole,
    /// There is no such Event field to erase.
    #[error("no such event field")]
    NoSuchField,
    /// Stored data cannot be read back as an Event (wrong type or length).
    #[error("stored event data is malformed (event {seq})")]
    Malformed {
        /// Sequence of the Event.
        seq: i64,
    },
    /// The operating system could not provide randomness for salts.
    #[error("no randomness available for salts")]
    Randomness,
    /// The client failed without a server error (connection, protocol, types).
    #[error("database client error")]
    Client(#[source] tokio_postgres::Error),
}

impl From<tokio_postgres::Error> for Error {
    fn from(error: tokio_postgres::Error) -> Self {
        let Some(db) = error.as_db_error() else {
            return Self::Client(error);
        };
        let table = db.table().map(str::to_owned);
        match db.code().code() {
            ROOT_CHANGED => Self::RootChanged,
            APPEND_ONLY => Self::AppendOnly { table },
            ERASURE_NOT_LISTED => Self::ErasureNotListed,
            VALUE_ERASED => Self::ValueErased,
            code => Self::Database {
                code: code.to_owned(),
                table,
                constraint: db.constraint().map(str::to_owned),
            },
        }
    }
}

/// Applies the pending base migrations.
///
/// Must run as a superuser: the first migration creates the base roles and
/// resets their attributes, settings and memberships. Repeated and concurrent
/// calls on one database are safe (applied migrations are skipped). The roles
/// are shared by the whole server, so never migrate two databases of the same
/// server at the same time.
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&MIGRATION_LOCK])
        .await?;
    tx.batch_execute(
        "CREATE SCHEMA IF NOT EXISTS aprumo;
         CREATE TABLE IF NOT EXISTS aprumo.migrations (version integer PRIMARY KEY);",
    )
    .await?;
    for (version, sql) in MIGRATIONS {
        let applied = tx
            .query_opt(
                "SELECT 1 FROM aprumo.migrations WHERE version = $1",
                &[&version],
            )
            .await?;
        if applied.is_some() {
            continue;
        }
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO aprumo.migrations (version) VALUES ($1)",
            &[&version],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// [`begin_root`], then read-only to the end of the transaction
/// (`transaction_read_only = on`): any write in it fails (SQLSTATE 25006).
/// Reads (`Executor::read`) open their transaction here, so a bug in the
/// read path cannot write.
pub async fn begin_root_read_only(
    client: &mut Client,
    root: RootId,
) -> Result<Transaction<'_>, Error> {
    // One snapshot for the whole read (REPEATABLE READ): the grants, the
    // rows and the Links read ahead are all as of the same moment, never a
    // mix that never existed.
    let tx = client
        .build_transaction()
        .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .await?;
    bind_root(tx, root).await
}

/// Why [`Error::UnsafeSession`] refused a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnsafeReason {
    /// The current role is a superuser or has `BYPASSRLS`: row-level
    /// security does not apply to it, even with `FORCE`.
    #[error("the current role is a superuser or has BYPASSRLS")]
    BypassesRls,
    /// The login (the authenticated user, whatever role or session user it
    /// switched to) can
    /// become, directly or inherited, a role that escapes row-level
    /// security: a superuser, a `BYPASSRLS` or `REPLICATION` role, or one of
    /// [`ESCAPING_ROLES`] (the tables' owner, and the roles that read or
    /// write the server's files or run programs). Migrate with one login
    /// and run the app with another, a member of `aprumo_app` only.
    #[error("the login can become a role that escapes row-level security")]
    PrivilegedLogin,
    /// Triggers and foreign keys are off (`session_replication_role` is not
    /// `origin`).
    #[error("session_replication_role turns triggers off")]
    TriggersOff,
    /// `transaction_timeout` or `idle_in_transaction_session_timeout` is
    /// off or above 5 s.
    #[error("transaction_timeout or idle_in_transaction_session_timeout is off or above 5 s")]
    NoTimeLimits,
}

/// Opens a transaction bound to one root.
///
/// Sets `app.root` for this transaction only and checks, before returning,
/// that the server sees it and that the session does not weaken isolation
/// (see [`UnsafeReason`]: the current role bypasses RLS; the login can
/// become a role that escapes it; triggers are off; or the 5 s limits are
/// missing). Row-level security
/// then limits every query to the root. Writes are checked too: a transaction writes to one root only, and a
/// deferred constraint trigger refuses the commit if a written row no longer
/// matches `app.root`.
pub async fn begin_root(client: &mut Client, root: RootId) -> Result<Transaction<'_>, Error> {
    let tx = client.transaction().await?;
    bind_root(tx, root).await
}

/// Binds an open transaction to one root and checks the session (see
/// [`begin_root`]).
async fn bind_root(tx: Transaction<'_>, root: RootId) -> Result<Transaction<'_>, Error> {
    let expected = uuid_text(root.raw());
    tx.execute("SELECT set_config('app.root', $1, true)", &[&expected])
        .await?;
    // Settings can come from many places (role, database, server, startup
    // options, an earlier SET), so the effective values are checked here.
    // Superusers and BYPASSRLS roles ignore row-level security even with
    // FORCE, so a session running as one is refused outright. So is a
    // login that can become a role escaping RLS (superuser, BYPASSRLS,
    // REPLICATION, or one of ESCAPING_ROLES), directly or inherited. The
    // login is the authenticated user (`usesysid` of this backend, which no
    // later statement changes): every role a session can switch to, and
    // every session user it can take, is reached through it (only a
    // superuser changes the session user, and `pg_has_role` counts a
    // superuser as a member of everything). No row for this backend counts
    // as privileged (refused, never assumed safe).
    let row = tx
        .query_one(
            "SELECT current_setting('app.root', true),
                    current_setting('session_replication_role') = 'origin',
                    (SELECT bool_and(setting::bigint BETWEEN 1 AND $1)
                     FROM pg_settings
                     WHERE name IN ('transaction_timeout', 'idle_in_transaction_session_timeout')),
                    (SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname = current_user),
                    NOT EXISTS (SELECT 1 FROM pg_stat_activity WHERE pid = pg_backend_pid())
                    OR EXISTS (
                        SELECT 1
                        FROM pg_roles r,
                             (SELECT usesysid FROM pg_stat_activity WHERE pid = pg_backend_pid()) login
                        WHERE (r.rolsuper OR r.rolbypassrls OR r.rolreplication
                               OR r.rolname = ANY($2::text[]))
                          AND pg_has_role(login.usesysid, r.oid, 'MEMBER'))",
            &[&TRANSACTION_LIMIT_MS, &ESCAPING_ROLES.as_slice()],
        )
        .await?;
    let found: Option<String> = row.try_get(0)?;
    let triggers_on: bool = row.try_get(1)?;
    let limited: bool = row.try_get(2)?;
    let bypasses_rls: bool = row.try_get(3)?;
    let privileged_login: bool = row.try_get(4)?;
    if found.as_deref() != Some(expected.as_str()) {
        return Err(Error::RootNotApplied);
    }
    let unsafe_reason = if bypasses_rls {
        Some(UnsafeReason::BypassesRls)
    } else if privileged_login {
        Some(UnsafeReason::PrivilegedLogin)
    } else if !triggers_on {
        Some(UnsafeReason::TriggersOff)
    } else if !limited {
        Some(UnsafeReason::NoTimeLimits)
    } else {
        None
    };
    if let Some(reason) = unsafe_reason {
        return Err(Error::UnsafeSession { reason });
    }
    Ok(tx)
}

/// Text form of a uuid (roots in `app.root`, ids in queries): lowercase and
/// hyphenated, as Postgres prints it.
fn uuid_text(raw: u128) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        raw >> 96,
        (raw >> 80) & 0xffff,
        (raw >> 64) & 0xffff,
        (raw >> 48) & 0xffff,
        raw & 0xffff_ffff_ffff
    )
}

/// A new UUIDv7: 48 bits of Unix milliseconds, then random bits (with the
/// version and variant set). Ids are generated by the server, never taken
/// from a request.
pub fn new_id() -> Result<u128, Error> {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::Randomness)?
        .as_millis();
    let mut random = [0u8; 10];
    getrandom::fill(&mut random).map_err(|_| Error::Randomness)?;
    let mut tail = 0u128;
    for byte in random {
        tail = (tail << 8) | u128::from(byte);
    }
    let id = ((millis & 0xffff_ffff_ffff) << 80) | (tail & ((1u128 << 80) - 1));
    // version 7 (bits 76..80), variant 0b10 (bits 62..64)
    let id = (id & !(0xf << 76)) | (0x7 << 76);
    Ok((id & !(0x3 << 62)) | (0x2 << 62))
}

/// Parses the text form of a uuid back to its raw value.
fn parse_uuid(text: &str) -> Option<u128> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_text_is_canonical_and_round_trips() {
        let raw = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
        assert_eq!(uuid_text(raw), "01234567-89ab-cdef-0011-223344556677");
        assert_eq!(parse_uuid(&uuid_text(raw)), Some(raw));
        assert_eq!(parse_uuid("not-a-uuid"), None);
        assert_eq!(uuid_text(0xa), "00000000-0000-0000-0000-00000000000a");
    }
}
