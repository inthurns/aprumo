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
//! Use `cargo nextest`: two tests change the server-wide roles and must run
//! alone, which `.config/nextest.toml` arranges.

use aprumo::event::ChainError;
use aprumo::id::RootId;
use tokio_postgres::{Client, Transaction};

pub mod chain;
pub mod executor;
pub mod roles;
pub mod schedule;
pub mod worker;

/// Role that owns every table of the base. Cannot log in.
pub const OWNER_ROLE: &str = "aprumo_owner";
/// Role the application logs in as. Never bypasses row-level security.
pub const APP_ROLE: &str = "aprumo_app";
/// The only role allowed to delete redactable Event values.
pub const SHREDDER_ROLE: &str = "aprumo_shredder";
/// The group of the worker roles (cannot log in): a member of
/// [`APP_ROLE`] by inheritance only (membership `SET FALSE`). Each partition `n` has its login
/// `aprumo_worker_<n>` (see [`worker`]).
pub const WORKER_GROUP: &str = "aprumo_worker";
/// Roles a login must not reach (besides superusers and `BYPASSRLS` or
/// `REPLICATION` roles): each one escapes row-level security. `begin_root`
/// refuses a session whose login is a member of any.
pub const ESCAPING_ROLES: &[&str] = &[
    OWNER_ROLE,
    "pg_read_server_files",
    "pg_write_server_files",
    "pg_execute_server_program",
];
/// The schema of the base tables.
pub const BASE_SCHEMA: &str = "aprumo";
/// Every privilege the migrations grant on [`BASE_SCHEMA`] to a role other
/// than its owner: (role, relation, or `schema` for the schema itself,
/// privilege). `begin_root` refuses a login that reaches any other grant on
/// it (to itself, to a role it can become, to `PUBLIC`, or to its base role
/// after the migrations), on a relation, a sequence, a column or the
/// schema. A migration that grants more changes this list too.
pub const BASE_GRANTS: &[(&str, &str, &str)] = &[
    (APP_ROLE, "aggregate_queries", "INSERT"),
    (APP_ROLE, "aggregate_queries", "SELECT"),
    (APP_ROLE, "aggregate_queries", "UPDATE"),
    (APP_ROLE, "confirmation_counts", "INSERT"),
    (APP_ROLE, "confirmation_counts", "SELECT"),
    (APP_ROLE, "confirmation_counts", "UPDATE"),
    (APP_ROLE, "confirmation_step_ups", "INSERT"),
    (APP_ROLE, "confirmation_step_ups", "SELECT"),
    (APP_ROLE, "confirmation_step_ups", "UPDATE"),
    (APP_ROLE, "confirmation_views", "INSERT"),
    (APP_ROLE, "confirmation_views", "SELECT"),
    (APP_ROLE, "confirmation_views", "UPDATE"),
    (APP_ROLE, "confirmations", "INSERT"),
    (APP_ROLE, "confirmations", "SELECT"),
    (APP_ROLE, "confirmations", "UPDATE"),
    (APP_ROLE, "dimension_changes", "INSERT"),
    (APP_ROLE, "dimension_changes", "SELECT"),
    (APP_ROLE, "erasures", "SELECT"),
    (APP_ROLE, "event_commitments", "INSERT"),
    (APP_ROLE, "event_commitments", "SELECT"),
    (APP_ROLE, "event_values", "INSERT"),
    (APP_ROLE, "event_values", "SELECT"),
    (APP_ROLE, "events", "INSERT"),
    (APP_ROLE, "events", "SELECT"),
    (APP_ROLE, "idempotency", "INSERT"),
    (APP_ROLE, "idempotency", "SELECT"),
    (APP_ROLE, "idempotency", "UPDATE"),
    (APP_ROLE, "identities", "DELETE"),
    (APP_ROLE, "identities", "INSERT"),
    (APP_ROLE, "identities", "SELECT"),
    (APP_ROLE, "links", "DELETE"),
    (APP_ROLE, "links", "INSERT"),
    (APP_ROLE, "links", "SELECT"),
    (APP_ROLE, "links", "UPDATE"),
    (APP_ROLE, "objects", "DELETE"),
    (APP_ROLE, "objects", "INSERT"),
    (APP_ROLE, "objects", "SELECT"),
    (APP_ROLE, "objects", "UPDATE"),
    (APP_ROLE, "outbox", "INSERT"),
    (APP_ROLE, "outbox", "SELECT"),
    (APP_ROLE, "outbox", "UPDATE"),
    (APP_ROLE, "roots", "INSERT"),
    (APP_ROLE, "roots", "SELECT"),
    (APP_ROLE, "schedules", "INSERT"),
    (APP_ROLE, "schedules", "SELECT"),
    (APP_ROLE, "schedules", "UPDATE"),
    (APP_ROLE, "schema", "USAGE"),
    (APP_ROLE, "work_index", "INSERT"),
    (APP_ROLE, "work_index", "SELECT"),
    (APP_ROLE, "work_index", "UPDATE"),
    (SHREDDER_ROLE, "confirmation_counts", "DELETE"),
    (SHREDDER_ROLE, "confirmation_counts", "SELECT"),
    (SHREDDER_ROLE, "confirmations", "DELETE"),
    (SHREDDER_ROLE, "confirmations", "SELECT"),
    (SHREDDER_ROLE, "erasures", "INSERT"),
    (SHREDDER_ROLE, "erasures", "SELECT"),
    (SHREDDER_ROLE, "event_commitments", "SELECT"),
    (SHREDDER_ROLE, "event_values", "DELETE"),
    (SHREDDER_ROLE, "event_values", "SELECT"),
    (SHREDDER_ROLE, "idempotency", "DELETE"),
    (SHREDDER_ROLE, "idempotency", "SELECT"),
    (SHREDDER_ROLE, "outbox", "DELETE"),
    (SHREDDER_ROLE, "outbox", "SELECT"),
    (SHREDDER_ROLE, "schema", "USAGE"),
];
/// The most culprits [`UnsafeReason::PrivilegedLogin`] lists (a superuser
/// login reaches every privilege).
pub const MAX_REPORTED_CULPRITS: i64 = 10;

/// Indexes on tables a 0.2 base already holds, built by [`migrate`] after
/// the migrations commit, `CONCURRENTLY`: `CREATE INDEX` inside the
/// migrations' transaction would read the whole table while holding its
/// writes. (name, statement).
// Refs: I4 of the final review of 0.3.
const CONCURRENT_INDEXES: [(&str, &str); 1] = [(
    "message_to",
    "CREATE INDEX CONCURRENTLY IF NOT EXISTS message_to ON aprumo.links (root, to_id, from_id)
     WHERE type = 'aprumo.MessageTo'",
)];

/// `CHECK`s the migrations add `NOT VALID` to tables a 0.2 base already
/// holds, validated by [`migrate`] after they commit (`VALIDATE
/// CONSTRAINT` reads the table without holding its writes). (table,
/// constraint).
const LATE_CHECKS: [(&str, &str); 3] = [
    ("objects", "objects_attr_meta_check"),
    ("links", "links_provenance_check"),
    ("objects", "objects_version_check"),
];

/// Base migrations, applied in order. Each runs once, in one transaction.
const MIGRATIONS: [(i32, &str); 18] = [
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
    (12, include_str!("../migrations/0012_outbox_workers.sql")),
    (13, include_str!("../migrations/0013_schedules.sql")),
    (14, include_str!("../migrations/0014_schedule_identity.sql")),
    (15, include_str!("../migrations/0015_provenance.sql")),
    (16, include_str!("../migrations/0016_messages.sql")),
    (17, include_str!("../migrations/0017_outbox_dead.sql")),
    (18, include_str!("../migrations/0018_confirmations.sql")),
];

/// Advisory lock key that serializes concurrent migrators on one database.
const MIGRATION_LOCK: i64 = 0x6170_7275_6d6f_0001;

/// Longest a transaction may stay open, and stay idle, in milliseconds. The
/// migration sets the same 5 s on the base roles.
pub const TRANSACTION_LIMIT_MS: i64 = 5_000;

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
#[non_exhaustive]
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
    /// A calendar names a time zone the database does not know (SQLSTATE
    /// 22023 on its zone), met while computing an `after` or a `Tick`.
    #[error("calendar `{calendar}`: the database does not know the time zone `{zone}`")]
    UnknownZone {
        /// The calendar.
        calendar: String,
        /// Its zone, as written.
        zone: String,
    },
    /// The database gave a local date or time in a calendar's zone that
    /// does not read as one (`YYYY-MM-DD`, `YYYY-MM-DD HH:MM`).
    #[error("calendar `{calendar}`: unreadable local time `{local}` in `{zone}` at {micros} µs")]
    LocalTime {
        /// The calendar.
        calendar: String,
        /// Its zone.
        zone: String,
        /// The instant, in µs since 1970.
        micros: i64,
        /// What the database gave.
        local: String,
    },
    /// The operating system could not provide randomness for salts.
    #[error("no randomness available for salts")]
    Randomness,
    /// The client failed without a server error (connection, protocol, types).
    #[error("database client error")]
    Client(#[source] tokio_postgres::Error),
    /// An index [`migrate`] builds after the migrations (`CONCURRENTLY`)
    /// could not be built, twice. The migrations are applied and
    /// recorded; run [`migrate`] again (it drops an invalid index and
    /// builds it anew). Until then the inbox only reads more slowly.
    #[error(
        "the migrations are applied, but the index aprumo.{name} could not be built; run migrate() again"
    )]
    IndexNotBuilt {
        /// The index, in schema `aprumo`.
        name: &'static str,
        /// Why the last build failed (none: it ended without an error but
        /// left the index invalid).
        #[source]
        source: Option<Box<Error>>,
    },
    /// A `CHECK` the migrations added `NOT VALID` could not be validated
    /// after them. The migrations are applied and recorded, and the
    /// `CHECK` already holds for every new write; run [`migrate`] again.
    #[error(
        "the migrations are applied, but the check {name} could not be validated; run migrate() again"
    )]
    CheckNotValidated {
        /// The constraint.
        name: &'static str,
        /// Why.
        #[source]
        source: Box<Error>,
    },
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
///
/// The migrations run in one transaction. After it commits, the indexes on
/// tables of an older base are built `CONCURRENTLY` and the `CHECK`s added
/// to them `NOT VALID` are validated, neither holding the tables' writes
/// (it waits for the transactions already open on them). A build cut short
/// leaves an invalid index, which the next call drops and builds again;
/// while another call is building it, this one returns without waiting
/// (the inbox reads without the index until it is done). Both steps wait,
/// with no limit, for the transactions already open on those tables to
/// end (close the long ones), and hold a snapshot while they read them.
/// If one fails, the migrations stay applied and recorded:
/// [`Error::IndexNotBuilt`] or [`Error::CheckNotValidated`] names what,
/// and running `migrate` again is the fix.
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    migrate_in_one_transaction(client).await?;
    build_concurrent_indexes(client).await?;
    validate_late_checks(client).await
}

async fn migrate_in_one_transaction(client: &mut Client) -> Result<(), Error> {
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

/// Builds [`CONCURRENT_INDEXES`] outside any transaction (see [`migrate`]).
/// Every failure, its reads of the catalog included, names the index and
/// says the migrations are applied ([`Error::IndexNotBuilt`]).
async fn build_concurrent_indexes(client: &Client) -> Result<(), Error> {
    for (name, create) in CONCURRENT_INDEXES {
        let not_built = |source: Option<Error>| Error::IndexNotBuilt {
            name,
            source: source.map(Box::new),
        };
        let named = |error: Error| not_built(Some(error));
        if index_valid(client, name).await.map_err(named)? {
            continue;
        }
        // Two calls at once: one builds, the other skips the name (or
        // fails on it); the state is read again either way, and the
        // failure is kept, to name it if the second build fails too.
        let first = client.batch_execute(create).await.err().map(Error::from);
        if index_valid(client, name).await.map_err(named)?
            || index_being_built(client, name).await.map_err(named)?
        {
            continue;
        }
        // A build cut short left the index invalid: drop it, build again.
        let again = async {
            client
                .batch_execute(&format!("DROP INDEX CONCURRENTLY IF EXISTS aprumo.{name}"))
                .await?;
            client.batch_execute(create).await
        };
        if let Err(error) = again.await {
            return Err(not_built(Some(error.into())));
        }
        if !index_valid(client, name).await.map_err(named)? {
            return Err(not_built(first));
        }
    }
    Ok(())
}

async fn index_valid(client: &Client, name: &str) -> Result<bool, Error> {
    let row = client
        .query_one(
            "SELECT coalesce(bool_and(i.indisvalid), false) FROM pg_catalog.pg_index i
             WHERE i.indexrelid = pg_catalog.to_regclass('aprumo.' || $1)",
            &[&name],
        )
        .await?;
    Ok(row.try_get(0)?)
}

async fn index_being_built(client: &Client, name: &str) -> Result<bool, Error> {
    let row = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_stat_progress_create_index p
                            WHERE p.pid <> pg_catalog.pg_backend_pid()
                              AND p.datid = (SELECT d.oid FROM pg_catalog.pg_database d
                                             WHERE d.datname = pg_catalog.current_database())
                              AND p.index_relid = pg_catalog.to_regclass('aprumo.' || $1))",
            &[&name],
        )
        .await?;
    Ok(row.try_get(0)?)
}

/// Validates [`LATE_CHECKS`] still not validated (see [`migrate`]). Every
/// failure, its read of the catalog included, names the constraint
/// ([`Error::CheckNotValidated`]).
async fn validate_late_checks(client: &Client) -> Result<(), Error> {
    for (table, constraint) in LATE_CHECKS {
        let named = |error: tokio_postgres::Error| Error::CheckNotValidated {
            name: constraint,
            source: Box::new(error.into()),
        };
        let row = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c
                                WHERE c.conrelid = pg_catalog.to_regclass('aprumo.' || $1)
                                  AND c.conname = $2 AND NOT c.convalidated)",
                &[&table, &constraint],
            )
            .await
            .map_err(named)?;
        if !row.try_get::<_, bool>(0).map_err(named)? {
            continue;
        }
        let validated = client
            .batch_execute(&format!(
                "ALTER TABLE aprumo.{table} VALIDATE CONSTRAINT {constraint}"
            ))
            .await;
        if let Err(error) = validated {
            return Err(Error::CheckNotValidated {
                name: constraint,
                source: Box::new(error.into()),
            });
        }
    }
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
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UnsafeReason {
    /// The current role is a superuser or has `BYPASSRLS`: row-level
    /// security does not apply to it, even with `FORCE`.
    #[error("the current role is a superuser or has BYPASSRLS")]
    BypassesRls,
    /// The login (the authenticated user, whatever role or session user it
    /// switched to) can get around row-level security. `via` names how, up
    /// to [`MAX_REPORTED_CULPRITS`] items:
    /// - `role <name>`: a role it reaches, directly or inherited, that is a
    ///   superuser, has `BYPASSRLS` or `REPLICATION`, or is one of
    ///   [`ESCAPING_ROLES`];
    /// - `<PRIVILEGE> on <relation>` (a sequence too), `<PRIVILEGE> on
    ///   column <relation>.<column>`, `<PRIVILEGE> on schema aprumo`: a
    ///   grant on [`BASE_SCHEMA`] it can use (its own, a role's it can
    ///   become even without inheriting, `PUBLIC`'s) that is not in
    ///   [`BASE_GRANTS`] (`TRUNCATE` skips RLS, `TRIGGER` runs code in other
    ///   roots' writes, `REFERENCES` tells whether an id exists in another
    ///   root);
    /// - `member of aprumo_app and aprumo_shredder`, or `not a member of
    ///   aprumo_app or aprumo_shredder`;
    /// - for a member of [`WORKER_GROUP`], whose partition is read from
    ///   the current role: `can switch to <role>` (`aprumo_app`, the group,
    ///   another `aprumo_worker_<n>`), or `current role <role> is not the
    ///   login`;
    /// - `and <n> more`, past [`MAX_REPORTED_CULPRITS`].
    ///
    /// Log in as `aprumo_app` (or `aprumo_shredder`), or as a role that is a
    /// member of it and reaches nothing above; migrate with another login.
    #[error("the login {login} can get around row-level security: {}", via.join("; "))]
    PrivilegedLogin {
        /// The authenticated user.
        login: String,
        /// How (see above).
        via: Vec<String>,
    },
    /// The server reports no authenticated user for this backend: the
    /// login cannot be checked, so the session is refused.
    #[error("the server reports no login for this session")]
    UnknownLogin,
    /// Triggers and foreign keys are off (`session_replication_role` is not
    /// `origin`).
    #[error("session_replication_role turns triggers off")]
    TriggersOff,
    /// `transaction_timeout` or `idle_in_transaction_session_timeout` is
    /// off or above `limit_ms`.
    #[error(
        "transaction_timeout or idle_in_transaction_session_timeout is off or above {limit_ms} ms"
    )]
    NoTimeLimits {
        /// The most either may be.
        limit_ms: i64,
    },
}

/// Opens a transaction bound to one root.
///
/// Sets `app.root` for this transaction only and checks, before returning,
/// that the server sees it and that the session does not weaken isolation
/// (see [`UnsafeReason`]): the current role bypasses RLS; the login can get
/// around it (a role or a table privilege beyond its base role); triggers
/// are off; or the time limits are missing. Row-level security then limits
/// every query to the root. Writes are checked too: a transaction writes to
/// one root only, and a deferred constraint trigger refuses the commit if a
/// written row no longer matches `app.root`.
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
    let grant_roles: Vec<&str> = BASE_GRANTS.iter().map(|g| g.0).collect();
    let grant_objects: Vec<&str> = BASE_GRANTS.iter().map(|g| g.1).collect();
    let grant_privileges: Vec<&str> = BASE_GRANTS.iter().map(|g| g.2).collect();
    // Every catalog name is qualified: a temporary view named like one
    // would otherwise shadow it.
    // - Superusers and BYPASSRLS roles ignore row-level security even with
    //   FORCE: a session running as one is refused outright.
    // - The login is the authenticated user (`usesysid` of this backend,
    //   which no later statement changes): every role a session can switch
    //   to, and every session user it can take, is reached through it (only
    //   a superuser changes the session user, and `pg_has_role` counts a
    //   superuser as a member of everything). It must reach no role that
    //   escapes RLS, belong to exactly one base role, and reach no grant on
    //   the base beyond BASE_GRANTS. Grants are read from the ACLs, not
    //   through has_table_privilege, which counts only inherited
    //   privileges, whole-table ones, and whatever the base role holds now.
    // - A worker's partition is read from current_user: a worker login
    //   that can switch (with SET) to another base role (the app, the
    //   group, another partition), or runs as a role other than itself, is
    //   refused.
    let row = tx
        .query_one(
            "WITH acl AS (
                 -- Grants on the base, the owner's own left out: on
                 -- relations and sequences, on columns, on the schema.
                 -- `object` is how BASE_GRANTS names it (NULL for columns:
                 -- the migrations grant none, so none matches).
                 SELECT a.grantee, a.privilege_type AS privilege, c.relname::text AS object,
                        n.nspname || '.' || c.relname AS what
                 FROM pg_catalog.pg_class c
                      JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace,
                      pg_catalog.aclexplode(c.relacl) a
                 WHERE n.nspname = $3 AND a.grantee <> c.relowner
                 UNION ALL
                 SELECT a.grantee, a.privilege_type, NULL,
                        'column ' || n.nspname || '.' || c.relname || '.' || t.attname
                 FROM pg_catalog.pg_attribute t
                      JOIN pg_catalog.pg_class c ON c.oid = t.attrelid
                      JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace,
                      pg_catalog.aclexplode(t.attacl) a
                 WHERE n.nspname = $3 AND a.grantee <> c.relowner
                 UNION ALL
                 SELECT a.grantee, a.privilege_type, 'schema', 'schema ' || n.nspname
                 FROM pg_catalog.pg_namespace n, pg_catalog.aclexplode(n.nspacl) a
                 WHERE n.nspname = $3 AND a.grantee <> n.nspowner
             ), me AS (
                 SELECT a.usesysid AS login
                 FROM pg_catalog.pg_stat_get_activity(pg_catalog.pg_backend_pid()) a
                 WHERE a.usesysid IS NOT NULL
             ), culprits AS (
                 SELECT 0 AS rank, 'role ' || r.rolname AS culprit
                 FROM me, pg_catalog.pg_roles r
                 WHERE (r.rolsuper OR r.rolbypassrls OR r.rolreplication OR r.rolname = ANY($2::text[]))
                   AND pg_catalog.pg_has_role(me.login, r.oid, 'MEMBER')
                 UNION ALL
                 SELECT 1, 'member of ' || $4 || ' and ' || $5
                 FROM me
                 WHERE pg_catalog.pg_has_role(me.login, $4, 'MEMBER')
                   AND pg_catalog.pg_has_role(me.login, $5, 'MEMBER')
                 UNION ALL
                 SELECT 2, acl.privilege || ' on ' || acl.what
                 FROM me, acl
                 WHERE CASE WHEN acl.grantee = 0 THEN true
                            ELSE pg_catalog.pg_has_role(me.login, acl.grantee, 'MEMBER') END
                   AND NOT EXISTS (
                       SELECT 1
                       FROM unnest($6::text[], $7::text[], $8::text[]) AS g(role, object, privilege)
                       WHERE g.object = acl.object
                         AND g.privilege = acl.privilege
                         AND acl.grantee = (SELECT r.oid FROM pg_catalog.pg_roles r WHERE r.rolname = g.role))
                 UNION ALL
                 SELECT 3, 'not a member of ' || $4 || ' or ' || $5
                 FROM me
                 WHERE NOT pg_catalog.pg_has_role(me.login, $4, 'MEMBER')
                   AND NOT pg_catalog.pg_has_role(me.login, $5, 'MEMBER')
                 UNION ALL
                 -- A worker's partition comes from current_user: its login
                 -- switches to no other base role (iso 2).
                 SELECT 4, 'can switch to ' || r.rolname
                 FROM me, pg_catalog.pg_roles r
                 WHERE pg_catalog.pg_has_role(me.login, $10, 'MEMBER')
                   AND r.oid <> me.login
                   AND (r.rolname IN ($4, $10) OR r.rolname ~ ('^' || $10 || '_[0-9]{1,4}$'))
                   AND pg_catalog.pg_has_role(me.login, r.oid, 'SET')
                 UNION ALL
                 SELECT 4, 'current role ' || current_user || ' is not the login'
                 FROM me
                 WHERE pg_catalog.pg_has_role(me.login, $10, 'MEMBER')
                   AND NOT EXISTS (
                       SELECT 1 FROM pg_catalog.pg_roles r
                       WHERE r.rolname = current_user AND r.oid = me.login)
             )
             SELECT pg_catalog.current_setting('app.root', true),
                    pg_catalog.current_setting('session_replication_role') = 'origin',
                    (SELECT bool_and(s.setting::bigint BETWEEN 1 AND $1)
                     FROM pg_catalog.pg_settings s
                     WHERE s.name IN ('transaction_timeout', 'idle_in_transaction_session_timeout')),
                    (SELECT r.rolsuper OR r.rolbypassrls FROM pg_catalog.pg_roles r
                     WHERE r.rolname = current_user),
                    (SELECT r.rolname::text FROM me JOIN pg_catalog.pg_roles r ON r.oid = me.login),
                    ARRAY(SELECT culprit FROM culprits ORDER BY rank, culprit LIMIT $9),
                    (SELECT count(*) FROM culprits)",
            &[
                &TRANSACTION_LIMIT_MS,
                &ESCAPING_ROLES,
                &BASE_SCHEMA,
                &APP_ROLE,
                &SHREDDER_ROLE,
                &grant_roles,
                &grant_objects,
                &grant_privileges,
                &MAX_REPORTED_CULPRITS,
                &WORKER_GROUP,
            ],
        )
        .await?;
    let found: Option<String> = row.try_get(0)?;
    let triggers_on: bool = row.try_get(1)?;
    let limited: bool = row.try_get(2)?;
    let bypasses_rls: bool = row.try_get(3)?;
    let login: Option<String> = row.try_get(4)?;
    let mut via: Vec<String> = row.try_get(5)?;
    let culprits: i64 = row.try_get(6)?;
    let shown = i64::try_from(via.len()).unwrap_or(i64::MAX);
    if culprits > shown {
        via.push(format!("and {} more", culprits - shown));
    }
    if found.as_deref() != Some(expected.as_str()) {
        return Err(Error::RootNotApplied);
    }
    let unsafe_reason = match login {
        _ if bypasses_rls => Some(UnsafeReason::BypassesRls),
        None => Some(UnsafeReason::UnknownLogin),
        Some(login) if !via.is_empty() => Some(UnsafeReason::PrivilegedLogin { login, via }),
        Some(_) if !triggers_on => Some(UnsafeReason::TriggersOff),
        Some(_) if !limited => Some(UnsafeReason::NoTimeLimits {
            limit_ms: TRANSACTION_LIMIT_MS,
        }),
        Some(_) => None,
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
