//! The worker of the sales app (plan 0.3, R1b), end to end: a large order
//! wakes `mark_large_orders` (as the director who placed it), a reassignment wakes
//! `review_reassigned` (as the base, with the director's groups), and the
//! worker of the root's partition runs both.
//!
//! ```sh
//! # A throwaway Postgres 17 (the example creates and drops its own
//! # database; CI runs it in the `test` job):
//! docker run -d --rm -p 5432:5432 -e POSTGRES_PASSWORD=postgres postgres:17
//! APRUMO_TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres \
//!   cargo run -p sales --example worker --locked
//! ```
//!
//! In production the worker is a process of its own, one per partition,
//! logged in as `aprumo_worker_<n>` (a password set out of band), calling
//! [`aprumo_postgres::worker::run`] with the app's `Executor`: the `do` of
//! a handler is the app's code.

use std::error::Error;
use std::time::{Duration, SystemTime};

use aprumo::id::RootId;
use aprumo::money::{Currency, Money};
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::executor::{Caller, Executor};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::worker::{self, MAX_ATTEMPTS, MIN_LEASE, QueryCancel, WorkerSettings};
use tokio_postgres::{Client, Config, NoTls};

const URL_VAR: &str = "APRUMO_TEST_DATABASE_URL";
const ROOT: RootId = RootId::from_raw(0x5a1e);
const DIRECTOR: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0xd1,
};
const SELLER: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x5e1,
};
/// Rows per root per round, and the pause between idle rounds.
const BATCH: u32 = 10;
const INTERVAL: Duration = Duration::from_secs(1);

async fn connect(config: &Config) -> Result<Client, Box<dyn Error>> {
    let (client, connection) = config.connect(NoTls).await?;
    tokio::spawn(connection);
    Ok(client)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let url = std::env::var(URL_VAR).map_err(|_| format!("{URL_VAR} is not set"))?;
    let admin_config: Config = url.parse()?;
    let name = format!("aprumo_sales_worker_{}", std::process::id());
    let admin = connect(&admin_config).await?;
    admin
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await?;
    let result = demo(&admin_config, &name).await;
    admin
        .batch_execute(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .await?;
    result
}

async fn demo(admin_config: &Config, name: &str) -> Result<(), Box<dyn Error>> {
    // A superuser migrates and gives the logins a password of this run.
    let mut config = admin_config.clone();
    config.dbname(name);
    let mut admin = connect(&config).await?;
    aprumo_postgres::migrate(&mut admin).await?;
    let partition = worker::partition_of(ROOT);
    let login = worker::worker_role(partition);
    let password = format!("{:032x}", aprumo_postgres::new_id()?);
    admin
        .batch_execute(&format!(
            "ALTER ROLE aprumo_app PASSWORD '{password}'; ALTER ROLE {login} PASSWORD '{password}';"
        ))
        .await?;

    let executor = Executor::new(sales::DECLARATIONS, sales::catalog())?;
    let mut app = connect(config.clone().user("aprumo_app").password(&password)).await?;
    executor
        .create_root(
            &mut app,
            ROOT,
            include_str!("../policies.cedar"),
            DIRECTOR,
            "director",
            Identity {
                iss: "https://idp.example",
                sub: "director",
            },
        )
        .await?;
    let director = Caller {
        root: ROOT,
        actor: Actor {
            principal: DIRECTOR,
            on_behalf_of: None,
        },
        step_up_at: Some(SystemTime::now()),
    };
    let store = executor
        .execute::<sales::StoreOpen>(
            &mut app,
            ROOT,
            director,
            None,
            &sales::StoreOpenInput {
                name: "Centro".into(),
            },
        )
        .await?
        .created
        .ok_or("no store")?;
    let currency = Currency::from_code("BRL").ok_or("BRL")?;
    let order = executor
        .execute::<sales::OrderPlace>(
            &mut app,
            ROOT,
            director,
            None,
            &sales::OrderPlaceInput {
                store: Id(store),
                total: Money {
                    minor: sales::LARGE_ORDER_MINOR,
                    currency,
                },
                region: "south".into(),
                channel: "web".into(),
            },
        )
        .await?
        .created
        .ok_or("no order")?;
    // The director hands the order to a seller: it goes back to review.
    executor
        .give_role(&mut app, ROOT, director, "seller", SELLER)
        .await?;
    executor
        .execute::<sales::OrderReassign>(
            &mut app,
            ROOT,
            director,
            Some(order),
            &sales::OrderReassignInput {
                from: Id(DIRECTOR.id),
                to: Id(SELLER.id),
            },
        )
        .await?;
    let waiting = worker::lag(&mut app, ROOT).await?;
    println!("pending handler runs: {}", waiting.is_some());

    // The worker of the root's partition runs both.
    let mut worker_client = connect(config.clone().user(&login).password(&password)).await?;
    let cancel = QueryCancel::new(NoTls);
    let settings =
        WorkerSettings::new(BATCH, INTERVAL, MIN_LEASE, MAX_ATTEMPTS, partition, cancel)?;
    let report = worker::run_pending(&mut worker_client, &executor, &settings, ROOT).await?;
    println!("worker {login}: {report:?}");
    if report.done != 2 || worker::lag(&mut app, ROOT).await?.is_some() {
        return Err(format!("expected two handler runs done, got {report:?}").into());
    }
    let read = executor
        .read(&mut app, ROOT, director, "Order", order)
        .await?;
    let large = read.attrs.get("large").cloned();
    if large != Some(aprumo::run::Value::Bool(true)) {
        return Err(format!("expected the order marked large, got {large:?}").into());
    }
    let review = read.attrs.get("needs_review").cloned();
    if review != Some(aprumo::run::Value::Bool(true)) {
        return Err(format!("expected the order back in review, got {review:?}").into());
    }
    println!("order marked large by mark_large_orders, as the director who placed it");
    println!("order back in review by review_reassigned, as the base");
    Ok(())
}
