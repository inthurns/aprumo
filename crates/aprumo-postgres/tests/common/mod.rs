//! Shared harness for the database tests: one fresh database per test, built
//! by the real migration, on the server named by `APRUMO_TEST_DATABASE_URL`.

#![allow(dead_code)]

use std::env;
use std::error::Error;
use std::future::Future;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use std::collections::{BTreeMap, BTreeSet};

use aprumo::event::{Draft, DraftField, Origin, SigningKey};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use tokio_postgres::{Client, Config, NoTls};

pub type TestResult = Result<(), Box<dyn Error>>;

const URL_VAR: &str = "APRUMO_TEST_DATABASE_URL";
/// Password given to the base roles in tests only. Production sets its own
/// credentials out of band.
const TEST_PASSWORD: &str = "aprumo_test";
/// Serializes migrations across test processes: roles are cluster-wide and
/// concurrent `ALTER ROLE` on the same role fails.
const HARNESS_LOCK: i64 = 0x6170_7275_6d6f_7400;

/// Runs an async test body on a single-threaded runtime.
pub fn run<F>(body: F) -> TestResult
where
    F: Future<Output = TestResult>,
{
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(body)
}

/// Login roles the tests connect as.
#[derive(Clone, Copy)]
pub enum Role {
    /// The server superuser from `APRUMO_TEST_DATABASE_URL`.
    Admin,
    App,
    Shredder,
    /// `aprumo_worker_<n>`: the worker of partition `n`.
    Worker(u32),
}

pub struct TestDb {
    pub name: String,
    admin: Config,
}

impl TestDb {
    /// Creates an empty database and applies the base migration to it.
    pub async fn fresh() -> Result<Self, Box<dyn Error>> {
        Self::fresh_after("").await
    }

    /// Like [`TestDb::fresh`], but first runs `setup` as superuser on the
    /// new database, before the migration (to plant a dirty cluster state).
    pub async fn fresh_after(setup: &str) -> Result<Self, Box<dyn Error>> {
        let url =
            env::var(URL_VAR).map_err(|_| format!("{URL_VAR} is not set; see the crate docs"))?;
        let admin = Config::from_str(&url)?;
        let name = unique_name()?;

        let lock_client = connect(&admin).await?;
        lock_client
            .execute("SELECT pg_advisory_lock($1)", &[&HARNESS_LOCK])
            .await?;
        lock_client
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .await?;

        let db = Self { name, admin };
        let mut client = db.connect_as(Role::Admin).await?;
        client.batch_execute(setup).await?;
        aprumo_postgres::migrate(&mut client).await?;
        client
            .batch_execute(&format!(
                "ALTER ROLE aprumo_app PASSWORD '{TEST_PASSWORD}';
                 ALTER ROLE aprumo_shredder PASSWORD '{TEST_PASSWORD}';
                 ALTER ROLE aprumo_worker_0 PASSWORD '{TEST_PASSWORD}';
                 ALTER ROLE aprumo_worker_1 PASSWORD '{TEST_PASSWORD}';
                 ALTER ROLE aprumo_worker_2 PASSWORD '{TEST_PASSWORD}';
                 ALTER ROLE aprumo_worker_3 PASSWORD '{TEST_PASSWORD}';"
            ))
            .await?;
        lock_client
            .execute("SELECT pg_advisory_unlock($1)", &[&HARNESS_LOCK])
            .await?;
        Ok(db)
    }

    /// The connection settings of the app role on this database.
    pub fn app_config(&self) -> Config {
        let mut config = self.admin.clone();
        config
            .dbname(&self.name)
            .user("aprumo_app")
            .password(TEST_PASSWORD);
        config
    }

    pub async fn connect_as(&self, role: Role) -> Result<Client, Box<dyn Error>> {
        self.connect_with_options(role, "").await
    }

    /// Connects passing startup `options` (as in `-c name=value`).
    pub async fn connect_with_options(
        &self,
        role: Role,
        options: &str,
    ) -> Result<Client, Box<dyn Error>> {
        let mut config = self.admin.clone();
        config.dbname(&self.name).options(options);
        match role {
            Role::Admin => {}
            Role::App => {
                config.user("aprumo_app").password(TEST_PASSWORD);
            }
            Role::Shredder => {
                config.user("aprumo_shredder").password(TEST_PASSWORD);
            }
            Role::Worker(n) => {
                config
                    .user(format!("aprumo_worker_{n}"))
                    .password(TEST_PASSWORD);
            }
        }
        connect(&config).await
    }

    /// Connects as any login role.
    pub async fn connect_as_user(
        &self,
        user: &str,
        password: &str,
    ) -> Result<Client, Box<dyn Error>> {
        let mut config = self.admin.clone();
        config.dbname(&self.name).user(user).password(password);
        connect(&config).await
    }

    /// Drops the database. Call at the end of each test.
    pub async fn drop(self) -> TestResult {
        let client = connect(&self.admin).await?;
        client
            .batch_execute(&format!("DROP DATABASE {} WITH (FORCE)", self.name))
            .await?;
        Ok(())
    }
}

async fn connect(config: &Config) -> Result<Client, Box<dyn Error>> {
    let (client, connection) = config.connect(NoTls).await?;
    tokio::spawn(connection);
    Ok(client)
}

fn unique_name() -> Result<String, Box<dyn Error>> {
    // The clock can repeat between threads (coarse on macOS): a counter
    // keeps names apart inside one process.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    Ok(format!("aprumo_t_{}_{nanos}_{n}", std::process::id()))
}

/// Text form of a uuid built from a raw 128-bit value.
pub fn uuid(raw: u128) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        raw >> 96,
        (raw >> 80) & 0xffff,
        (raw >> 64) & 0xffff,
        (raw >> 48) & 0xffff,
        raw & 0xffff_ffff_ffff
    )
}

pub const ROOT_A: RootId = RootId::from_raw(0xa);
pub const ROOT_B: RootId = RootId::from_raw(0xb);

/// Ids of the rows seeded in one root.
pub struct Seed {
    pub root: String,
    pub object: String,
    pub other_object: String,
    pub link: String,
    /// A pending confirmation (0018) of `agent` on behalf of `person`.
    pub confirmation: String,
    /// An `aprumo.Principal` agent.
    pub agent: String,
    /// An `aprumo.Principal` person.
    pub person: String,
}

/// Seeds one root with two objects, a link between them, an Event with two
/// fields (through the real chain append) and an erasure of one of them.
/// `base` keeps ids distinct between roots.
pub async fn seed(db: &TestDb, root: RootId, base: u128) -> Result<Seed, Box<dyn Error>> {
    let seed = Seed {
        root: uuid(root.raw()),
        object: uuid(base + 1),
        other_object: uuid(base + 2),
        link: uuid(base + 3),
        confirmation: uuid(base + 4),
        agent: uuid(base + 5),
        person: uuid(base + 6),
    };
    let mut app = db.connect_as(Role::App).await?;
    let tx = aprumo_postgres::begin_root(&mut app, root).await?;
    tx.execute(
        "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, '')",
        &[&seed.root],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type) VALUES
           ($1::text::uuid, $2::text::uuid, 'Account'), ($1::text::uuid, $3::text::uuid, 'Account')",
        &[&seed.root, &seed.object, &seed.other_object],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs) VALUES
           ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"agent\"}'),
           ($1::text::uuid, $3::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
        &[&seed.root, &seed.agent, &seed.person],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
         VALUES ($1::text::uuid, $2::text::uuid, 'Owner', $3::text::uuid, $4::text::uuid)",
        &[&seed.root, &seed.link, &seed.object, &seed.other_object],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.identities (root, iss, sub, principal)
         VALUES ($1::text::uuid, 'https://idp.example', $2, $3::text::uuid)",
        &[&seed.root, &format!("user-{base}"), &seed.object],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.idempotency (root, actor_kind, actor, on_behalf_of, operation, key, body_hash)
         VALUES ($1::text::uuid, 'person', $2::text::uuid, '', 'account.open', 'k1', $3)",
        &[&seed.root, &seed.object, &vec![0u8; 32]],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.dimension_changes (root, object_id, attr, old_value, new_value)
         VALUES ($1::text::uuid, $2::text::uuid, 'region', '\"a\"', '\"b\"')",
        &[&seed.root, &seed.object],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.aggregate_queries (root, person, window_start, queries)
         VALUES ($1::text::uuid, $2::text::uuid, date_trunc('hour', now()), 1)",
        &[&seed.root, &seed.object],
    )
    .await?;
    let person = Principal {
        kind: PrincipalKind::Person,
        id: base,
    };
    let field = |value: &[u8]| DraftField {
        value: value.to_vec(),
        authors: BTreeSet::from([person]),
    };
    let draft = Draft {
        kind: "account.opened".into(),
        actor: Actor {
            principal: person,
            on_behalf_of: None,
        },
        origin: Origin::Direct,
        cause: None,
        fields: BTreeMap::from([
            ("number".to_string(), field(b"secret")),
            ("holder".to_string(), field(b"Ana")),
        ]),
    };
    aprumo_postgres::chain::append(&tx, root, draft).await?;
    tx.execute(
        "INSERT INTO aprumo.outbox (root, id, event_seq, kind, subject, handler, state, due_at, depth,
                                    authority_snapshot)
         VALUES ($1::text::uuid, $2::text::uuid, 1, 'account.opened', $2::text::uuid, 'welcome',
                 'pending', now(), 1, '{\"v\": 1}')",
        &[&seed.root, &seed.object],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.work_index (root, next_due, pending) VALUES ($1::text::uuid, now(), 1)",
        &[&seed.root],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.schedules (root, handler, spec, next_at)
         VALUES ($1::text::uuid, 'nightly', repeat('0', 64), now())",
        &[&seed.root],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.confirmations
           (root, id, kind, op, input, op_hash, target_versions, read_versions, effects,
            agent, behalf_kind, behalf, delegation, state, expires_at)
         VALUES ($1::text::uuid, $2::text::uuid, 'sync', 'account.freeze', '{}', $3, '{}', '{}',
                 '{\"v\": 1}', $4::text::uuid, 'person', $5::text::uuid, $6::text::uuid,
                 'pending', now() + interval '24 hours')",
        &[
            &seed.root,
            &seed.confirmation,
            &vec![0u8; 32],
            &seed.agent,
            &seed.person,
            &seed.link,
        ],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.confirmation_views (root, confirmation, person, display_hash, shown_at, last_shown_at)
         VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, now(), now())",
        &[&seed.root, &seed.confirmation, &seed.person, &vec![1u8; 32]],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.confirmation_step_ups (root, person) VALUES ($1::text::uuid, $2::text::uuid)",
        &[&seed.root, &seed.person],
    )
    .await?;
    tx.execute(
        "INSERT INTO aprumo.confirmation_counts (root, behalf, window_start, proposals)
         VALUES ($1::text::uuid, $2::text::uuid, date_trunc('hour', statement_timestamp(), 'UTC'), 1)",
        &[&seed.root, &seed.person],
    )
    .await?;
    tx.commit().await?;

    let mut shredder = db.connect_as(Role::Shredder).await?;
    aprumo_postgres::chain::erase(&mut shredder, root, 1, "holder", &seed_signer()).await?;
    Ok(seed)
}

/// Key that signs the seeded erasures.
pub fn seed_signer() -> SigningKey {
    SigningKey::from_bytes(&[42; 32])
}

/// Every table that holds root data.
pub const ROOT_TABLES: [&str; 18] = [
    "roots",
    "objects",
    "links",
    "events",
    "event_commitments",
    "event_values",
    "erasures",
    "identities",
    "idempotency",
    "dimension_changes",
    "aggregate_queries",
    "outbox",
    "work_index",
    "schedules",
    "confirmations",
    "confirmation_views",
    "confirmation_step_ups",
    "confirmation_counts",
];

/// The SQLSTATE of a database error, if it is one.
pub fn sqlstate(error: &tokio_postgres::Error) -> Option<&str> {
    error.as_db_error().map(|db| db.code().code())
}
