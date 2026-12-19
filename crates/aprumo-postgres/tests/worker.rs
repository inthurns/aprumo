//! The worker on Postgres 17 (plan 0.3, R1b): the outbox written with the
//! Operation, run by a worker of the root's partition, with the authority
//! the handler declares, and the attacks of the plan. Rows are aged and
//! poisoned through the app role, with `app.root` (`begin_root`), never
//! around the root checks.

mod common;

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use aprumo::decl::{Declarations, EventKind, name_key};
use aprumo::handler::{
    Authority, Calls, Handler, HandlerContext, HandlerMeta, HandlerRun, HandlerStop, KindSource,
    Reference,
};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::{Id, Loaded, Mode, Operation, Origin, PathStep, Target};
use aprumo_postgres::executor::{Caller, ExecError, Executor, IdentityOf, Once};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::worker::{
    self, MAX_ATTEMPTS, MAX_BATCH_PER_ROOT, MAX_HANDLER_DEPTH, MAX_PENDING_PER_ROOT, MIN_LEASE,
    QueryCancel, Report, WorkerError, WorkerSettings,
};
use aprumo_postgres::{TRANSACTION_LIMIT_MS, begin_root};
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
        ops: [place, draft, mark, flag, spin, poke, probe, wipe, attach, cite, deputize],
    }}
    define_link! { Desk: Order -> Shop, member_of, requires: [] }
    // A grant of `sales` on one order (RV-26: gained after the Event, it
    // gives a handler nothing).
    define_link! { Deputy: Order -> Person, grant(sales), requires: [deputize(from)] }

    define_operation! { open on Shop, group: shops, creates: true,
        input: { name: Text max 20 },
    }
    define_operation! { ping on Shop, group: shops,
        apply: |shop, _input| shop.set_name("pinged".to_owned()),
    }
    // Creates and is not sensitive: only `creates` refuses it to a handler.
    define_operation! { draft on Order, group: sales, creates: true,
        input: { total: Int },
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
    // In `see`: a viewer (and an agent) may probe; marking needs `sales`.
    define_operation! { probe on Order, group: see, agents: allow,
        apply: |order, _input| order.set_total(9),
    }
    define_operation! { cite on Order, group: sales,
        input: { about: Id },
        apply: |order, _input| order.set_total(5),
    }
    define_operation! { deputize on Order, group: admin, sensitive: true,
        input: { who: Id },
        uses: { who: input.who => reference + link(Deputy) },
        apply: |_order, _input, who| who.link_deputy(),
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
        links: [Desk, Deputy],
        operations: [shop.open, shop.ping, order.place, order.draft, order.mark, order.flag, order.spin, order.poke, order.probe, order.wipe, order.attach, order.cite, order.deputize],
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
        QueryCancel::new(tokio_postgres::NoTls),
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
    shop_with_policies(declarations, roots, "").await
}

async fn shop_with_policies(
    declarations: Declarations,
    roots: &[RootId],
    policies: &str,
) -> Result<Shop, Box<dyn Error>> {
    shop_on(declarations, app::catalog(), roots, policies).await
}

/// Like [`shop_with_policies`], on a catalog given by hand.
async fn shop_on(
    declarations: Declarations,
    catalog: aprumo::catalog::Catalog,
    roots: &[RootId],
    policies: &str,
) -> Result<Shop, Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let executor = Executor::new(declarations, catalog)?;
    let mut app = db.connect_as(Role::App).await?;
    for root in roots {
        executor
            .create_root(
                &mut app,
                *root,
                policies,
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
        // Bruno signs in: a causer with no identity acts for nobody (M1).
        executor
            .add_identity(
                &mut app,
                *root,
                caller(*root, BOSS),
                Identity {
                    iss: ISSUER,
                    sub: "bruno",
                },
                IdentityOf::Existing(BRUNO),
            )
            .await?;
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
        on: aprumo::handler::On::Event(on),
        source: KindSource::Operation,
        after: None,
        authority,
        calls,
        trusts: &[],
        delivers: &[],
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
                shop: scope.field::<_, _, true>(shop),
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

/// An Object no handler read: a made-up id.
const MADE_UP: u128 = 0xdead_beef;

/// The id of the real `self` (through a throwaway run of `order.mark`).
fn real_self(cx: &HandlerContext<'_>) -> Result<u128, HandlerStop> {
    let tmp = Calls::new();
    cx.enter(&tmp, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("mark") }, _>(0, &o, app::OrderMarkInput {})
    })?;
    tmp.finish()
        .first()
        .map(|c| c.object.0)
        .ok_or(HandlerStop::Guard)
}

/// Asks for `order.mark` on an Object it never read: its own scope over a
/// made-up Object, recording into the run's real `Calls`.
fn run_unread_target(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let fake = [vec![Loaded::new(MADE_UP, BTreeMap::new())]];
    let _ = cx;
    let forged = HandlerContext::new(fake_event(), &fake);
    forged.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("mark") }, _>(0, &o, app::OrderMarkInput {})
    })
}

fn fake_event() -> aprumo::handler::HandlerEvent {
    aprumo::handler::HandlerEvent {
        root: ROOT_A,
        at: aprumo::handler::EventAt::Seq(1),
        kind: aprumo::handler::On::Event(PROBE),
        causer: BRUNO,
    }
}

/// Asks for `order.cite` on its real `self`, citing an Object it never
/// read (a made-up second target).
fn run_unread_input(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let this = real_self(cx)?;
    let fake = [
        vec![Loaded::new(this, BTreeMap::new())],
        vec![Loaded::new(MADE_UP, BTreeMap::new())],
    ];
    let forged = HandlerContext::new(fake_event(), &fake);
    forged.enter(calls, PING_SHOPS_TARGETS, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        let shops = scope.all::<app::Shop, Reference>(1, "shops")?;
        let Some(shop) = shops.iter().next() else {
            return Err(HandlerStop::Guard);
        };
        scope.call::<app::Order, { name_key("cite") }, _>(
            0,
            &o,
            app::OrderCiteInput {
                about: scope.field::<_, _, false>(shop.id()),
            },
        )
    })
}

/// `uses: { o: self => reference, shops: o.links(Desk).to => reference }`.
const PING_SHOPS_TARGETS: &[Target] = <app::ping_shops as Handler>::RUN.targets;

/// Asks for `order.poke`, which the catalog it runs in does not list.
fn run_unlisted(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    run_poke(cx, calls)
}

/// Asks for `order.draft`, an Operation that creates.
fn run_creates(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("draft") }, _>(0, &o, app::OrderDraftInput { total: 1 })
    })
}

/// Asks for `order.mark` once more than a run may.
fn run_too_many(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        for _ in 0..=worker::MAX_EFFECTS_PER_RUN {
            scope.call::<app::Order, { name_key("mark") }, _>(0, &o, app::OrderMarkInput {})?;
        }
        Ok(())
    })
}

/// A `do` that panics.
fn run_panics(_cx: &HandlerContext<'_>, _calls: &Calls) -> Result<(), HandlerStop> {
    std::panic::resume_unwind(Box::new("a handler's own bug"))
}

/// A `guard!` that does not hold.
fn run_guard_false(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| scope.guard(false))
}

/// As its causer, flags the order (`review`).
fn run_flag(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    cx.enter(calls, SELF_REFERENCE, |scope| {
        let o = scope.one::<app::Order, Reference>(0, "o")?;
        scope.call::<app::Order, { name_key("flag") }, _>(0, &o, app::OrderFlagInput {})
    })
}

/// Set once the stuck runs were seen: their threads then end.
static UNSTICK: AtomicBool = AtomicBool::new(false);

/// A `do` that ends only when [`UNSTICK`] says so.
fn run_until_unstuck(_cx: &HandlerContext<'_>, _calls: &Calls) -> Result<(), HandlerStop> {
    while !UNSTICK.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn hand_written_on(
    name: &'static str,
    targets: &'static [Target],
    calls: &'static [(&'static str, &'static str)],
    run: fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>,
) -> HandlerRun {
    HandlerRun {
        meta: meta(name, PROBE, Authority::Causer, calls),
        targets,
        run,
    }
}

/// `self.parent`: from `self`, but not by a structural Link.
const UP_TARGETS: &[Target] = &[Target {
    name: "up",
    type_name: None,
    origin: Origin::SelfObject,
    steps: &[PathStep::Parent],
    modes: &[Mode::Reference],
}];

/// The catalog's declarations without the Runnable of `order.<short>`.
fn without_runnable(declarations: Declarations, short: &str) -> Declarations {
    let mut runnables = declarations.runnables.to_vec();
    for (i, op) in declarations.operations.iter().enumerate() {
        if op.short != short {
            continue;
        }
        if let Some(slot) = runnables.get_mut(i) {
            *slot = None;
        }
    }
    Declarations {
        runnables: leak(runnables),
        ..declarations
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
        // Row-level security itself, not only the worker's own filter: the
        // worker bound to C, asking for A's rows by name, gets none.
        let tx = begin_root(&mut s.worker, ROOT_C).await?;
        for table in ["outbox", "events", "objects"] {
            let n: i64 = tx
                .query_one(
                    &format!("SELECT count(*) FROM aprumo.{table} WHERE root = $1::text::uuid"),
                    &[&uuid(ROOT_A.raw())],
                )
                .await?
                .try_get(0)?;
            assert_eq!(n, 0, "{table}");
        }
        tx.commit().await?;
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
                         WHERE usename = 'aprumo_worker_3' AND wait_event_type = 'Lock'
                           AND datname = current_database()",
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
            QueryCancel::new(tokio_postgres::NoTls),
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

// Refs: plan 0.4 (C2a2), RV4-1: declaring `writes_access` is structural,
// whatever a hand-written `structural` says. The executor refuses any
// `access` write `writes_access` does not cover (tests/executor.rs).
#[test]
fn a_system_call_to_an_operation_declaring_writes_access_dies_structural() -> TestResult {
    run(async {
        // `order.flag` as written by hand: `writes_access` declared,
        // `structural` left empty.
        let flag: &'static aprumo::run::Runnable = Box::leak(Box::new(aprumo::run::Runnable {
            meta: aprumo::decl::OperationMeta {
                writes_access: &["flagged"],
                structural: None,
                ..<app::OrderFlag as Operation>::RUN.meta
            },
            ..<app::OrderFlag as Operation>::RUN
        }));
        let runnables: Vec<Option<&'static aprumo::run::Runnable>> = app::DECLARATIONS
            .runnables
            .iter()
            .map(|r| match r {
                Some(run) if run.meta.name == "order.flag" => Some(flag),
                other => *other,
            })
            .collect();
        let flag_ops: &'static [(&str, &str)] = leak(vec![order_op("flag")]);
        let declarations = Declarations {
            runnables: leak(runnables),
            ..with_handlers(vec![hand_written(
                "flags_access",
                PROBE,
                Authority::System {
                    owner: "auditor",
                    ops: flag_ops,
                },
                flag_ops,
                run_flag,
            )])
        };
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
        s.work(ROOT_A).await?;
        let rows = s.rows(ROOT_A).await?;
        let row = of(&rows, "flags_access");
        assert_eq!(
            (row[0].state.as_str(), row[0].reason.as_str()),
            ("dead", "call_structural")
        );
        assert_eq!(s.events(ROOT_A, "order.flag").await?, 0);
        s.db.drop().await
    })
}

// Refs: plan 0.4 (C2a2), D-0232: an `access` write nobody declared. The
// declarations are edited by hand so that `Order.flagged` is `access` (what
// `define_handler!` would refuse to put in a `system` handler's `ops`):
// `order.flag` declares neither `writes_access` nor `structural`, so it
// passes the worker's check, and the executor refuses its write. The row
// dies `denied`, with no effect. Two guards refuse it: the older one (a
// `system` run acts for its owner role, and no actor acting for another
// writes `access`) and the `writes_access` barrier; either alone keeps the
// row `denied` (mutation: only removing both lets it through, D-0232).
#[test]
fn a_system_call_writing_access_undeclared_dies_denied() -> TestResult {
    run(async {
        let order_type = app::DECLARATIONS
            .types
            .iter()
            .find(|t| t.name == "Order")
            .ok_or("no Order")?;
        let attrs: Vec<aprumo::decl::AttrMeta> = order_type
            .attrs
            .iter()
            .map(|a| aprumo::decl::AttrMeta {
                access: a.access || a.name == "flagged",
                ..*a
            })
            .collect();
        let order_type: &'static aprumo::decl::TypeMeta =
            Box::leak(Box::new(aprumo::decl::TypeMeta {
                attrs: leak(attrs),
                ..*order_type
            }));
        let types: Vec<aprumo::decl::TypeMeta> = app::DECLARATIONS
            .types
            .iter()
            .map(|t| if t.name == "Order" { *order_type } else { *t })
            .collect();
        // Every Operation on `Order` sees the edited type; `order.flag`
        // declares nothing.
        let runnables: Vec<Option<&'static aprumo::run::Runnable>> = app::DECLARATIONS
            .runnables
            .iter()
            .map(|r| {
                let run = (*r)?;
                if run.self_type.name != "Order" {
                    return Some(run);
                }
                let edited: &'static aprumo::run::Runnable =
                    Box::leak(Box::new(aprumo::run::Runnable {
                        self_type: order_type,
                        meta: aprumo::decl::OperationMeta {
                            writes_access: &[],
                            agent_structural: None,
                            structural: None,
                            ..run.meta
                        },
                        ..*run
                    }));
                Some(edited)
            })
            .collect();
        let runnables = leak(runnables);
        let probe = runnables
            .iter()
            .flatten()
            .find(|r| r.meta.name == "order.probe")
            .copied()
            .ok_or("no probe")?;
        let flag_ops: &'static [(&str, &str)] = leak(vec![order_op("flag")]);
        let declarations = Declarations {
            types: leak(types),
            runnables,
            ..with_handlers(vec![hand_written(
                "flags_undeclared",
                PROBE,
                Authority::System {
                    owner: "auditor",
                    ops: flag_ops,
                },
                flag_ops,
                run_flag,
            )])
        };
        let mut catalog = app::catalog();
        for ty in &mut catalog.types {
            if ty.name == "Order" {
                ty.access.push(aprumo::catalog::Attr {
                    name: "flagged",
                    ty: aprumo::catalog::AttrType::Bool,
                });
            }
        }
        let mut s = shop_on(declarations, catalog, &[ROOT_A], "").await?;
        // Seeded: `order.place` runs on the app's own type (`execute` takes
        // the compiled Operation), where `flagged` is not `access`.
        let order = aprumo_postgres::new_id()?;
        let tx = aprumo_postgres::begin_root(&mut s.app, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Order',
                     '{\"total\": \"10\", \"flagged\": false, \"marked\": false}')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(order)],
        )
        .await?;
        tx.commit().await?;
        // `order.probe` over the edited type wakes the handler.
        let call = aprumo_postgres::executor::Call {
            root: ROOT_A,
            caller: caller(ROOT_A, BRUNO),
            this: Some(order),
            run: probe,
            input: aprumo::run::Input::values(&app::OrderProbeInput {})?,
            once: None,
        };
        s.executor.execute_call(&mut s.app, call).await?;
        s.work(ROOT_A).await?;
        let rows = s.rows(ROOT_A).await?;
        let row = of(&rows, "flags_undeclared");
        assert_eq!(
            (row[0].state.as_str(), row[0].reason.as_str()),
            ("dead", "denied")
        );
        assert_eq!(s.events(ROOT_A, "order.flag").await?, 0);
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
        // An admin reads it as born dead: no retry would run it.
        let read = s
            .executor
            .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BOSS))
            .await?;
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(
            (
                read[0].handler.as_str(),
                read[0].reason.as_str(),
                read[0].born_dead
            ),
            ("mark_flagged", "system_causer", true)
        );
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
            .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BRUNO))
            .await;
        assert!(matches!(bruno, Err(ExecError::Denied)), "{bruno:?}");
        let mut stale = caller(ROOT_A, BOSS);
        stale.step_up_at = None;
        let stale = s
            .executor
            .dead_handler_rows(&mut s.app, ROOT_A, stale)
            .await;
        assert!(matches!(stale, Err(ExecError::StepUpRequired)), "{stale:?}");
        let read = s
            .executor
            .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BOSS))
            .await?;
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(
            (
                read[0].id,
                read[0].handler.as_str(),
                read[0].reason.as_str()
            ),
            (dead, "mark_big", "denied")
        );
        assert!(!read[0].born_dead && read[0].event.is_some());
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

/// Bruno probes `order` (as himself).
async fn probe(s: &mut Shop, order: u128) -> TestResult {
    s.executor
        .execute::<app::OrderProbe>(
            &mut s.app,
            ROOT_A,
            caller(ROOT_A, BRUNO),
            Some(order),
            &app::OrderProbeInput {},
        )
        .await?;
    Ok(())
}

/// The (state, reason) of every row of `handler` in root A.
async fn ends(s: &mut Shop, handler: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    Ok(of(&s.rows(ROOT_A).await?, handler)
        .into_iter()
        .map(|r| (r.state.clone(), r.reason.clone()))
        .collect())
}

fn dead(reason: &str) -> (String, String) {
    ("dead".to_owned(), reason.to_owned())
}

fn skipped(reason: &str) -> (String, String) {
    ("skipped".to_owned(), reason.to_owned())
}

#[test]
fn more_hand_written_runs_die_with_their_precise_reason() -> TestResult {
    run(async {
        let attach_targets = <app::OrderAttach as Operation>::RUN.targets;
        let declarations = without_runnable(
            with_handlers(vec![
                hand_written(
                    "unlisted",
                    PROBE,
                    Authority::Causer,
                    leak(vec![order_op("poke")]),
                    run_unlisted,
                ),
                hand_written(
                    "creates",
                    PROBE,
                    Authority::Causer,
                    leak(vec![order_op("draft")]),
                    run_creates,
                ),
                hand_written(
                    "unread_target",
                    PROBE,
                    Authority::Causer,
                    leak(vec![order_op("mark")]),
                    run_unread_target,
                ),
                hand_written(
                    "unread_input",
                    PROBE,
                    Authority::Causer,
                    leak(vec![order_op("cite")]),
                    run_unread_input,
                ),
                hand_written(
                    "too_many",
                    PROBE,
                    Authority::Causer,
                    leak(vec![order_op("mark")]),
                    run_too_many,
                ),
                hand_written_on("shape", attach_targets, &[], run_guard_false),
                hand_written_on("shape_up", UP_TARGETS, &[], run_guard_false),
                hand_written("panics", PROBE, Authority::Causer, &[], run_panics),
            ]),
            "poke",
        );
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        probe(&mut s, order).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.dead, 8, "{report:?} {:?}", s.rows(ROOT_A).await?);
        for (handler, reason) in [
            ("unlisted", "call_unlisted"),
            ("creates", "call_creates"),
            ("unread_target", "call_target"),
            ("unread_input", "call_input"),
            ("too_many", "too_many_effects"),
            ("shape", "target_shape"),
            ("shape_up", "target_shape"),
            ("panics", "do_panicked"),
        ] {
            assert_eq!(ends(&mut s, handler).await?, [dead(reason)], "{handler}");
        }
        // Only `mark_big`'s own effect.
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        for kind in ["order.cite", "order.poke", "order.draft"] {
            assert_eq!(s.events(ROOT_A, kind).await?, 0, "{kind}");
        }
        assert_eq!(s.events(ROOT_A, "order.place").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_grant_gained_after_the_event_gives_the_handler_nothing() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "mark_probed",
            PROBE,
            Authority::Causer,
            leak(vec![order_op("mark")]),
            run_mark,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        // Bruno only sees orders when he probes; the grant comes after.
        s.executor
            .take_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), "clerk", BRUNO)
            .await?;
        probe(&mut s, order).await?;
        s.executor
            .execute::<app::OrderDeputize>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BOSS),
                Some(order),
                &app::OrderDeputizeInput { who: Id(BRUNO.id) },
            )
            .await?;
        s.work(ROOT_A).await?;
        assert_eq!(ends(&mut s, "mark_probed").await?, [dead("denied")]);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        // The grant itself works: Bruno marks the order directly.
        s.executor
            .execute::<app::OrderMark>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderMarkInput {},
            )
            .await?;
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 2);
        s.db.drop().await
    })
}

#[test]
fn a_role_gained_after_the_event_gives_the_handler_nothing() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "flag_probed",
            PROBE,
            Authority::Causer,
            leak(vec![order_op("flag")]),
            run_flag,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        probe(&mut s, order).await?;
        // `auditor` (review) after the Event: outside the snapshot.
        s.executor
            .give_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), "auditor", BRUNO)
            .await?;
        s.work(ROOT_A).await?;
        assert_eq!(ends(&mut s, "flag_probed").await?, [dead("denied")]);
        assert_eq!(s.events(ROOT_A, "order.flag").await?, 0);
        // The role itself works: Bruno flags directly.
        s.executor
            .execute::<app::OrderFlag>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderFlagInput {},
            )
            .await?;
        assert_eq!(s.events(ROOT_A, "order.flag").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_changed_delegation_kills_an_agents_row() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "mark_probed",
            PROBE,
            Authority::Causer,
            leak(vec![order_op("mark")]),
            run_mark,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        // Bruno signs in (the shop gave him an identity): he may have agents.
        let (_, agent) = s
            .executor
            .add_identity(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BOSS),
                Identity {
                    iss: ISSUER,
                    sub: "bruno-agent",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let until = SystemTime::now() + Duration::from_secs(3600);
        s.executor
            .delegate(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                agent,
                &["see"],
                until,
            )
            .await?;
        let as_agent = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Person(BRUNO.id)),
            },
            step_up_at: None,
        };
        s.executor
            .execute::<app::OrderProbe>(
                &mut s.app,
                ROOT_A,
                as_agent,
                Some(order),
                &app::OrderProbeInput {},
            )
            .await?;
        // Bruno widens the delegation after the Event.
        s.executor
            .delegate(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                agent,
                &["see", "sales"],
                until,
            )
            .await?;
        s.work(ROOT_A).await?;
        assert_eq!(
            ends(&mut s, "mark_probed").await?,
            [dead("delegation_changed")]
        );
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_missing_or_unreadable_target_or_a_false_guard_skips_the_row() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![
            hand_written("guarded", PROBE, Authority::Causer, &[], run_guard_false),
            hand_written(
                "mark_probed",
                PROBE,
                Authority::Causer,
                leak(vec![order_op("mark")]),
                run_mark,
            ),
        ]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        // A guard that does not hold.
        probe(&mut s, order).await?;
        s.work(ROOT_A).await?;
        assert_eq!(ends(&mut s, "guarded").await?, [skipped("guard")]);
        assert_eq!(
            ends(&mut s, "mark_probed").await?,
            [("done".to_owned(), String::new())]
        );
        // A target gone (the base deletes nothing yet: the row points at
        // an id no Object has).
        probe(&mut s, order).await?;
        s.as_app(
            ROOT_A,
            &format!(
                "UPDATE aprumo.outbox SET subject = '{}'::uuid
                 WHERE root = $1::text::uuid AND state = 'pending' AND handler = 'mark_probed'",
                uuid(MADE_UP)
            ),
        )
        .await?;
        s.work(ROOT_A).await?;
        let marked = ends(&mut s, "mark_probed").await?;
        assert!(marked.contains(&skipped("target_missing")), "{marked:?}");
        // A target the causer can no longer see.
        probe(&mut s, order).await?;
        for role in ["clerk", "viewer"] {
            s.executor
                .take_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), role, BRUNO)
                .await?;
        }
        s.work(ROOT_A).await?;
        let marked = ends(&mut s, "mark_probed").await?;
        assert!(marked.contains(&skipped("target_unreadable")), "{marked:?}");
        let guarded = ends(&mut s, "guarded").await?;
        assert!(
            guarded.contains(&skipped("target_unreadable")),
            "{guarded:?}"
        );
        assert_eq!(s.events(ROOT_A, "aprumo.handler.skipped").await?, 5);
        assert_eq!(s.events(ROOT_A, "aprumo.handler.dead").await?, 0);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 2);
        s.db.drop().await
    })
}

#[test]
fn a_system_handler_has_only_its_owners_groups() -> TestResult {
    run(async {
        let flag: &'static [(&str, &str)] = leak(vec![order_op("flag")]);
        let declarations = with_handlers(vec![hand_written(
            "viewer_flags",
            PROBE,
            Authority::System {
                owner: "viewer",
                ops: flag,
            },
            flag,
            run_flag,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        probe(&mut s, order).await?;
        s.work(ROOT_A).await?;
        assert_eq!(ends(&mut s, "viewer_flags").await?, [dead("denied")]);
        assert_eq!(s.events(ROOT_A, "order.flag").await?, 0);
        s.db.drop().await
    })
}

#[test]
fn a_root_policy_tells_a_handler_run_from_a_direct_call() -> TestResult {
    run(async {
        let policies = r#"forbid(principal, action == Aprumo::Action::"order.mark", resource) when { context.via == "handler" };"#;
        let mut s = shop_with_policies(app::DECLARATIONS, &[ROOT_A], policies).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        assert_eq!(ends(&mut s, "mark_big").await?, [dead("not_found")]);
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 0);
        // The same Operation, called directly: `via` is `direct`.
        s.executor
            .execute::<app::OrderMark>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderMarkInput {},
            )
            .await?;
        assert_eq!(s.events(ROOT_A, "order.mark").await?, 1);
        s.db.drop().await
    })
}

#[test]
fn a_direct_policy_on_via_holds_for_direct_calls_only() -> TestResult {
    run(async {
        let policies = r#"forbid(principal, action == Aprumo::Action::"order.mark", resource) when { context.via == "direct" };"#;
        let mut s = shop_with_policies(app::DECLARATIONS, &[ROOT_A], policies).await?;
        let order = s.place(ROOT_A, &[]).await?;
        let direct = s
            .executor
            .execute::<app::OrderMark>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                Some(order),
                &app::OrderMarkInput {},
            )
            .await;
        // A refused `self` reads as missing (design §12).
        assert!(matches!(direct, Err(ExecError::NotFound)), "{direct:?}");
        s.work(ROOT_A).await?;
        assert_eq!(
            ends(&mut s, "mark_big").await?,
            [("done".to_owned(), String::new())]
        );
        s.db.drop().await
    })
}

#[test]
fn a_handlers_effect_names_its_handler_and_its_cause() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let placed: i64 = tx
            .query_one(
                "SELECT seq FROM aprumo.events WHERE kind = 'order.place'",
                &[],
            )
            .await?
            .try_get(0)?;
        let rows = tx
            .query(
                "SELECT v.field, convert_from(v.value, 'UTF8') FROM aprumo.event_values v
                 JOIN aprumo.events e ON e.root = v.root AND e.seq = v.seq
                 WHERE e.kind = 'order.mark' AND v.field LIKE 'aprumo.%' ORDER BY v.field",
                &[],
            )
            .await?;
        tx.commit().await?;
        let fields: Vec<(String, String)> = rows
            .iter()
            .map(|r| Ok((r.try_get(0)?, r.try_get(1)?)))
            .collect::<Result<_, tokio_postgres::Error>>()?;
        assert_eq!(
            fields,
            [
                ("aprumo.cause".to_owned(), placed.to_string()),
                ("aprumo.handler".to_owned(), "mark_big".to_owned()),
            ]
        );
        s.db.drop().await
    })
}

// `worker::MAX_STUCK_RUNS` counts per process (the stuck threads are the
// process's): this test runs alone in its process under `cargo nextest`
// (the verification of `CLAUDE.md`). Under `cargo test`, which runs the
// tests of a file in one process, the other tests of this file could see
// `TooManyStuck` while it runs (0.3 R5, D-0099).
#[test]
fn too_many_stuck_runs_stop_the_worker_and_kill_no_other_row() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "stuck",
            PROBE,
            Authority::Causer,
            &[],
            run_until_unstuck,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A, ROOT_C]).await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.work(ROOT_A).await?;
        for _ in 0..worker::MAX_STUCK_RUNS {
            probe(&mut s, order).await?;
        }
        s.place(ROOT_C, &[]).await?;
        let stopped = s.work(ROOT_A).await;
        let text = stopped.err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(text, WorkerError::TooManyStuck.to_string());
        let stuck = ends(&mut s, "stuck").await?;
        assert_eq!(stuck, vec![dead("do_timeout"); worker::MAX_STUCK_RUNS]);
        // Another root of the partition: nothing leased, nothing killed.
        let other = s.work(ROOT_C).await;
        assert!(other.is_err(), "{other:?}");
        let rows = s.rows(ROOT_C).await?;
        assert!(
            rows.iter().all(|r| r.state == "pending" && r.attempts == 0),
            "{rows:?}"
        );
        // Once the stuck runs end, the worker goes on.
        UNSTICK.store(true, Ordering::SeqCst);
        let mut report = None;
        for _ in 0..100 {
            if let Ok(done) = s.work(ROOT_C).await {
                report = Some(done);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(report.map(|r| r.done), Some(2));
        s.db.drop().await
    })
}

#[test]
fn a_malformed_row_dies_alone() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let order = s.place(ROOT_A, &[]).await?;
        // A `Tick`'s row (no Event) for `mark_big`, which listens to an
        // Event, due first.
        s.as_app(
            ROOT_A,
            &format!(
                "INSERT INTO aprumo.outbox (root, id, tick_at, kind, subject, handler, state,
                                            due_at, depth)
                 VALUES ($1::text::uuid, gen_random_uuid(), now(), 'tick', '{}'::uuid,
                         'mark_big', 'pending', now() - interval '1 hour', 1)",
                uuid(order)
            ),
        )
        .await?;
        s.as_app(
            ROOT_A,
            "UPDATE aprumo.work_index SET pending = pending + 1 WHERE root = $1::text::uuid",
        )
        .await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!((report.dead, report.done), (1, 2), "{report:?}");
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let reason: String = tx
            .query_one(
                "SELECT reason FROM aprumo.outbox WHERE tick_at IS NOT NULL",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(reason, "malformed_row");
        assert_eq!(s.pending(ROOT_A).await?, 0);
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

/// Bruno's `mark_big` row dies (`denied`), retriable; then `born` rows
/// born dead, newer, are put next to it by the app (as a flood of rows
/// born dead would). Returns the retriable row.
async fn dead_under_a_flood(s: &mut Shop, born: i64) -> Result<u128, Box<dyn Error>> {
    let order = s.place(ROOT_A, &[]).await?;
    let _ = order;
    s.executor
        .take_role(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), "clerk", BRUNO)
        .await?;
    s.work(ROOT_A).await?;
    let dead = row_id(s, "mark_big").await?;
    let tx = begin_root(&mut s.app, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.outbox (root, id, event_seq, kind, subject, handler, state, attempts,
                                    due_at, depth, reason, finished_at)
         SELECT root, gen_random_uuid(), event_seq, kind, subject, handler, 'dead', 0,
                due_at, depth, 'too_deep', finished_at + n * interval '1 second'
         FROM aprumo.outbox, generate_series(1, $2::bigint) AS n
         WHERE id = $1::text::uuid",
        &[&uuid(dead), &born],
    )
    .await?;
    tx.commit().await?;
    Ok(dead)
}

#[test]
fn rows_born_dead_never_hide_one_that_can_be_retried() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "mark_flagged",
            FLAG,
            Authority::Causer,
            leak(vec![order_op("mark")]),
            run_mark,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        let dead = dead_under_a_flood(&mut s, executor_max_dead_rows()).await?;
        let first = s
            .executor
            .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BOSS))
            .await?;
        assert_eq!(first.len() as i64, executor_max_dead_rows());
        assert!(first.iter().all(|r| r.born_dead), "{first:?}");
        // The next page, from the last row read, has the retriable one.
        let last = first.last().ok_or("no rows")?;
        let next = s
            .executor
            .dead_handler_rows_after(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), last.cursor())
            .await?;
        assert_eq!(next.len(), 1, "{next:?}");
        assert_eq!((next[0].id, next[0].born_dead), (dead, false));
        // Nothing past it, and nothing read twice.
        let after = s
            .executor
            .dead_handler_rows_after(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), next[0].cursor())
            .await?;
        assert!(after.is_empty(), "{after:?}");
        assert!(first.iter().all(|r| r.id != dead));
        // The same gate as the first page.
        let bruno = s
            .executor
            .dead_handler_rows_after(&mut s.app, ROOT_A, caller(ROOT_A, BRUNO), last.cursor())
            .await;
        assert!(matches!(bruno, Err(ExecError::Denied)), "{bruno:?}");
        s.db.drop().await
    })
}

fn executor_max_dead_rows() -> i64 {
    aprumo_postgres::executor::MAX_DEAD_ROWS
}

#[test]
fn reading_the_dead_rows_does_not_stop_the_roots_operations() -> TestResult {
    run(async {
        let declarations = with_handlers(vec![hand_written(
            "mark_flagged",
            FLAG,
            Authority::Causer,
            leak(vec![order_op("mark")]),
            run_mark,
        )]);
        let mut s = shop_with(declarations, &[ROOT_A]).await?;
        dead_under_a_flood(&mut s, 0).await?;
        // An Operation of the root holds the membership lock, shared, as
        // every Operation does while it runs.
        let mut other = s.db.connect_as(Role::App).await?;
        let tx = begin_root(&mut other, ROOT_A).await?;
        aprumo_postgres::roles::lock_memberships(&tx, ROOT_A, false).await?;
        // Reading the dead rows takes it shared too: it does not wait.
        let read = tokio::time::timeout(
            Duration::from_secs(2),
            s.executor
                .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BOSS)),
        )
        .await;
        assert!(
            matches!(read, Ok(Ok(ref rows)) if rows.len() == 1),
            "{read:?}"
        );
        tx.commit().await?;
        s.db.drop().await
    })
}

#[test]
fn a_malformed_row_is_born_dead_for_the_admin() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let order = s.place(ROOT_A, &[]).await?;
        s.as_app(
            ROOT_A,
            &format!(
                "INSERT INTO aprumo.outbox (root, id, tick_at, kind, subject, handler, state,
                                            due_at, depth)
                 VALUES ($1::text::uuid, gen_random_uuid(), now(), 'tick', '{}'::uuid,
                         'mark_big', 'pending', now() - interval '1 hour', 1)",
                uuid(order)
            ),
        )
        .await?;
        s.as_app(
            ROOT_A,
            "UPDATE aprumo.work_index SET pending = pending + 1 WHERE root = $1::text::uuid",
        )
        .await?;
        s.work(ROOT_A).await?;
        let read = s
            .executor
            .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BOSS))
            .await?;
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(
            (read[0].reason.as_str(), read[0].born_dead),
            ("malformed_row", true)
        );
        // A retry would run it as malformed again: refused.
        let retried = s
            .executor
            .retry_handler(&mut s.app, ROOT_A, caller(ROOT_A, BOSS), read[0].id)
            .await;
        assert!(matches!(retried, Err(ExecError::Conflict)), "{retried:?}");
        s.db.drop().await
    })
}

/// A root whose row of the worker's index stays locked (by its own users'
/// Operations, or anything else) never stops the round of its partition
/// (isolation 1 of the final review): the round moves on to root C, of
/// the same partition, and runs its rows. Held here by a superuser
/// session, which no time limit ends (row-level security does not apply
/// to it; `FOR UPDATE` writes nothing).
#[test]
fn a_root_held_locked_never_stops_its_partitions_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let mut admin = s.db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.work_index WHERE root = $1::text::uuid FOR UPDATE",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let started = Instant::now();
        let round = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await;
        let took = started.elapsed();
        hold.rollback().await?;
        let round = round.map_err(|e| format!("the round stopped: {e}"))?;
        let rows = s.rows(ROOT_C).await?;
        assert!(!rows.is_empty());
        assert!(
            rows.iter().all(|r| r.state == "done"),
            "C was not served: {rows:?} ({round:?})"
        );
        // A waits for a later round: nothing of it ran.
        let rows = s.rows(ROOT_A).await?;
        assert!(rows.iter().all(|r| r.state == "pending"), "{rows:?}");
        // ...and the round says so, in a counter of its own.
        assert_eq!(round.failed_roots, 1, "{round:?}");
        // ...and which, and why (a code, never a value).
        assert_eq!(round.failed, [(ROOT_A, "55P03".to_owned())]);
        // It gave up on A's lock well before a transaction's limit: the
        // round does not wait out the limit on a root it cannot take.
        let limit = Duration::from_millis(u64::try_from(TRANSACTION_LIMIT_MS)?);
        assert!(took < limit, "the round took {took:?}");
        s.db.drop().await
    })
}

/// A root whose Objects stay locked longer than a transaction's limit (its
/// users' concurrent Operations on one Object, a handler that gives a
/// role) never stops the round of its partition (isolation 1, round 1 of
/// the review of PR #35): the run of A gives up on the lock well before
/// the limit, keeps the session open, and the round runs root C, of the
/// same partition. Held here by a superuser session.
#[test]
fn a_root_whose_objects_are_held_never_stops_its_partitions_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        for _ in 0..4 {
            s.place(ROOT_A, &[]).await?;
        }
        s.place(ROOT_C, &[]).await?;
        let mut admin = s.db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE root = $1::text::uuid FOR UPDATE",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let started = Instant::now();
        let round = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await;
        let took = started.elapsed();
        hold.rollback().await?;
        let round = round.map_err(|e| format!("the round stopped after {took:?}: {e}"))?;
        assert!(!s.worker.is_closed(), "a root closed the worker's session");
        let rows = s.rows(ROOT_C).await?;
        assert!(!rows.is_empty());
        assert!(
            rows.iter().all(|r| r.state == "done"),
            "C was not served: {rows:?} ({round:?})"
        );
        let rows = s.rows(ROOT_A).await?;
        assert!(rows.iter().all(|r| r.state == "pending"), "{rows:?}");
        // A's first row gave up on the lock and went back; the rest of A's
        // batch waits for a later round instead of waiting again.
        assert_eq!(round.retried, 1, "{round:?}");
        let limit = Duration::from_millis(u64::try_from(TRANSACTION_LIMIT_MS)?);
        assert!(took < limit, "the round took {took:?}");
        s.db.drop().await
    })
}

/// A worker login that can switch to `aprumo_app` is the worker's fault,
/// not a root's: the round ends with the culprit named, even with roots
/// due (DX I-1, round 1 of the review of PR #35). Changes the cluster's
/// role `aprumo_worker_3`: runs alone under nextest (`.config/nextest.toml`).
#[test]
fn a_round_ends_on_an_unsafe_worker_login_and_names_why() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let admin = s.db.connect_as(Role::Admin).await?;
        let login = worker::worker_role(PARTITION);
        admin
            .batch_execute(&format!(
                "GRANT aprumo_app TO {login} WITH INHERIT FALSE, SET TRUE"
            ))
            .await?;
        // With no root due (checked at the start of the round), then with
        // one.
        let idle = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await;
        let placed = s.place(ROOT_A, &[]).await;
        let round = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await;
        admin
            .batch_execute(&format!("REVOKE aprumo_app FROM {login}"))
            .await?;
        placed?;
        for round in [idle, round] {
            let named = match &round {
                Err(WorkerError::Storage(aprumo_postgres::Error::UnsafeSession {
                    reason: aprumo_postgres::UnsafeReason::PrivilegedLogin { via, .. },
                })) => via.iter().any(|v| v == "can switch to aprumo_app"),
                _ => false,
            };
            assert!(named, "{round:?}");
        }
        s.db.drop().await
    })
}

/// A connection really lost ends the round with the error: the roots after
/// it are not counted as failed one by one (round 1 of the review of PR
/// #35). The worker's backend is ended while it waits on root A's row of
/// the index.
#[test]
fn a_lost_connection_ends_the_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let pid: i32 = s
            .worker
            .query_one("SELECT pg_backend_pid()", &[])
            .await?
            .try_get(0)?;
        let mut admin = s.db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.work_index WHERE root = $1::text::uuid FOR UPDATE",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let killer = s.db.connect_as(Role::Admin).await?;
        let settings = settings(PARTITION)?;
        let (round, killed) = tokio::join!(
            worker::run_round(&mut s.worker, &s.executor, &settings),
            async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                killer
                    .execute("SELECT pg_terminate_backend($1)", &[&pid])
                    .await
            }
        );
        hold.rollback().await?;
        killed?;
        assert!(round.is_err(), "{round:?}");
        s.db.drop().await
    })
}

/// A root whose outbox rows someone holds never stops the round either:
/// the lease passes over a held row (round 1 of the review of PR #35).
#[test]
fn a_root_whose_outbox_rows_are_held_never_stops_its_partitions_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let mut admin = s.db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.outbox WHERE root = $1::text::uuid FOR UPDATE",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let started = Instant::now();
        let round = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await;
        let took = started.elapsed();
        hold.rollback().await?;
        let round = round.map_err(|e| format!("the round stopped after {took:?}: {e}"))?;
        let rows = s.rows(ROOT_C).await?;
        assert!(!rows.is_empty());
        assert!(
            rows.iter().all(|r| r.state == "done"),
            "C was not served: {rows:?} ({round:?})"
        );
        let limit = Duration::from_millis(u64::try_from(TRANSACTION_LIMIT_MS)?);
        assert!(took < limit, "the round took {took:?}");
        s.db.drop().await
    })
}

/// Giving a row back after a transient failure waits for its outbox row
/// only so long: held by someone from the moment the work transaction let
/// it go, it never makes the round wait out a transaction's limit (round
/// 1 of the review of PR #35; found by a mutation of `release`). A's
/// Objects are held, so its run gives up; meanwhile a second session
/// takes A's outbox row as soon as the run lets it go.
#[test]
fn giving_a_row_back_never_stops_its_partitions_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let mut objects = s.db.connect_as(Role::Admin).await?;
        let hold = objects.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE root = $1::text::uuid FOR UPDATE",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let mut rows_of_a = s.db.connect_as(Role::Admin).await?;
        let settings = settings(PARTITION)?;
        let started = Instant::now();
        let (round, held) = tokio::join!(
            async {
                let round = worker::run_round(&mut s.worker, &s.executor, &settings).await;
                (round, started.elapsed())
            },
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let tx = rows_of_a.transaction().await?;
                // Waits for the run to let A's row go, then keeps it.
                tx.execute(
                    "SELECT 1 FROM aprumo.outbox WHERE root = $1::text::uuid FOR UPDATE",
                    &[&uuid(ROOT_A.raw())],
                )
                .await?;
                tokio::time::sleep(Duration::from_millis(
                    u64::try_from(TRANSACTION_LIMIT_MS)? + 1_000,
                ))
                .await;
                tx.rollback().await?;
                Ok::<(), Box<dyn std::error::Error>>(())
            }
        );
        hold.rollback().await?;
        held?;
        let (round, took) = round;
        let round = round.map_err(|e| format!("the round stopped after {took:?}: {e}"))?;
        let rows = s.rows(ROOT_C).await?;
        assert!(
            !rows.is_empty() && rows.iter().all(|r| r.state == "done"),
            "C was not served: {rows:?} ({round:?})"
        );
        let limit = Duration::from_millis(u64::try_from(TRANSACTION_LIMIT_MS)?);
        assert!(took < limit, "the round took {took:?}");
        s.db.drop().await
    })
}

/// Ends, every 25 ms, the sessions that hold what a worker of [`PARTITION`]
/// waits for, once they have held it `after`; stops when `done` is set.
/// How many it ended.
async fn end_holders_after(
    monitor: Client,
    after: Duration,
    done: &AtomicBool,
) -> Result<u32, Box<dyn Error>> {
    let mut seen: BTreeMap<i32, Instant> = BTreeMap::new();
    let mut ended = 0;
    while !done.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let rows = monitor
            .query(
                "SELECT b FROM pg_stat_activity a, unnest(pg_blocking_pids(a.pid)) b
                 WHERE a.usename = $1 AND a.wait_event_type = 'Lock'
                   AND a.datname = current_database()",
                &[&worker::worker_role(PARTITION)],
            )
            .await?;
        for row in rows {
            let pid: i32 = row.try_get(0)?;
            let since = *seen.entry(pid).or_insert_with(Instant::now);
            if since.elapsed() < after {
                continue;
            }
            monitor
                .execute("SELECT pg_terminate_backend($1)", &[&pid])
                .await?;
            ended += 1;
        }
    }
    Ok(ended)
}

/// Lock waits each under [`worker::ROW_LOCK_TIMEOUT`] never add up to a
/// transaction's limit, whose end closes the worker's session (round 2
/// of the review of PR #35, reviewer's probe): a handler with one `op!`
/// per shop of an order, ten shops each held by a session of its own for
/// 0.9 s. The row gives up at its deadline, keeps the session open, and
/// the round serves root C.
#[test]
fn lock_waits_that_add_up_past_the_limit_never_stop_the_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        let mut shops = Vec::new();
        for i in 0..10 {
            shops.push(s.open_shop(ROOT_A, &format!("s{i}")).await?);
        }
        s.place(ROOT_A, &shops).await?;
        s.place(ROOT_C, &[]).await?;
        let mut holders = Vec::new();
        for shop in &shops {
            let holder = s.db.connect_as(Role::Admin).await?;
            holder
                .batch_execute(&format!(
                    "BEGIN; SELECT 1 FROM aprumo.objects WHERE root = '{}' AND id = '{}' FOR UPDATE",
                    uuid(ROOT_A.raw()),
                    uuid(*shop)
                ))
                .await?;
            holders.push(holder);
        }
        let monitor = s.db.connect_as(Role::Admin).await?;
        let done = AtomicBool::new(false);
        let settings = settings(PARTITION)?;
        let started = Instant::now();
        let (round, ended) = tokio::join!(
            async {
                let round = worker::run_round(&mut s.worker, &s.executor, &settings).await;
                done.store(true, Ordering::SeqCst);
                (round, started.elapsed())
            },
            end_holders_after(monitor, Duration::from_millis(900), &done)
        );
        drop(holders);
        ended?;
        let (round, took) = round;
        let round = round.map_err(|e| format!("the round stopped after {took:?}: {e}"))?;
        assert!(!s.worker.is_closed(), "a root closed the worker's session");
        let rows = s.rows(ROOT_C).await?;
        assert!(
            !rows.is_empty() && rows.iter().all(|r| r.state == "done"),
            "C was not served: {rows:?} ({round:?})"
        );
        // A's row went back, to wait for its due time.
        let rows = s.rows(ROOT_A).await?;
        let ping = of(&rows, "ping_shops");
        assert_eq!(ping[0].state, "pending", "{rows:?}");
        assert_eq!(round.retried, 1, "{round:?}");
        let limit = Duration::from_millis(u64::try_from(TRANSACTION_LIMIT_MS)?);
        assert!(took < limit, "the round took {took:?}");
        s.db.drop().await
    })
}

/// A row whose own work (no one's lock: a statement that runs long) passes
/// its deadline is cancelled and given back before a transaction's limit:
/// the session stays open and the round serves root C (round 2 of the
/// review of PR #35). The long statement is a trigger an admin put on A's
/// Objects.
#[test]
fn a_rows_own_work_past_its_deadline_never_stops_the_round() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let admin = s.db.connect_as(Role::Admin).await?;
        let sleep_ms = TRANSACTION_LIMIT_MS + 1_000;
        admin
            .batch_execute(&format!(
                "CREATE FUNCTION public.slow_update() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN PERFORM pg_sleep({sleep_ms} / 1000.0); RETURN NEW; END $$;
                 CREATE TRIGGER slow_update BEFORE UPDATE ON aprumo.objects FOR EACH ROW
                 WHEN (NEW.root = '{}') EXECUTE FUNCTION public.slow_update();",
                uuid(ROOT_A.raw())
            ))
            .await?;
        let started = Instant::now();
        let round = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await;
        let took = started.elapsed();
        admin
            .batch_execute(
                "DROP TRIGGER slow_update ON aprumo.objects; DROP FUNCTION public.slow_update()",
            )
            .await?;
        let round = round.map_err(|e| format!("the round stopped after {took:?}: {e}"))?;
        assert!(!s.worker.is_closed(), "a root closed the worker's session");
        let rows = s.rows(ROOT_C).await?;
        assert!(
            !rows.is_empty() && rows.iter().all(|r| r.state == "done"),
            "C was not served: {rows:?} ({round:?})"
        );
        let rows = s.rows(ROOT_A).await?;
        assert!(rows.iter().all(|r| r.state == "pending"), "{rows:?}");
        assert_eq!(round.retried, 1, "{round:?}");
        let limit = Duration::from_millis(u64::try_from(TRANSACTION_LIMIT_MS)?);
        assert!(took < limit, "the round took {took:?}");
        s.db.drop().await
    })
}

/// A root during whose row the connection is lost is not the first root
/// of the next round (round 2 of the review of PR #35): a restarted
/// worker serves the partition's other roots before it, so a root that
/// keeps losing the connection never stops the others. Here every wait of
/// the worker for a lock on A's Objects ends its session.
#[test]
fn a_root_that_lost_the_connection_is_not_first_again() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        for _ in 0..4 {
            s.place(ROOT_A, &[]).await?;
        }
        s.place(ROOT_C, &[]).await?;
        let mut admin = s.db.connect_as(Role::Admin).await?;
        let hold = admin.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE root = $1::text::uuid FOR UPDATE",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let killer = s.db.connect_as(Role::Admin).await?;
        let done = AtomicBool::new(false);
        let settings = settings(PARTITION)?;
        let kill_waiting_workers = async {
            while !done.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(25)).await;
                killer
                    .execute(
                        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                         WHERE usename = $1 AND wait_event_type = 'Lock'
                           AND datname = current_database()",
                        &[&worker::worker_role(PARTITION)],
                    )
                    .await?;
            }
            Ok::<(), Box<dyn Error>>(())
        };
        let rounds = async {
            // The first round loses the connection on A, its oldest root.
            let first = worker::run_round(&mut s.worker, &s.executor, &settings).await;
            // A restarted worker.
            let second = match s.db.connect_as(Role::Worker(PARTITION)).await {
                Ok(mut again) => Ok(worker::run_round(&mut again, &s.executor, &settings).await),
                Err(error) => Err(error),
            };
            done.store(true, Ordering::SeqCst);
            Ok::<_, Box<dyn Error>>((first, second?))
        };
        let (rounds, killed) = tokio::join!(rounds, kill_waiting_workers);
        hold.rollback().await?;
        killed?;
        let (first, second) = rounds?;
        assert!(first.is_err(), "{first:?}");
        let rows = s.rows(ROOT_C).await?;
        assert!(
            !rows.is_empty() && rows.iter().all(|r| r.state == "done"),
            "C was not served before A: {rows:?} ({second:?})"
        );
        s.db.drop().await
    })
}

/// A root whose rows ended is not kept last: only a row still in work
/// (the connection lost during it) puts its root after the others (round
/// 2 of the review of PR #35; found by a mutation of the end of a row).
/// A, worked to the end, then due before C, is served before C.
#[test]
fn a_root_whose_rows_ended_is_not_kept_last() -> TestResult {
    run(async {
        let mut s = shop_with(app::DECLARATIONS, &[ROOT_A, ROOT_C]).await?;
        s.place(ROOT_A, &[]).await?;
        let first = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await?;
        assert!(first.done > 0 && first.failed.is_empty(), "{first:?}");
        s.place(ROOT_A, &[]).await?;
        s.place(ROOT_C, &[]).await?;
        let second = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await?;
        assert!(second.failed.is_empty(), "{second:?}");
        let ended = "SELECT (extract(epoch FROM max(finished_at)) * 1000000)::bigint,
                            (extract(epoch FROM min(finished_at)) * 1000000)::bigint
                     FROM aprumo.outbox WHERE state = 'done'";
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let a: i64 = tx.query_one(ended, &[]).await?.try_get(0)?;
        tx.commit().await?;
        let tx = begin_root(&mut s.app, ROOT_C).await?;
        let c: i64 = tx.query_one(ended, &[]).await?.try_get(1)?;
        tx.commit().await?;
        assert!(a < c, "A ended at {a}, after C began at {c}");
        s.db.drop().await
    })
}

/// A TLS connector that never connects: a cancel through it is never sent.
#[derive(Clone)]
struct NoConnector;

impl tokio_postgres::tls::MakeTlsConnect<tokio_postgres::Socket> for NoConnector {
    type Stream = tokio_postgres::tls::NoTlsStream;
    type TlsConnect = tokio_postgres::NoTls;
    type Error = std::io::Error;

    fn make_tls_connect(&mut self, _domain: &str) -> Result<Self::TlsConnect, Self::Error> {
        Err(std::io::Error::other("no TLS connector here"))
    }
}

/// A worker whose [`QueryCancel`] cannot cancel its connection's
/// statements refuses to start, naming `QueryCancel` (preparation of
/// 0.3.0, review of PR #35): otherwise it would learn only at a row's
/// deadline, and every row past it would run to the transaction's limit,
/// which closes the session.
#[test]
fn a_worker_that_cannot_cancel_refuses_to_start() -> TestResult {
    run(async {
        let mut s = shop().await?;
        s.place(ROOT_A, &[]).await?;
        let settings = WorkerSettings::new(
            MAX_BATCH_PER_ROOT,
            Duration::from_millis(50),
            MIN_LEASE,
            MAX_ATTEMPTS,
            PARTITION,
            QueryCancel::new(NoConnector),
        )?;
        let started = tokio::time::timeout(
            Duration::from_secs(5),
            worker::run(&mut s.worker, &s.executor, &settings, |_| {}),
        )
        .await;
        let Ok(Err(error)) = started else {
            return Err("the worker started without a way to cancel".into());
        };
        let said = error.to_string();
        assert!(said.contains("QueryCancel"), "{said}");
        // Nothing ran: the row waits for a worker that can cancel.
        let rows = s.rows(ROOT_A).await?;
        assert!(rows.iter().all(|r| r.state == "pending"), "{rows:?}");
        s.db.drop().await
    })
}

/// A row that dies at its last attempt after a transient failure says
/// which (`max_attempts:<SQLSTATE>`, preparation of 0.3.0): here the
/// attempt before was cancelled while it waited for a lock (`57014`).
#[test]
fn a_row_that_dies_of_its_attempts_names_its_last_transient_failure() -> TestResult {
    run(async {
        let mut s = shop().await?;
        let order = s.place(ROOT_A, &[]).await?;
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
                         WHERE usename = $1 AND wait_event_type = 'Lock'
                           AND datname = current_database()",
                        &[&worker::worker_role(PARTITION)],
                    )
                    .await?;
                if n > 0 {
                    return Ok::<(), Box<dyn Error>>(());
                }
            }
            Err("the worker never waited".into())
        };
        let one = WorkerSettings::new(
            1,
            Duration::from_millis(50),
            MIN_LEASE,
            MAX_ATTEMPTS,
            PARTITION,
            QueryCancel::new(tokio_postgres::NoTls),
        )?;
        let executor = &s.executor;
        let worker = &mut s.worker;
        let (report, cancelled) =
            tokio::join!(worker::run_pending(worker, executor, &one, ROOT_A), cancel);
        cancelled?;
        hold.rollback().await?;
        assert_eq!(report?.retried, 1);
        // That was its last attempt.
        let max = i32::try_from(MAX_ATTEMPTS)?;
        s.as_app(
            ROOT_A,
            &format!(
                "UPDATE aprumo.outbox SET attempts = {max}, due_at = now() - interval '1 hour'
                 WHERE root = $1::text::uuid AND state = 'pending' AND attempts = 1"
            ),
        )
        .await?;
        s.work(ROOT_A).await?;
        let rows = s.rows(ROOT_A).await?;
        let died: Vec<_> = rows.iter().filter(|r| r.state == "dead").collect();
        assert_eq!(died.len(), 1, "{rows:?}");
        assert_eq!(died[0].reason, "max_attempts:57014", "{rows:?}");
        s.db.drop().await
    })
}
