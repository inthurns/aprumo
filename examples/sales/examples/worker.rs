//! The worker of the sales app, end to end, and the handlers it runs:
//!
//! - a large order wakes `mark_large_orders` (as the director who placed
//!   it) and is marked large; a small one wakes it too, and its `guard!`
//!   passes over it (`skipped`);
//! - a reassignment wakes `review_reassigned` (as the base, with the
//!   director's groups: the order goes back to review) and
//!   `tell_new_seller` (a message in the new seller's inbox);
//! - each order placed also wakes `review_stale_orders`, due two business
//!   days later (`after: 2 business_days(br_business)`), and the root has a
//!   `Tick` every weekday morning (`morning_round`). The example does not
//!   wait two business days: it moves those rows' due time, and the Tick's,
//!   to now (as the app, in the root's own transaction, like the base's
//!   tests do; never in production), and the worker runs them: the order
//!   not yet in review goes to review, the other is passed over.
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
//! logged in as `aprumo_worker_<n>` (a password set out of band), on a
//! Tokio runtime with timers, with the app's `Executor` (the `do` of a
//! handler is the app's code). It calls [`aprumo_postgres::worker::run`],
//! which never returns but with an error; this example calls
//! [`aprumo_postgres::worker::run_pending`] instead, one batch at a time:
//!
//! ```rust,ignore
//! // One Executor per process, built at its start.
//! let executor = Executor::new(sales::DECLARATIONS, sales::catalog())?;
//! let (mut client, connection) = worker_config.connect(tls.clone()).await?;
//! tokio::spawn(connection);
//! // The same TLS connector as the connection: the worker cancels a row's
//! // statement past its deadline, and checks it can when it starts.
//! let settings = WorkerSettings::new(BATCH, INTERVAL, MIN_LEASE, MAX_ATTEMPTS, partition,
//!                                    QueryCancel::new(tls))?;
//! let stopped = worker::run(&mut client, &executor, &settings, |report| {
//!     for (root, code) in &report.failed {
//!         eprintln!("root {:032x} failed: {code}", root.raw());
//!     }
//! })
//! .await;
//! // Only the worker's own failures end it (the connection, the login, the
//! // clock, a cancel it cannot send): log and restart the process.
//! ```

use std::error::Error;
use std::time::{Duration, SystemTime};

use aprumo::id::RootId;
use aprumo::money::{Currency, Money};
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::executor::{Caller, Executor, ListFrom};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::worker::{self, MAX_ATTEMPTS, MIN_LEASE, QueryCancel, WorkerSettings};
use tokio_postgres::{Client, Config, NoTls};

/// The handlers that wait for a time: `after` and `Tick`.
const LATER: [&str; 2] = ["review_stale_orders", "morning_round"];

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
    let mut place = async |minor: i128| -> Result<u128, Box<dyn Error>> {
        let placed = executor
            .execute::<sales::OrderPlace>(
                &mut app,
                ROOT,
                director,
                None,
                &sales::OrderPlaceInput {
                    store: Id(store),
                    total: Money { minor, currency },
                    region: "south".into(),
                    channel: "web".into(),
                },
            )
            .await?;
        Ok(placed.created.ok_or("no order")?)
    };
    let large = place(sales::LARGE_ORDER_MINOR).await?;
    let small = place(sales::LARGE_ORDER_MINOR / 100).await?;
    // The director hands the large order to a seller: it goes back to
    // review, and the seller is told.
    executor
        .give_role(&mut app, ROOT, director, "seller", SELLER)
        .await?;
    executor
        .execute::<sales::OrderReassign>(
            &mut app,
            ROOT,
            director,
            Some(large),
            &sales::OrderReassignInput {
                from: Id(DIRECTOR.id),
                to: Id(SELLER.id),
            },
        )
        .await?;
    let waiting = worker::lag(&mut app, ROOT).await?;
    println!("pending handler runs: {}", waiting.is_some());

    // The worker of the root's partition runs what is due.
    let mut worker_client = connect(config.clone().user(&login).password(&password)).await?;
    let cancel = QueryCancel::new(NoTls);
    let settings =
        WorkerSettings::new(BATCH, INTERVAL, MIN_LEASE, MAX_ATTEMPTS, partition, cancel)?;
    let report = worker::run_pending(&mut worker_client, &executor, &settings, ROOT).await?;
    println!("worker {login}, now: {report:?}");
    // Both orders woke `mark_large_orders`: the large one is marked, the
    // small one is passed over by the guard!. The reassignment woke two.
    if (report.done, report.skipped, report.dead) != (3, 1, 0) {
        return Err(format!("expected three runs done and one skipped, got {report:?}").into());
    }
    expect(&executor, &mut app, director, large, "large", true).await?;
    expect(&executor, &mut app, director, small, "large", false).await?;
    expect(&executor, &mut app, director, large, "needs_review", true).await?;
    println!("large order marked by mark_large_orders, small one passed over by its guard!");
    println!("large order back in review by review_reassigned, as the base");

    let seller = Caller {
        root: ROOT,
        actor: Actor {
            principal: SELLER,
            on_behalf_of: None,
        },
        step_up_at: None,
    };
    let inbox = executor
        .inbox(&mut app, ROOT, seller, ListFrom::Start)
        .await?;
    let [message] = inbox.rows.as_slice() else {
        return Err(format!("expected one message for the seller, got {inbox:?}").into());
    };
    let body = executor.message(&mut app, ROOT, seller, message.id).await?;
    println!("the seller's inbox: {}", body.to_json());

    // What waits for a time: due later, not run yet.
    for (handler, due) in due_times(&mut app).await? {
        println!("{handler}: due {due} (São Paulo time)");
    }
    // Two business days pass, and a weekday morning: due now.
    age(&mut app).await?;
    let report = worker::run_pending(&mut worker_client, &executor, &settings, ROOT).await?;
    println!("worker {login}, later: {report:?}");
    // The Tick fires (one row, done); `review_stale_orders` sends the small
    // order to review and passes over the large one, already in review.
    if (report.ticks, report.done, report.skipped, report.dead) != (1, 2, 1, 0) {
        return Err(
            format!("expected a Tick and two runs done, one skipped, got {report:?}").into(),
        );
    }
    expect(&executor, &mut app, director, small, "needs_review", true).await?;
    if worker::lag(&mut app, ROOT).await?.is_some() {
        return Err("expected nothing left pending".into());
    }
    println!("small order sent to review by review_stale_orders, two business days later");
    println!("morning_round fired once");
    Ok(())
}

/// Fails unless the Bool attribute `attr` of `order` is `value`.
async fn expect(
    executor: &Executor,
    app: &mut Client,
    director: Caller,
    order: u128,
    attr: &str,
    value: bool,
) -> Result<(), Box<dyn Error>> {
    let read = executor.read(app, ROOT, director, "Order", order).await?;
    let got = read.attrs.get(attr).cloned();
    if got != Some(aprumo::run::Value::Bool(value)) {
        return Err(format!("expected {attr} {value} on order {order:032x}, got {got:?}").into());
    }
    Ok(())
}

/// When each row of [`LATER`] is due, in the calendar's zone (the
/// `Tick`'s next firing included).
async fn due_times(app: &mut Client) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let tx = aprumo_postgres::begin_root(app, ROOT).await?;
    let rows = tx
        .query(
            "SELECT handler, to_char(due_at AT TIME ZONE 'America/Sao_Paulo', 'Dy YYYY-MM-DD HH24:MI')
             FROM aprumo.outbox WHERE state = 'pending' AND handler = ANY($1)
             UNION ALL
             SELECT handler, to_char(next_at AT TIME ZONE 'America/Sao_Paulo', 'Dy YYYY-MM-DD HH24:MI')
             FROM aprumo.schedules WHERE handler = ANY($1)
             ORDER BY 1, 2",
            &[&LATER.as_slice()],
        )
        .await?;
    tx.commit().await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push((row.try_get(0)?, row.try_get(1)?));
    }
    Ok(out)
}

/// Makes the rows of [`LATER`] and the `Tick`'s schedule due now, and the
/// worker's index of the root with them: as the app, bound to the root
/// (`begin_root`), the way the base's own tests age rows. Only for this
/// example: in production, time passes.
async fn age(app: &mut Client) -> Result<(), Box<dyn Error>> {
    let tx = aprumo_postgres::begin_root(app, ROOT).await?;
    tx.execute(
        "UPDATE aprumo.outbox SET due_at = now()
         WHERE state = 'pending' AND handler = ANY($1)",
        &[&LATER.as_slice()],
    )
    .await?;
    tx.execute(
        "UPDATE aprumo.schedules SET next_at = now() WHERE handler = ANY($1)",
        &[&LATER.as_slice()],
    )
    .await?;
    tx.execute(
        "UPDATE aprumo.work_index
         SET next_due = (SELECT min(due_at) FROM aprumo.outbox WHERE state = 'pending'),
             next_tick = (SELECT min(next_at) FROM aprumo.schedules)",
        &[],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
