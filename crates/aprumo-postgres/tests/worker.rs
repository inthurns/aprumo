//! The worker on Postgres 17 (plan 0.3, R1b): the outbox written with the
//! Operation, run by a worker of the root's partition, with the authority
//! the handler declares, and the attacks of the plan. Rows are aged and
//! poisoned through the app role, with `app.root` (`begin_root`), never
//! around the root checks.

mod common;

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use aprumo::decl::{Declarations, EventKind, name_key};
use aprumo::handler::{
    Authority, Calls, Handler, HandlerContext, HandlerMeta, HandlerRun, HandlerStop, KindSource,
    Reference,
};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::{Id, Target};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, Once};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::worker::{
    self, MAX_ATTEMPTS, MAX_BATCH_PER_ROOT, MAX_HANDLER_DEPTH, MAX_PENDING_PER_ROOT, MIN_LEASE,
    Report, WorkerError, WorkerSettings,
};
use common::{ROOT_A, ROOT_B, ROOT_TABLES, Role, TestDb, TestResult, run, uuid};
use tokio_postgres::Client;

mod app {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_role, define_type,
    };

    define_type! { Shop {
        attrs: { name: Text },
        permissions: { read: shops, reference: shops, create: shops },
        ops: [open, ping],
    }}
    define_type! { Order {
        attrs: { total: Int, flagged: Bool init false, marked: Bool init false },
        permissions: { read: sales, reference: see, create: sales },
        ops: [place, mark, flag, spin, poke, probe, wipe, attach],
    }}
    define_link! { Desk: Order -> Shop, member_of, requires: [] }

    define_operation! { open on Shop, group: shops, creates: true,
        input: { name: Text max 20 },
    }
    define_operation! { ping on Shop, group: shops,
        apply: |shop, _input| shop.set_name("pinged".to_owned()),
    }
    // Writing a `member_of` Link is sensitive (Bruno stepped up).
    define_operation! { place on Order, group: sales, creates: true, sensitive: true,
        input: { total: Int, shops: [Id] max 20 },
        uses: { shops: input.shops[] in root.Shop max 20 => reference + link(Desk) },
        triggers: [mark_big, ping_shops, desk_seen],
        apply: |order, input, shops| {
            order.set_total(input.total);
            for shop in shops.iter() {
                shop.link_desk();
            }
        },
    }
    define_operation! { mark on Order, group: sales,
        apply: |order, _input| order.set_marked(true),
    }
    define_operation! { flag on Order, group: review, callers: [Person, System],
        apply: |order, _input| order.set_flagged(true),
    }
    define_operation! { spin on Order, group: sales,
        triggers: [flag_spun],
        apply: |order, _input| order.set_total(7),
    }
    // Woken only by the handlers written by hand below.
    define_operation! { poke on Order, group: sales,
        apply: |order, _input| order.set_total(8),
    }
    define_operation! { probe on Order, group: sales,
        apply: |order, _input| order.set_total(9),
    }
    define_operation! { wipe on Order, group: sales, sensitive: true,
        apply: |order, _input| order.set_total(0),
    }
    define_operation! { attach on Order, group: review, callers: [Person, System], sensitive: true,
        triggers: [desk_seen],
        input: { shop: Id },
        uses: { shop: input.shop => reference + link(Desk) },
        apply: |_order, _input, shop| shop.link_desk(),
    }

    // As its causer: marks the order placed.
    define_handler! { mark_big, on: order.place, as: causer,
        uses: { o: self => reference },
        do: |_ev, o| op!(order.mark, o),
    }
    // One `op!` per shop of the order.
    define_handler! { ping_shops, on: order.place, as: causer,
        uses: { o: self => reference, shops: o.links(Desk).to => reference },
        do: |_ev, _o, shops| {
            for shop in shops.iter() {
                op!(shop.ping, shop)?;
            }
            Ok(())
        },
    }
    // One row per Link written.
    define_handler! { desk_seen, on: Desk.created, as: causer,
        uses: { o: self => reference },
        do: |_ev, o| { guard!(o.id() == o.id())?; Ok(()) },
    }
    // As the base, with the groups of `auditor`.
    define_handler! { flag_spun, on: order.spin,
        as: system(owner: auditor, ops: [order.flag]),
        uses: { o: self => reference },
        do: |_ev, o| op!(order.flag, o),
    }

    define_role! { boss: [admin, sales, shops, see, review] }
    define_role! { clerk: [sales, shops] }
    define_role! { viewer: [see] }
    define_role! { auditor: [review, see] }

    catalog! {
        types: [Shop, Order],
        links: [Desk],
        operations: [shop.open, shop.ping, order.place, order.mark, order.flag, order.spin, order.poke, order.probe, order.wipe, order.attach],
        roles: [boss, clerk, viewer, auditor],
        handlers: [mark_big, ping_shops, desk_seen, flag_spun],
        role_admin: admin,
    }
}

/// A root of the same partition as [`ROOT_A`] (3); [`ROOT_B`] is in 0.
const ROOT_C: RootId = RootId::from_raw(0xc);
const PARTITION: u32 = 3;
const ISSUER: &str = "https://idp.example";
const BOSS: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x100,
};
const BRUNO: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x200,
};

fn caller(root: RootId, principal: Principal) -> Caller {
    Caller {
        root,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(SystemTime::now()),
    }
}

fn settings(partition: u32) -> Result<WorkerSettings, Box<dyn Error>> {
    Ok(WorkerSettings::new(
        MAX_BATCH_PER_ROOT,
        Duration::from_millis(50),
        MIN_LEASE,
        MAX_ATTEMPTS,
        partition,
    )?)
}

/// The app, its connections and a root (or more) with Bruno, a clerk who
/// sees orders.
struct Shop {
    db: TestDb,
    executor: Executor,
    app: Client,
    worker: Client,
}

async fn shop_with(declarations: Declarations, roots: &[RootId]) -> Result<Shop, Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let executor = Executor::new(declarations, app::catalog())?;
    let mut app = db.connect_as(Role::App).await?;
    for root in roots {
        executor
            .create_root(
                &mut app,
                *root,
                "",
                BOSS,
                "boss",
                Identity {
                    iss: ISSUER,
                    sub: "boss",
                },
            )
            .await?;
        for role in ["clerk", "viewer"] {
            executor
                .give_role(&mut app, *root, caller(*root, BOSS), role, BRUNO)
                .await?;
        }
    }
    let worker = db.connect_as(Role::Worker(PARTITION)).await?;
    Ok(Shop {
        db,
        executor,
        app,
        worker,
    })
}

async fn shop() -> Result<Shop, Box<dyn Error>> {
    shop_with(app::DECLARATIONS, &[ROOT_A]).await
}

impl Shop {
    /// Bruno places an order in `root` at `shops`.
    async fn place(&mut self, root: RootId, shops: &[u128]) -> Result<u128, Box<dyn Error>> {
        let input = app::OrderPlaceInput {
            total: 10,
            shops: shops.iter().map(|s| Id(*s)).collect(),
        };
        let placed = self
            .executor
            .execute::<app::OrderPlace>(&mut self.app, root, caller(root, BRUNO), None, &input)
            .await?;
        Ok(placed.created.ok_or("no order")?)
    }

    async fn open_shop(&mut self, root: RootId, name: &str) -> Result<u128, Box<dyn Error>> {
        let input = app::ShopOpenInput { name: name.into() };
        let opened = self
            .executor
            .execute::<app::ShopOpen>(&mut self.app, root, caller(root, BRUNO), None, &input)
            .await?;
        Ok(opened.created.ok_or("no shop")?)
    }

    async fn work(&mut self, root: RootId) -> Result<Report, Box<dyn Error>> {
        let settings = settings(PARTITION)?;
        Ok(worker::run_pending(&mut self.worker, &self.executor, &settings, root).await?)
    }

    /// Rows of `root`'s outbox: (handler, state, reason, attempts, depth).
    async fn rows(&mut self, root: RootId) -> Result<Vec<Row>, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let rows = tx
            .query(
                "SELECT handler, state, coalesce(reason, ''), attempts, depth FROM aprumo.outbox
                 ORDER BY event_seq, handler",
                &[],
            )
            .await?;
        tx.commit().await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(Row {
                handler: row.try_get(0)?,
                state: row.try_get(1)?,
                reason: row.try_get(2)?,
                attempts: row.try_get(3)?,
                depth: row.try_get(4)?,
            });
        }
        Ok(out)
    }

    /// How many Events of `kind` the root's chain holds.
    async fn events(&mut self, root: RootId, kind: &str) -> Result<i64, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let n: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.events WHERE kind = $1",
                &[&kind],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        Ok(n)
    }

    /// Runs `sql` (with the root as `$1`) as the app, bound to `root`: how
    /// the tests age and poison rows, never around the root checks.
    async fn as_app(&mut self, root: RootId, sql: &str) -> Result<u64, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let n = tx.execute(sql, &[&uuid(root.raw())]).await?;
        tx.commit().await?;
        Ok(n)
    }

    async fn pending(&mut self, root: RootId) -> Result<i64, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let n: i64 = tx
            .query_one(
                "SELECT coalesce((SELECT pending FROM aprumo.work_index), 0)",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        Ok(n)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    handler: String,
    state: String,
    reason: String,
    attempts: i32,
    depth: i32,
}

fn of<'a>(rows: &'a [Row], handler: &str) -> Vec<&'a Row> {
    rows.iter().filter(|r| r.handler == handler).collect()
}

// ---------------------------------------------------------------------
// Handlers written by hand: what `define_handler!` never generates, as a
// tampered catalog would hand it to the worker (S1).

/// `uses: { o: self => reference }`, from a generated handler.
const SELF_REFERENCE: &[Target] = <app::mark_big as Handler>::RUN.targets;

fn order_op(short: &'static str) -> (&'static str, &'static str) {
    (<app::Order as aprumo::decl::Type>::PATH, short)
}

fn meta(
    name: &'static str,
    on: EventKind,
    authority: Authority,
    calls: &'static [(&'static str, &'static str)],
) -> HandlerMeta {
    HandlerMeta {
        name,
        path: name,
        on,
        source: KindSource::Operation,
        authority,
        calls,
    }
}

fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}

/// The catalog's declarations with `extra` handlers added.
fn with_handlers(extra: Vec<HandlerRun>) -> Declarations {
    let mut handlers = app::DECLARATIONS.handlers.to_vec();
    handlers.extend(extra);
    Declarations {
        handlers: leak(handlers),
        ..app::DECLARATIONS
    }
}

const PROBE: EventKind = EventKind {
    subject: "order",
    change: "probe",
};
const POKE: EventKind = EventKind {
    subject: "order",
    change: "poke",
};
const FLAG: EventKind = EventKind {
    subject: "order",
    change: "flag",
};

/// Asks for `order.mark` at an index past its `calls`.
fn run_outside(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("mark") }, _>(3, &o, app::OrderMarkInput {})
    })
}

/// Asks for `order.flag` where `calls` says `order.mark`.
fn run_swapped(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("flag") }, _>(0, &o, app::OrderFlagInput {})
    })
}

/// Asks for the sensitive `order.wipe`, which it declares.
fn run_sensitive(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("wipe") }, _>(0, &o, app::OrderWipeInput {})
    })
}

/// As `system`, asks for the structural `order.attach`, in its `ops`.
fn run_structural(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        let shop = o.id();
        scope.call::<app::Order, { name_key("attach") }, _>(
            0,
            &o,
            app::OrderAttachInput {
                shop: scope.field(shop),
            },
        )
    })
}

/// As `system`, asks for `order.mark`, declared in `calls` but not in
/// `ops`.
fn run_outside_ops(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("mark") }, _>(1, &o, app::OrderMarkInput {})
    })
}

/// Pokes its own Order: a chain with no end, which `catalog!` refuses.
fn run_poke(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("poke") }, _>(0, &o, app::OrderPokeInput {})
    })
}

/// As its causer, marks an order flagged (by `flag_spun`, as `System`).
fn run_mark(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("mark") }, _>(0, &o, app::OrderMarkInput {})
    })
}

/// Set by the test that runs [`run_forever`] once it saw the row die: the
/// thread left behind then ends.
static RELEASE: AtomicBool = AtomicBool::new(false);

/// A `do` that does not end by itself.
fn run_forever(_cx: &HandlerContext<'_>, _calls: &Calls) -> Result<(), HandlerStop> {
    while !RELEASE.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn hand_written(
    name: &'static str,
    on: EventKind,
    authority: Authority,
    calls: &'static [(&'static str, &'static str)],
    run: fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>,
) -> HandlerRun {
    HandlerRun {
        meta: meta(name, on, authority, calls),
        targets: SELF_REFERENCE,
        run,
    }
}

// ---------------------------------------------------------------------

#[test]
fn a_handler_runs_once_with_its_effect_and_its_row_done() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        let rows = s.rows(ROOT_A).await?;
        assert_eq!(of(&rows, "mark_big").len(), 1);
        assert_eq!(s.pending(ROOT_A).await?, 2, "{rows:?}");
        let lag = worker::lag(&mut s.app, ROOT_A).await?;
        assert!(lag.is_some());
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 2, "{report:?} {:?}", s.rows(ROOT_A).await?);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        let rows = s.rows(ROOT_A).await?;
        assert!(
            rows.iter().all(|r| r.state == "done" && r.attempts == 1),
            "{rows:?}"
        );
        assert_eq!(s.pending(ROOT_A).await?, 0);
        assert_eq!(worker::lag(&mut s.app, ROOT_A).await?, None);
        // Nothing left: a second pass does nothing.
        assert_eq!(s.work(ROOT_A).await?.rows(), 0);
        s.db.drop().await
    })
}

#[test]
fn a_causer_who_lost_the_role_gets_a_dead_row_and_no_effect() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        // Bruno still sees orders (`viewer`), but no longer marks them.
        s.executor
            .take_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), "clerk", BRUNO)
            .await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.dead, 1, "{report:?}");
        let rows = s.rows(ROOT_A).await?;
        let mark = of(&rows, "mark_big");
        assert_eq!(mark[0].state, "dead");
        assert_eq!(mark[0].reason, "denied");
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 0);
        assert_eq!(s.events(ROOT_A, "aprumo.handler.dead").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_rerun_after_a_lost_done_duplicates_no_effect() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let shops = [
            s.open_shop(ROOT_A, "a").await?,
            s.open_shop(ROOT_A, "b").await?,
            s.open_shop(ROOT_A, "c").await?,
        ];
        s.place(ROOT_A, &shops).await?;
        s.work(ROOT_A).await?;
        // One `op!` in a loop over three shops: three effects.
        assert_eq!(s.events(ROOT_A, "shop.ping").await?, 3);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        // A worker that died after its effects but before `done` (as if):
        // the rows are pending again, due now.
        let n = s
            .as_app(
                ROOT_A,
                "UPDATE aprumo.outbox SET state = 'pending', finished_at = NULL, reason = NULL,
                        due_at = now(), leased_until = NULL
                 WHERE root = $1::text::uuid AND handler IN ('ping_shops', 'mark_big')",
            )
            .await?;
        assert_eq!(n, 2);
        s.as_app(
            ROOT_A,
            "UPDATE aprumo.work_index SET pending = pending + 2, next_due = now()
             WHERE root = $1::text::uuid",
        )
        .await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 2, "{report:?}");
        // The keys of the base answer the first outcome: nothing twice.
        assert_eq!(s.events(ROOT_A, "shop.ping").await?, 3);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_root_is_never_worked_under_another_roots_app_root() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let report = s.work(ROOT_C).await?;
        assert_eq!(report.done, 2, "{report:?}");
        let rows = s.rows(ROOT_A).await?;
        assert!(
            rows.iter().all(|r| r.state == "pending" && r.attempts == 0),
            "{rows:?}"
        );
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 0);
        assert_eq!(s.events(ROOT_C, "order.mark").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_worker_sees_and_writes_nothing_of_another_partition_even_with_its_app_root() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        assert_eq!(worker::partition_of(ROOT_A), PARTITION);
        assert_eq!(worker::partition_of(ROOT_B), 0);
        let mut other = s.db.connect_as(Role::Worker(0)).await?;
        let tx = begin_root(&mut other, ROOT_A).await?;
        for table in ROOT_TABLES {
            let n: i64 = tx
                .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
                .await?
                .try_get(0)?;
            assert_eq!(n, 0, "{table}");
        }
        let changed = tx
            .execute("UPDATE aprumo.outbox SET attempts = attempts + 1", &[])
            .await?;
        assert_eq!(changed, 0);
        tx.commit().await?;
        // A write is refused outright.
        let tx = begin_root(&mut other, ROOT_A).await?;
        let refused = tx
            .execute(
                "INSERT INTO aprumo.work_index (root, pending) VALUES ($1::text::uuid, 0)
                 ON CONFLICT (root) DO UPDATE SET pending = 0",
                &[&uuid(ROOT_A.raw())],
            )
            .await;
        let code = refused.as_ref().err().and_then(common::sqlstate);
        assert_eq!(code, Some("42501"), "{refused:?}");
        drop(tx);
        // The library refuses too: the wrong root, the wrong login.
        let wrong_root = worker::run_pending(&mut other, &s.executor, &settings(0)?, ROOT_A).await;
        assert!(
            matches!(wrong_root, Err(WorkerError::WrongPartition { .. })),
            "{wrong_root:?}"
        );
        let wrong_login =
            worker::run_pending(&mut other, &s.executor, &settings(PARTITION)?, ROOT_A).await;
        assert!(
            matches!(wrong_login, Err(WorkerError::WrongLogin { .. })),
            "{wrong_login:?}"
        );
        assert_eq!(s.pending(ROOT_A).await?, 2);
        s.db.drop().await
    })
}

#[test]
fn without_app_root_a_worker_reads_only_its_partitions_index() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_B]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_B, &[]).await?;
        for table in ROOT_TABLES {
            let n: i64 = s
                .worker
                .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
                .await?
                .try_get(0)?;
            let expected = i64::from(table == "work_index");
            assert_eq!(n, expected, "{table}");
        }
        let seen: String = s
            .worker
            .query_one("SELECT root::text FROM aprumo.work_index", &[])
            .await?
            .try_get(0)?;
        assert_eq!(seen, uuid(ROOT_A.raw()));
        // The index is read-only to the worker without app.root.
        let refused = s
            .worker
            .execute("UPDATE aprumo.work_index SET pending = 0", &[])
            .await?;
        assert_eq!(refused, 0);
        // The round finds A only.
        let report = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await?;
        assert_eq!(report.done, 2, "{report:?}");
        assert_eq!(s.pending(ROOT_B).await?, 2);
        s.db.drop().await
    })
}

#[test]
fn a_poisoned_row_dies_at_its_last_attempt_without_delaying_the_others() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        // `mark_big` has had all its attempts (a worker died in each).
        let max = i32::try_from(MAX_ATTEMPTS)?;
        s.as_app(
            ROOT_A,
            &format!(
                "UPDATE aprumo.outbox SET attempts = {max}, due_at = now() - interval '1 hour'
                 WHERE root = $1::text::uuid AND handler = 'mark_big'"
            ),
        )
        .await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!((report.dead, report.done), (1, 1), "{report:?}");
        let rows = s.rows(ROOT_A).await?;
        let mark = of(&rows, "mark_big");
        assert_eq!(
            (mark[0].state.as_str(), mark[0].reason.as_str()),
            ("dead", "max_attempts")
        );
        assert_eq!(mark[0].attempts, max);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 0);
        assert_eq!(s.events(ROOT_A, "aprumo.handler.dead").await?, 1);
        assert_eq!(s.pending(ROOT_A).await?, 0);
        s.db.drop().await
    })
}

#[test]
fn a_transient_failure_gives_the_row_back_to_wait_its_backoff() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let order = s.place(ROOT_A, &[]).await?;
        // The superuser holds the order: the worker waits for it, and is
        // cancelled (57014, transient).
        let mut admin = s.db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE root = $1::text::uuid AND id = $2::text::uuid
             FOR UPDATE",
            &[&uuid(ROOT_A.raw()), &uuid(order)],
        )
        .await?;
        let canceller = s.db.connect_as(Role::Admin).await?;
        let cancel = async {
            for _ in 0..200 {
                tokio::time::sleep(Duration::from_millis(25)).await;
                let n = canceller
                    .execute(
                        "SELECT pg_cancel_backend(pid) FROM pg_stat_activity
                         WHERE usename = 'aprumo_worker_3' AND wait_event_type = 'Lock'",
                        &[],
                    )
                    .await?;
                if n > 0 {
                    return Ok::<(), Box<dyn Error>>(());
                }
            }
            Err("the worker never waited".into())
        };
        let executor = &s.executor;
        let worker = &mut s.worker;
        let one = WorkerSettings::new(
            1,
            Duration::from_millis(50),
            MIN_LEASE,
            MAX_ATTEMPTS,
            PARTITION,
        )?;
        let (report, cancelled) =
            tokio::join!(worker::run_pending(worker, executor, &one, ROOT_A), cancel);
        cancelled?;
        hold.rollback().await?;
        let report = report?;
        assert_eq!(report.retried, 1, "{report:?}");
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let waiting: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.outbox
                 WHERE state = 'pending' AND attempts = 1 AND leased_until IS NULL
                   AND due_at > now() + interval '5 seconds'",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(waiting, 1);
        assert_eq!(s.events(ROOT_A, "aprumo.handler.dead").await?, 0);
        s.db.drop().await
    })
}

#[test]
fn two_workers_never_count_the_same_attempt() -> TestResult {
    run(async {
        let mut s = shop().await?;
        for _ in 0..6 {
            s.place(ROOT_A, &[]).await?;
        }
        let mut second = s.db.connect_as(Role::Worker(PARTITION)).await?;
        let settings = settings(PARTITION)?;
        let executor = &s.executor;
        let first = &mut s.worker;
        let (a, b) = tokio::join!(
            worker::run_pending(first, executor, &settings, ROOT_A),
            worker::run_pending(&mut second, executor, &settings, ROOT_A)
        );
        let (a, b) = (a?, b?);
        assert_eq!(a.done + b.done, 12, "{a:?} {b:?}");
        let rows = s.rows(ROOT_A).await?;
        assert!(
            rows.iter().all(|r| r.state == "done" && r.attempts == 1),
            "{rows:?}"
        );
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 6);
        s.db.drop().await
    })
}

#[test]
fn hand_written_runs_that_break_their_declaration_die_with_no_effect() -> TestResult {
    run(async {
        let auditor_ops: &'static [(&str, &str)] = leak(vec![order_op("attach")]);
        let flag_ops: &'static [(&str, &str)] = leak(vec![order_op("flag")]);
        let declarations = with_handlers(vec![
            hand_written(
                "outside_calls",
                PROBE,
                Authority::Causer,
                leak(vec![order_op("mark")]),
                run_outside,
            ),
            hand_written(
                "swapped",
                PROBE,
                Authority::Causer,
                leak(vec![order_op("mark")]),
                run_swapped,
            ),
            hand_written(
                "sensitive",
                PROBE,
                Authority::Causer,
                leak(vec![order_op("wipe")]),
                run_sensitive,
            ),
            hand_written(
                "structural",
                PROBE,
                Authority::System {
                    owner: "auditor",
                    ops: auditor_ops,
                },
                auditor_ops,
                run_structural,
            ),
            hand_written(
                "outside_ops",
                PROBE,
                Authority::System {
                    owner: "auditor",
                    ops: flag_ops,
                },
                leak(vec![order_op("flag"), order_op("mark")]),
                run_outside_ops,
            ),
        ]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.executor
            .execute::<app::OrderProbe>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderProbeInput {},
            )
            .await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.dead, 5, "{report:?} {:?}", s.rows(ROOT_A).await?);
        let rows = s.rows(ROOT_A).await?;
        for (handler, reason) in [
            ("outside_calls", "call_outside_calls"),
            ("swapped", "call_swapped"),
            ("sensitive", "call_sensitive"),
            ("structural", "call_structural"),
            ("outside_ops", "call_outside_ops"),
        ] {
            let row = of(&rows, handler);
            assert_eq!(
                (row[0].state.as_str(), row[0].reason.as_str()),
                ("dead", reason),
                "{handler}"
            );
        }
        for kind in ["order.flag", "order.wipe", "order.attach", "Desk.created"] {
            assert_eq!(s.events(ROOT_A, kind).await?, 0, "{kind}");
        }
        // Only `mark_big`, the declared one, marked.
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn twenty_links_written_make_twenty_rows() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let mut shops = Vec::new();
        for n in 0..20 {
            shops.push(s.open_shop(ROOT_A, &format!("s{n}")).await?);
        }
        s.place(ROOT_A, &shops).await?;
        let rows = s.rows(ROOT_A).await?;
        assert_eq!(of(&rows, "desk_seen").len(), 20);
        assert_eq!(s.pending(ROOT_A).await?, 22);
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 22, "{report:?}");
        assert_eq!(s.events(ROOT_A, "shop.ping").await?, 20);
        s.db.drop().await
    })
}

#[test]
fn a_chain_deeper_than_the_ceiling_is_born_dead() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "poke_again",
            POKE,
            Authority::Causer,
            leak(vec![order_op("poke")]),
            run_poke,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.executor
            .execute::<app::OrderPoke>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderPokeInput {},
            )
            .await?;
        for _ in 0..20 {
            if s.work(ROOT_A).await?.rows() == 0 {
                break;
            }
        }
        let rows = s.rows(ROOT_A).await?;
        let pokes = of(&rows, "poke_again");
        let depth = MAX_HANDLER_DEPTH;
        assert_eq!(pokes.len(), usize::try_from(depth + 1)?, "{rows:?}");
        assert!(
            pokes
                .iter()
                .filter(|r| r.depth <= depth)
                .all(|r| r.state == "done")
        );
        let last = pokes
            .iter()
            .find(|r| r.depth == depth + 1)
            .ok_or("no last row")?;
        assert_eq!(
            (last.state.as_str(), last.reason.as_str()),
            ("dead", "too_deep")
        );
        assert_eq!(last.attempts, 0);
        assert_eq!(s.events(ROOT_A, "order.poke").await?, i64::from(depth) + 1);
        assert_eq!(s.pending(ROOT_A).await?, 0);
        s.db.drop().await
    })
}

#[test]
fn past_the_pending_ceiling_an_operation_is_refused_whole() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        let events = s.events(ROOT_A, "order.place").await?;
        s.as_app(
            ROOT_A,
            &format!(
                "UPDATE aprumo.work_index SET pending = {} WHERE root = $1::text::uuid",
                MAX_PENDING_PER_ROOT - 1
            ),
        )
        .await?;
        let refused = s.place(ROOT_A, &[]).await;
        let refused = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(refused, ExecError::TooManyPending.to_string());
        assert_eq!(s.events(ROOT_A, "order.place").await?, events);
        assert_eq!(s.pending(ROOT_A).await?, MAX_PENDING_PER_ROOT - 1);
        assert_eq!(s.rows(ROOT_A).await?.len(), 2);
        s.db.drop().await
    })
}

#[test]
fn a_system_handler_acts_with_its_owners_groups_as_the_base() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let order = s.place(ROOT_A, &[]).await?;
        // Bruno cannot flag (`review`); the handler, as `auditor`, can.
        s.executor
            .execute::<app::OrderSpin>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderSpinInput {},
            )
            .await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 3, "{report:?} {:?}", s.rows(ROOT_A).await?);
        assert_eq!(s.events(ROOT_A, "order.flag").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_causer_handler_woken_by_the_base_is_born_dead() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "mark_flagged",
            FLAG,
            Authority::Causer,
            leak(vec![order_op("mark")]),
            run_mark,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.executor
            .execute::<app::OrderSpin>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderSpinInput {},
            )
            .await?;
        s.work(ROOT_A).await?;
        let rows = s.rows(ROOT_A).await?;
        let marked = of(&rows, "mark_flagged");
        assert_eq!(marked.len(), 1, "{rows:?}");
        assert_eq!(
            (marked[0].state.as_str(), marked[0].reason.as_str()),
            ("dead", "system_causer")
        );
        assert_eq!(marked[0].attempts, 0);
        // `mark_big` marked once, for Bruno's order; nothing for the base.
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_do_that_never_ends_fails_by_time_without_holding_the_worker() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "forever",
            PROBE,
            Authority::Causer,
            &[],
            run_forever,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.executor
            .execute::<app::OrderProbe>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderProbeInput {},
            )
            .await?;
        let started = Instant::now();
        let report = s.work(ROOT_A).await?;
        let took = started.elapsed();
        RELEASE.store(true, Ordering::SeqCst);
        assert_eq!((report.dead, report.done), (1, 2), "{report:?}");
        assert!(took < worker::DO_TIME_LIMIT * 3, "{took:?}");
        let rows = s.rows(ROOT_A).await?;
        let forever = of(&rows, "forever");
        assert_eq!(
            (forever[0].state.as_str(), forever[0].reason.as_str()),
            ("dead", "do_timeout")
        );
        s.db.drop().await
    })
}

#[test]
fn the_bases_keys_are_refused_to_callers() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let input = app::OrderPlaceInput {
            total: 1,
            shops: Vec::new(),
        };
        let refused = s
            .executor
            .execute_once::<app::OrderPlace>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                None,
                &input,
                Once {
                    key: "aprumo/handler/v1:00",
                    body_hash: [0; 32],
                },
            )
            .await;
        assert!(
            matches!(refused, Err(ExecError::BadIdempotencyKey)),
            "{refused:?}"
        );
        assert_eq!(s.events(ROOT_A, "order.place").await?, 0);
        s.db.drop().await
    })
}

/// The id of `handler`'s row in root A.
async fn row_id(s: &mut Shop, handler: &str) -> Result<u128, Box<dyn Error>> {
    let tx = begin_root(&mut s.app, ROOT_A).await?;
    let id: String = tx
        .query_one(
            "SELECT id::text FROM aprumo.outbox WHERE handler = $1",
            &[&handler],
        )
        .await?
        .try_get(0)?;
    tx.commit().await?;
    Ok(aprumo::wire::parse_uuid(&id).ok_or("bad id")?)
}

#[test]
fn an_admin_retries_a_dead_row_and_only_one_that_can_change() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "mark_flagged",
            FLAG,
            Authority::Causer,
            leak(vec![order_op("mark")]),
            run_mark,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.executor
            .take_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), "clerk", BRUNO)
            .await?;
        s.work(ROOT_A).await?;
        let dead = row_id(&mut s, "mark_big").await?;
        // Only an admin, stepped up.
        let bruno = s
            .executor
            .retry_handler(&mut s.app, ROOT_A, caller(ROOT_A, BRUNO), dead)
            .await;
        assert!(matches!(bruno, Err(ExecError::Denied)), "{bruno:?}");
        let mut stale = caller(ROOT_A, BOSS);
        stale.step_up_at = None;
        let stale = s
            .executor
            .retry_handler(&mut s.app, ROOT_A, stale, dead)
            .await;
        assert!(matches!(stale, Err(ExecError::StepUpRequired)), "{stale:?}");
        // The role back, the row back: it runs.
        s.executor
            .give_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), "clerk", BRUNO)
            .await?;
        s.executor
            .retry_handler(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), dead)
            .await?;
        assert_eq!(s.events(ROOT_A, "aprumo.handler.retry").await?, 1);
        assert_eq!(s.pending(ROOT_A).await?, 1);
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 1, "{report:?}");
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        // Not dead any more: nothing to retry.
        let again = s
            .executor
            .retry_handler(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), dead)
            .await;
        assert!(matches!(again, Err(ExecError::NotFound)), "{again:?}");
        // Born dead (a causer woken by the base): retrying changes nothing.
        s.executor
            .execute::<app::OrderSpin>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderSpinInput {},
            )
            .await?;
        s.work(ROOT_A).await?;
        let born = row_id(&mut s, "mark_flagged").await?;
        let refused = s
            .executor
            .retry_handler(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), born)
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        assert_eq!(s.events(ROOT_A, "aprumo.handler.retry").await?, 1);
        s.db.drop().await
    })
}

/// Dates every key and every `done` row of root A `days` back.
async fn age(s: &mut Shop, days: i32) -> TestResult {
    s.as_app(
        ROOT_A,
        &format!(
            "UPDATE aprumo.idempotency SET at = now() - make_interval(days => {days})
             WHERE root = $1::text::uuid"
        ),
    )
    .await?;
    s.as_app(
        ROOT_A,
        &format!(
            "UPDATE aprumo.outbox SET finished_at = now() - make_interval(days => {days})
             WHERE root = $1::text::uuid AND state = 'done'"
        ),
    )
    .await?;
    Ok(())
}

#[test]
fn finished_rows_and_the_bases_keys_are_kept_for_the_retention() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        // A caller's own key, beside the handler's.
        s.executor
            .execute_once::<app::OrderPlace>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                None,
                &app::OrderPlaceInput {
                    total: 1,
                    shops: Vec::new(),
                },
                Once {
                    key: "k-1",
                    body_hash: [1; 32],
                },
            )
            .await?;
        let mut shredder = s.db.connect_as(Role::Shredder).await?;
        age(&mut s, 2).await?;
        let keys = aprumo_postgres::executor::sweep_idempotency(&mut shredder, ROOT_A).await?;
        assert_eq!(keys, 1, "only the caller's key");
        assert_eq!(worker::sweep_outbox(&mut shredder, ROOT_A).await?, 0);
        age(&mut s, 31).await?;
        let keys = aprumo_postgres::executor::sweep_idempotency(&mut shredder, ROOT_A).await?;
        assert_eq!(keys, 1, "the handler's key");
        assert_eq!(worker::sweep_outbox(&mut shredder, ROOT_A).await?, 2);
        // The rows still pending (the caller's order) stay.
        assert_eq!(s.rows(ROOT_A).await?.len(), 2);
        s.db.drop().await
    })
}

/// One row of root C waits behind 10 000 of root A, in the same partition:
/// the first round runs it, within [`FAIRNESS_CEILING`].
const FAIRNESS_CEILING: Duration = Duration::from_secs(10);

#[test]
#[ignore = "perf: run in release (`--run-ignored only --release`)"]
fn a_full_root_never_starves_another_of_its_partition() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        // 10 000 rows in A: copies of `mark_big`'s, older than C's.
        let copies = MAX_PENDING_PER_ROOT - 2;
        s.as_app(
            ROOT_A,
            &format!(
                "INSERT INTO aprumo.outbox (root, id, event_seq, kind, subject, handler, state,
                                            due_at, depth, authority_snapshot)
                 SELECT root, gen_random_uuid(), event_seq, kind, subject, handler, 'pending',
                        due_at - interval '1 minute', depth, authority_snapshot
                 FROM aprumo.outbox, generate_series(1, {copies})
                 WHERE root = $1::text::uuid AND handler = 'mark_big'"
            ),
        )
        .await?;
        s.as_app(
            ROOT_A,
            &format!(
                "UPDATE aprumo.work_index SET pending = pending + {copies},
                        next_due = now() - interval '1 minute'
                 WHERE root = $1::text::uuid"
            ),
        )
        .await?;
        assert_eq!(s.pending(ROOT_A).await?, MAX_PENDING_PER_ROOT);
        s.place(ROOT_C, &[]).await?;
        let started = Instant::now();
        worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await?;
        let took = started.elapsed();
        let rows = s.rows(ROOT_C).await?;
        assert!(rows.iter().all(|r| r.state == "done"), "{rows:?}");
        eprintln!("round took {took:?}");
        assert!(took < FAIRNESS_CEILING, "{took:?}");
        s.db.drop().await
    })
}
