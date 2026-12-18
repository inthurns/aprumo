//! `after`, calendars and `Tick` on Postgres 17 (plan 0.3, R2: D5, RV-4,
//! RV-25). Due times, next firings and the pending counter are moved by
//! the app role, in a transaction of the root (`begin_root`), as R1b does
//! (D-0056): no superuser, no root set by hand, and every root check holds
//! (D-0066).

mod common;

use std::collections::BTreeSet;
use std::error::Error;
use std::time::{Duration, SystemTime};

use aprumo::decl::Declarations;
use aprumo::handler::{
    Authority, Calls, Handler, HandlerContext, HandlerMeta, HandlerRun, HandlerStop, KindSource, On,
};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::schedule::{After, CalendarMeta, Cron, Date, MAX_AFTER, MAX_BUSINESS_DAYS, TickMeta};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, IdentityOf};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::schedule;
use aprumo_postgres::worker::{
    self, MAX_ATTEMPTS, MAX_BATCH_PER_ROOT, MAX_PENDING_PER_ROOT, MAX_WAITING_PER_ROOT, MIN_LEASE,
    QueryCancel, Report, WorkerError, WorkerSettings,
};
use common::{ROOT_A, ROOT_B, Role, TestDb, TestResult, run, uuid};
use proptest::strategy::{Strategy, ValueTree};
use tokio_postgres::Client;

mod app {
    use aprumo::handler::EventAt;
    use aprumo::{
        catalog, define_calendar, define_handler, define_operation, define_role, define_type,
    };

    // Business days are Monday, Wednesday and Friday: every Tuesday and
    // Thursday from 2026 to 2030 is a holiday. A fixed offset (UTC-3; the
    // sign of `Etc/` zones is inverted) keeps the pure model exact.
    define_calendar! { mwf, weekend: [sat, sun], holidays: "calendars/mwf.txt", tz: "Etc/GMT+3" }
    // One business day a week: 200 of them are past MAX_AFTER_DAYS.
    define_calendar! { sundays, weekend: [mon, tue, wed, thu, fri, sat], holidays: "calendars/none.txt", tz: "UTC" }

    define_type! { Approval {
        attrs: { escalated: Bool init false, reminded: Bool init false },
        permissions: { read: approvals, create: approvals },
        ops: [request, escalate, remind],
    }}
    define_operation! { request on Approval, group: approvals, creates: true,
        triggers: [escalate_sla, remind_later, far_away],
    }
    define_operation! { escalate on Approval, group: approvals, callers: [Person, System],
        apply: |approval, _input| approval.set_escalated(true),
    }
    define_operation! { remind on Approval, group: approvals, callers: [Person, System],
        apply: |approval, _input| approval.set_reminded(true),
    }

    define_handler! { escalate_sla, on: Approval.created, after: 2 business_days(mwf),
        as: system(owner: boss, ops: [approval.escalate]),
        uses: { a: self => reference },
        do: |_ev, a| op!(approval.escalate, a),
    }
    define_handler! { remind_later, on: Approval.created, after: 30m, as: causer,
        uses: { a: self => reference },
        do: |_ev, a| op!(approval.remind, a),
    }
    define_handler! { far_away, on: Approval.created, after: 200 business_days(sundays),
        as: system(owner: boss, ops: [approval.escalate]),
        uses: { a: self => reference },
        do: |_ev, a| op!(approval.escalate, a),
    }
    /// Outside the `do`, which calls no macro but `guard!` and `op!`.
    fn is_tick(at: EventAt) -> bool {
        matches!(at, EventAt::Tick(_))
    }

    // Runs only when what woke it is a Tick at a time: skipped otherwise.
    define_handler! { nightly, on: Tick("0 3 * * *"), as: system(owner: boss, ops: []),
        do: |ev| {
            let at_tick = is_tick(ev.at);
            guard!(at_tick && ev.kind.event().is_none())?;
            Ok(())
        },
    }
    define_handler! { morning, on: Tick("30 9 * * 1-5", tz: mwf),
        as: system(owner: boss, ops: []),
        do: |_ev| Ok(()),
    }

    define_role! { boss: [approvals, staff] }
    define_role! { clerk: [approvals] }

    catalog! {
        types: [Approval],
        links: [],
        operations: [approval.request, approval.escalate, approval.remind],
        roles: [boss, clerk],
        handlers: [escalate_sla, remind_later, far_away, nightly, morning],
        calendars: [mwf, sundays],
        role_admin: staff,
    }
}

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
const MICROS_PER_SECOND: i64 = 1_000_000;
const MICROS_PER_DAY: i64 = 86_400 * MICROS_PER_SECOND;
/// Cases of the business-day glue drawn against the pure model.
const CASES: usize = 256;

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

fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}

/// The app's declarations without `nightly` (an older binary, which knows
/// `morning`).
fn without_nightly() -> Declarations {
    let handlers: Vec<HandlerRun> = app::DECLARATIONS
        .handlers
        .iter()
        .filter(|h| h.meta.name != "nightly")
        .copied()
        .collect();
    Declarations {
        handlers: leak(handlers),
        ..app::DECLARATIONS
    }
}

struct Office {
    db: TestDb,
    executor: Executor,
    app: Client,
    worker: Client,
}

async fn office_with(
    declarations: Declarations,
    roots: &[RootId],
) -> Result<Office, Box<dyn Error>> {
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
        executor
            .give_role(&mut app, *root, caller(*root, BOSS), "clerk", BRUNO)
            .await?;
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
    Ok(Office {
        db,
        executor,
        app,
        worker,
    })
}

async fn office() -> Result<Office, Box<dyn Error>> {
    office_with(app::DECLARATIONS, &[ROOT_A]).await
}

/// Now, in microseconds since 1970, by the database's clock.
async fn db_now(client: &Client) -> Result<i64, Box<dyn Error>> {
    Ok(client
        .query_one(
            "SELECT (extract(epoch FROM clock_timestamp()) * 1000000)::bigint",
            &[],
        )
        .await?
        .try_get(0)?)
}

impl Office {
    async fn request(&mut self, root: RootId) -> Result<u128, Box<dyn Error>> {
        let done = self
            .executor
            .execute::<app::ApprovalRequest>(
                &mut self.app,
                root,
                caller(root, BRUNO),
                None,
                &app::ApprovalRequestInput {},
            )
            .await?;
        Ok(done.created.ok_or("no approval")?)
    }

    async fn work(&mut self, root: RootId) -> Result<Report, Box<dyn Error>> {
        Ok(worker::run_pending(
            &mut self.worker,
            &self.executor,
            &settings(PARTITION)?,
            root,
        )
        .await?)
    }

    /// Makes `handler`'s rows in `root` due `minutes` earlier, and the
    /// index's next due time with them, as the app (D-0066).
    async fn age_rows(&mut self, root: RootId, handler: &str, minutes: i32) -> TestResult {
        let tx = begin_root(&mut self.app, root).await?;
        tx.execute(
            "UPDATE aprumo.outbox SET due_at = due_at - make_interval(mins => $2)
             WHERE handler = $1 AND state = 'pending'",
            &[&handler, &minutes],
        )
        .await?;
        tx.execute(
            "UPDATE aprumo.work_index
             SET next_due = (SELECT min(due_at) FROM aprumo.outbox WHERE state = 'pending')",
            &[],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Sets the index's pending counter of `root`, as the app (D-0066).
    async fn set_pending(&mut self, root: RootId, pending: i64) -> TestResult {
        let tx = begin_root(&mut self.app, root).await?;
        tx.execute("UPDATE aprumo.work_index SET pending = $1", &[&pending])
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// `(handler, next_at in µs)` of `root`'s schedules, by handler.
    async fn schedules(&mut self, root: RootId) -> Result<Vec<(String, i64)>, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let rows = tx
            .query(
                "SELECT handler, (extract(epoch FROM next_at) * 1000000)::bigint
                 FROM aprumo.schedules ORDER BY handler",
                &[],
            )
            .await?;
        tx.commit().await?;
        let mut out = Vec::new();
        for row in rows {
            out.push((row.try_get(0)?, row.try_get(1)?));
        }
        Ok(out)
    }

    /// `(state, reason, tick_at in µs, due_at in µs)` of `handler`'s rows.
    async fn rows(
        &mut self,
        root: RootId,
        handler: &str,
    ) -> Result<Vec<(String, String, Option<i64>, i64)>, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let rows = tx
            .query(
                "SELECT state, coalesce(reason, ''),
                        (extract(epoch FROM tick_at) * 1000000)::bigint,
                        (extract(epoch FROM due_at) * 1000000)::bigint
                 FROM aprumo.outbox WHERE handler = $1 ORDER BY tick_at, due_at",
                &[&handler],
            )
            .await?;
        tx.commit().await?;
        let mut out = Vec::new();
        for row in rows {
            out.push((
                row.try_get(0)?,
                row.try_get(1)?,
                row.try_get(2)?,
                row.try_get(3)?,
            ));
        }
        Ok(out)
    }

    /// `(pending, next_tick in µs)` of `root`'s index row.
    async fn index(&mut self, root: RootId) -> Result<(i64, Option<i64>), Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let row = tx
            .query_one(
                "SELECT pending, (extract(epoch FROM next_tick) * 1000000)::bigint
                 FROM aprumo.work_index",
                &[],
            )
            .await?;
        tx.commit().await?;
        Ok((row.try_get(0)?, row.try_get(1)?))
    }
}

// ---------------------------------------------------------------------
// The pure model of a business-day count in a fixed-offset zone.

/// The holidays of a calendar file, as days since 1970-01-01.
fn holidays(text: &str) -> BTreeSet<i64> {
    text.lines()
        .filter_map(Date::parse)
        .map(Date::days_since_epoch)
        .collect()
}

/// `base` plus `n` business days of a calendar (weekend bit set, Monday
/// bit 0) in a zone `offset` µs east of UTC, at the same local time. Day by
/// day, nothing shared with the code under test.
fn model_due(base: i64, n: u32, weekend: u8, holidays: &BTreeSet<i64>, offset: i64) -> i64 {
    let local = base + offset;
    let mut day = local.div_euclid(MICROS_PER_DAY);
    let time = local.rem_euclid(MICROS_PER_DAY);
    let mut left = n;
    while left > 0 {
        day += 1;
        // 1970-01-01 was a Thursday (Monday is 0).
        let weekday = (day + 3).rem_euclid(7);
        let off = weekend & (1 << weekday) != 0 || holidays.contains(&day);
        if !off {
            left -= 1;
        }
    }
    day * MICROS_PER_DAY + time - offset
}

const MWF: CalendarMeta = <app::mwf as aprumo::schedule::Calendar>::META;
const SUNDAYS: CalendarMeta = <app::sundays as aprumo::schedule::Calendar>::META;
/// Every day a business day: past MAX_BUSINESS_DAYS, still within
/// MAX_AFTER_DAYS (only the first ceiling refuses it).
const EVERY_DAY: CalendarMeta = CalendarMeta {
    name: "every_day",
    path: "tests::every_day",
    weekend: 0,
    holidays: "",
    zone: "UTC",
};

fn fixed(zone: &'static str, weekend: u8) -> CalendarMeta {
    CalendarMeta {
        name: "fixed",
        path: "tests::fixed",
        weekend,
        holidays: MWF.holidays,
        zone,
    }
}

#[test]
fn business_days_in_postgres_match_the_pure_model() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let client = db.connect_as(Role::App).await?;
        let days = holidays(MWF.holidays);
        // Fixed offsets (`Etc/GMT+3` is UTC-3) and weekends of every shape.
        let zones = [
            ("UTC", 0i64),
            ("Etc/GMT+3", -3),
            ("Etc/GMT-14", 14),
            ("Etc/GMT+12", -12),
        ];
        // Cases drawn by proptest; each one checked here, against the
        // database (a proptest closure cannot await).
        let mut runner = proptest::test_runner::TestRunner::deterministic();
        // 2025-06-01 to 2031-06-01: across the turns of the years, inside
        // and past the holidays.
        let strategy = (
            1_748_736_000i64 * MICROS_PER_SECOND..1_938_124_800i64 * MICROS_PER_SECOND,
            1u32..=40,
            0usize..zones.len(),
            0u8..0x7f,
        );
        let mut cases = Vec::new();
        for _ in 0..CASES {
            cases.push(
                strategy
                    .new_tree(&mut runner)
                    .map_err(|e| e.to_string())?
                    .current(),
            );
        }
        for (base, n, zone, weekend) in cases {
            let (name, hours) = zones[zone];
            let calendar = fixed(name, weekend);
            let offset = hours * 3_600 * MICROS_PER_SECOND;
            let expected = model_due(base, n, weekend, &days, offset);
            let got = schedule::business_days_due(&client, base, n, &calendar).await?;
            // Past MAX_AFTER_DAYS days (local dates) the count gives up:
            // the row is born dead.
            let span = (expected + offset).div_euclid(MICROS_PER_DAY)
                - (base + offset).div_euclid(MICROS_PER_DAY);
            let want = (span <= i64::from(aprumo::schedule::MAX_AFTER_DAYS)).then_some(expected);
            assert_eq!(got, want, "{base} + {n} in {name}, weekend {weekend:#x}");
        }
        db.drop().await
    })
}

#[test]
fn business_days_across_daylight_saving_keep_the_local_time() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let client = db.connect_as(Role::App).await?;
        let new_york = |weekend| CalendarMeta {
            name: "ny",
            path: "tests::ny",
            weekend,
            holidays: "",
            zone: "America/New_York",
        };
        let at = |text: &str| -> Result<i64, Box<dyn Error>> {
            let micros: i64 = text.parse()?;
            Ok(micros * MICROS_PER_SECOND)
        };
        // Friday 2026-03-06 10:00 EST (15:00 UTC) + 1 → Monday 10:00 EDT
        // (14:00 UTC): the same local hour, one hour less in UTC.
        let friday = at("1772809200")?;
        let due = schedule::business_days_due(&client, friday, 1, &new_york(0b110_0000)).await?;
        assert_eq!(due, Some(at("1773064800")?));
        // Saturday 2026-03-07 02:30 EST + 1 (no weekend) → Sunday 02:30,
        // which does not exist: 03:30 EDT (07:30 UTC), forward.
        let saturday = at("1772868600")?;
        let due = schedule::business_days_due(&client, saturday, 1, &new_york(0)).await?;
        assert_eq!(due, Some(at("1772955000")?));
        // Saturday 2026-10-31 01:30 EDT + 1 → Sunday 01:30, which happens
        // twice: the later one, EST (06:30 UTC).
        let before = at("1793424600")?;
        let due = schedule::business_days_due(&client, before, 1, &new_york(0)).await?;
        assert_eq!(due, Some(at("1793514600")?));
        db.drop().await
    })
}

#[test]
fn next_firings_in_a_zone_fire_once_a_day_across_daylight_saving() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let client = db.connect_as(Role::App).await?;
        let calendar: &'static CalendarMeta = Box::leak(Box::new(CalendarMeta {
            name: "ny",
            path: "tests::ny",
            weekend: 0,
            holidays: "",
            zone: "America/New_York",
        }));
        let text = "30 2 * * *";
        let tick = TickMeta {
            text,
            cron: Cron::parse(text).map_err(|e| format!("{e:?}"))?,
            zone: Some(calendar),
        };
        // From Saturday 2026-03-07 03:00 EST: Sunday's 02:30 does not
        // exist (03:30 EDT, 07:30 UTC), then Monday 02:30 EDT (06:30 UTC).
        let mut after = 1_772_870_400 * MICROS_PER_SECOND;
        let mut fired = Vec::new();
        for _ in 0..2 {
            after = schedule::next_tick(&client, after, &tick)
                .await?
                .ok_or("no next firing")?;
            fired.push(after / MICROS_PER_SECOND);
        }
        assert_eq!(fired, [1_772_955_000, 1_773_037_800]);
        // From Saturday 2026-10-31 03:00 EDT, around the repeated hour:
        // one firing on Sunday (02:30 EST, 07:30 UTC).
        let after = 1_793_430_000 * MICROS_PER_SECOND;
        let next = schedule::next_tick(&client, after, &tick)
            .await?
            .ok_or("no next firing")?;
        assert_eq!(next / MICROS_PER_SECOND, 1_793_518_200);
        db.drop().await
    })
}

#[test]
fn an_unknown_zone_is_named_before_the_worker_starts() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let client = db.connect_as(Role::App).await?;
        let mars = CalendarMeta {
            name: "mars",
            path: "tests::mars",
            weekend: 0,
            holidays: "",
            zone: "Mars/Olympus",
        };
        let known = schedule::check_zones(&client, &[MWF]).await;
        assert!(known.is_ok(), "{known:?}");
        let unknown = schedule::check_zones(&client, &[MWF, mars]).await;
        let message = format!("{}", unknown.as_ref().err().ok_or("accepted")?);
        assert!(
            message.contains("mars") && message.contains("Mars/Olympus"),
            "{message}"
        );
        // The worker checks first, and stops.
        let executor = Executor::new(
            Declarations {
                calendars: leak(vec![MWF, SUNDAYS, mars]),
                ..app::DECLARATIONS
            },
            app::catalog(),
        )?;
        let mut worker = db.connect_as(Role::Worker(PARTITION)).await?;
        // Bounded: a worker that did not check would run forever.
        let ran = tokio::time::timeout(
            Duration::from_secs(10),
            worker::run(&mut worker, &executor, &settings(PARTITION)?, |_| {}),
        )
        .await
        .map_err(|_| "the worker started with an unknown zone")?;
        assert!(
            matches!(&ran, Err(WorkerError::UnknownZone { calendar, zone })
                if calendar == "mars" && zone == "Mars/Olympus"),
            "{ran:?}"
        );
        db.drop().await
    })
}

// ---------------------------------------------------------------------
// `after`.

#[test]
fn after_a_duration_the_row_waits_its_due_time() -> TestResult {
    run(async {
        let mut s = office().await?;
        let before = db_now(&s.app).await?;
        s.request(ROOT_A).await?;
        let after = db_now(&s.app).await?;
        let rows = s.rows(ROOT_A, "remind_later").await?;
        let [(state, _, None, due)] = rows.as_slice() else {
            return Err(format!("{rows:?}").into());
        };
        assert_eq!(state, "pending");
        let wait = 30 * 60 * MICROS_PER_SECOND;
        assert!(
            (before + wait..=after + wait).contains(due),
            "{before} {due} {after}"
        );
        // Not due: the worker leaves it (and the business-day row).
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 0, "{report:?}");
        assert_eq!(s.rows(ROOT_A, "remind_later").await?[0].0, "pending");
        // 31 minutes later: it runs.
        s.age_rows(ROOT_A, "remind_later", 31).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 1, "{report:?}");
        assert_eq!(s.rows(ROOT_A, "remind_later").await?[0].0, "done");
        s.db.drop().await
    })
}

#[test]
fn after_business_days_skips_the_weekend_and_the_holidays() -> TestResult {
    run(async {
        let mut s = office().await?;
        let before = db_now(&s.app).await?;
        s.request(ROOT_A).await?;
        let after = db_now(&s.app).await?;
        let rows = s.rows(ROOT_A, "escalate_sla").await?;
        let [(state, _, None, due)] = rows.as_slice() else {
            return Err(format!("{rows:?}").into());
        };
        assert_eq!(state, "pending");
        let days = holidays(MWF.holidays);
        let offset = -3 * 3_600 * MICROS_PER_SECOND;
        let low = model_due(before, 2, MWF.weekend, &days, offset);
        let high = model_due(after, 2, MWF.weekend, &days, offset);
        assert!((low..=high).contains(due), "{low} {due} {high}");
        // A Monday, a Wednesday or a Friday, local time.
        let weekday = ((due + offset).div_euclid(MICROS_PER_DAY) + 3).rem_euclid(7);
        assert!([0, 2, 4].contains(&weekday), "{weekday}");
        // Due: the worker escalates.
        s.age_rows(ROOT_A, "escalate_sla", 8 * 24 * 60).await?;
        s.work(ROOT_A).await?;
        assert_eq!(s.rows(ROOT_A, "escalate_sla").await?[0].0, "done");
        s.db.drop().await
    })
}

#[test]
fn business_days_past_the_ceiling_are_born_dead() -> TestResult {
    run(async {
        let mut s = office().await?;
        s.request(ROOT_A).await?;
        let rows = s.rows(ROOT_A, "far_away").await?;
        let [(state, reason, None, _)] = rows.as_slice() else {
            return Err(format!("{rows:?}").into());
        };
        assert_eq!((state.as_str(), reason.as_str()), ("dead", "after_too_far"));
        // Born dead: a retry changes nothing, so it is refused.
        let dead = s
            .executor
            .dead_handler_rows(&mut s.app, ROOT_A, caller(ROOT_A, BOSS))
            .await?;
        let row = dead
            .iter()
            .find(|r| r.handler == "far_away")
            .ok_or("listed")?;
        assert!(row.born_dead, "{row:?}");
        // The two others wait (D-0068); the dead one does not count.
        assert_eq!(s.counters(ROOT_A).await?, (0, 2));
        s.db.drop().await
    })
}

// ---------------------------------------------------------------------
// `Tick`.

#[test]
fn create_root_schedules_each_tick_and_indexes_the_first() -> TestResult {
    run(async {
        let mut s = office().await?;
        let now = db_now(&s.app).await?;
        let schedules = s.schedules(ROOT_A).await?;
        let names: Vec<&str> = schedules.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(names, ["morning", "nightly"]);
        for (handler, next) in &schedules {
            // After the root was created (`now` is read after it, hence the
            // second of margin), within a week (`morning` skips the weekend).
            assert!(*next > now - MICROS_PER_SECOND, "{handler}");
            assert!(*next <= now + 7 * MICROS_PER_DAY, "{handler}");
        }
        // `nightly` fires at 03:00 UTC.
        let nightly = schedules[1].1;
        assert_eq!(
            nightly.rem_euclid(MICROS_PER_DAY),
            3 * 3_600 * MICROS_PER_SECOND
        );
        // `morning` at 09:30 UTC-3 (12:30 UTC), Monday to Friday.
        let morning = schedules[0].1;
        assert_eq!(
            morning.rem_euclid(MICROS_PER_DAY),
            (12 * 60 + 30) * 60 * MICROS_PER_SECOND
        );
        let first = schedules.iter().map(|(_, n)| *n).min();
        assert_eq!(s.index(ROOT_A).await?, (0, first));
        s.db.drop().await
    })
}

/// Dates `handler`'s next firing in `root` to `hours` ago, and the index.
/// As the app (D-0066).
async fn age_tick(s: &mut Office, root: RootId, handler: &str, hours: i32) -> TestResult {
    let tx = begin_root(&mut s.app, root).await?;
    tx.execute(
        "UPDATE aprumo.schedules SET next_at = now() - make_interval(hours => $2)
         WHERE handler = $1",
        &[&handler, &hours],
    )
    .await?;
    tx.execute(
        "UPDATE aprumo.work_index SET next_tick = (SELECT min(next_at) FROM aprumo.schedules)",
        &[],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[test]
fn missed_firings_fire_once() -> TestResult {
    run(async {
        let mut s = office().await?;
        // Three days missed.
        age_tick(&mut s, ROOT_A, "nightly", 3 * 24).await?;
        let missed = s.schedules(ROOT_A).await?[1].1;
        let report = s.work(ROOT_A).await?;
        assert_eq!((report.ticks, report.done), (1, 1), "{report:?}");
        let rows = s.rows(ROOT_A, "nightly").await?;
        let [(state, _, Some(tick_at), _)] = rows.as_slice() else {
            return Err(format!("{rows:?}").into());
        };
        // Ran as a Tick (its guard held), for the firing it missed.
        assert_eq!((state.as_str(), *tick_at), ("done", missed));
        // The next firing is after now, at 03:00 UTC again.
        let now = db_now(&s.app).await?;
        let next = s.schedules(ROOT_A).await?[1].1;
        assert!(next > now && next <= now + MICROS_PER_DAY, "{now} {next}");
        assert_eq!(
            next.rem_euclid(MICROS_PER_DAY),
            3 * 3_600 * MICROS_PER_SECOND
        );
        // Nothing more until then.
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.ticks, 0, "{report:?}");
        assert_eq!(s.rows(ROOT_A, "nightly").await?.len(), 1);
        s.db.drop().await
    })
}

#[test]
fn two_workers_fire_one_firing_once() -> TestResult {
    run(async {
        let mut s = office().await?;
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let mut second = s.db.connect_as(Role::Worker(PARTITION)).await?;
        let settings = settings(PARTITION)?;
        let (one, two) = tokio::join!(
            worker::run_pending(&mut s.worker, &s.executor, &settings, ROOT_A),
            worker::run_pending(&mut second, &s.executor, &settings, ROOT_A),
        );
        let (one, two) = (one?, two?);
        assert_eq!(one.ticks + two.ticks, 1, "{one:?} {two:?}");
        assert_eq!(s.rows(ROOT_A, "nightly").await?.len(), 1);
        // The outbox refuses a second row of the same firing outright.
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let again = tx
            .execute(
                "INSERT INTO aprumo.outbox (root, id, tick_at, kind, handler, state, due_at, depth)
                 SELECT root, gen_random_uuid(), tick_at, kind, handler, 'pending', now(), 1
                 FROM aprumo.outbox WHERE handler = 'nightly'",
                &[],
            )
            .await;
        let code = again.as_ref().err().and_then(common::sqlstate);
        assert_eq!(code, Some("23505"), "{again:?}");
        drop(tx);
        s.db.drop().await
    })
}

#[test]
fn a_worker_sees_no_schedule_of_another_partition_nor_without_app_root() -> TestResult {
    run(async {
        let mut s = office_with(app::DECLARATIONS, &[ROOT_A, ROOT_B]).await?;
        assert_eq!(worker::partition_of(ROOT_B), 0);
        // The worker of B's partition, with app.root A: nothing.
        let mut other = s.db.connect_as(Role::Worker(0)).await?;
        let tx = begin_root(&mut other, ROOT_A).await?;
        let seen: i64 = tx
            .query_one("SELECT count(*) FROM aprumo.schedules", &[])
            .await?
            .try_get(0)?;
        assert_eq!(seen, 0);
        let moved = tx
            .execute("UPDATE aprumo.schedules SET next_at = now()", &[])
            .await?;
        assert_eq!(moved, 0);
        tx.commit().await?;
        // Without app.root, no schedule at all, even its own partition's.
        let seen: i64 = s
            .worker
            .query_one("SELECT count(*) FROM aprumo.schedules", &[])
            .await?
            .try_get(0)?;
        assert_eq!(seen, 0);
        // A's schedules stay A's: B has its own two.
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let mine: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.schedules WHERE root = $1::text::uuid",
                &[&uuid(ROOT_B.raw())],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(mine, 0);
        assert_eq!(s.schedules(ROOT_B).await?.len(), 2);
        // And the app may not delete a schedule (no DELETE grant).
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        let refused = tx.execute("DELETE FROM aprumo.schedules", &[]).await;
        let code = refused.as_ref().err().and_then(common::sqlstate);
        assert_eq!(code, Some("42501"), "{refused:?}");
        drop(tx);
        s.db.drop().await
    })
}

#[test]
fn a_round_finds_a_root_by_its_tick_alone() -> TestResult {
    run(async {
        let mut s = office().await?;
        let settings = settings(PARTITION)?;
        let report = worker::run_round(&mut s.worker, &s.executor, &settings).await?;
        assert_eq!(report.ticks, 0, "{report:?}");
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let report = worker::run_round(&mut s.worker, &s.executor, &settings).await?;
        assert_eq!((report.ticks, report.done), (1, 1), "{report:?}");
        s.db.drop().await
    })
}

#[test]
fn an_unknown_tick_waits_for_a_worker_that_knows_it_then_fires_once() -> TestResult {
    run(async {
        // An older binary creates the root: only `morning`.
        let mut s = office_with(without_nightly(), &[ROOT_A]).await?;
        assert_eq!(s.schedules(ROOT_A).await?.len(), 1);
        // The new one schedules its other Tick in the existing root, once.
        let new = Executor::new(app::DECLARATIONS, app::catalog())?;
        assert_eq!(new.schedule(&mut s.app, ROOT_A).await?, 1);
        assert_eq!(new.schedule(&mut s.app, ROOT_A).await?, 0);
        age_tick(&mut s, ROOT_A, "nightly", 48).await?;
        age_tick(&mut s, ROOT_A, "morning", 48).await?;
        // The old worker fires `morning` only: it leaves `nightly` alone.
        let report = s.work(ROOT_A).await?;
        assert_eq!((report.ticks, report.done), (1, 1), "{report:?}");
        assert!(s.rows(ROOT_A, "nightly").await?.is_empty());
        // Nor does its index point at `nightly` (rounds would visit the
        // root for nothing): its next firing is `morning`'s.
        let morning = s.schedules(ROOT_A).await?[0].1;
        assert_eq!(s.index(ROOT_A).await?.1, Some(morning));
        // The new one fires it once.
        let report =
            worker::run_pending(&mut s.worker, &new, &settings(PARTITION)?, ROOT_A).await?;
        assert_eq!((report.ticks, report.done), (1, 1), "{report:?}");
        assert_eq!(s.rows(ROOT_A, "nightly").await?.len(), 1);
        s.db.drop().await
    })
}

#[test]
fn a_full_root_fires_nothing_until_it_has_room() -> TestResult {
    run(async {
        let mut s = office().await?;
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let due = s.schedules(ROOT_A).await?[1].1;
        s.set_pending(ROOT_A, MAX_PENDING_PER_ROOT).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.ticks, 0, "{report:?}");
        assert!(s.rows(ROOT_A, "nightly").await?.is_empty());
        // The firing is not lost: it waits.
        assert_eq!(s.schedules(ROOT_A).await?[1].1, due);
        s.set_pending(ROOT_A, 0).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.ticks, 1, "{report:?}");
        s.db.drop().await
    })
}

// ---------------------------------------------------------------------
// Rows a `Tick` handler cannot run (written by hand, as a tampered catalog
// or a poisoned row would hand them to the worker).

#[test]
fn an_event_row_for_a_tick_handler_dies_malformed() -> TestResult {
    run(async {
        let mut s = office().await?;
        s.request(ROOT_A).await?;
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.outbox (root, id, event_seq, kind, handler, state, due_at, depth,
                                        authority_snapshot)
             SELECT root, gen_random_uuid(), event_seq, kind, 'nightly', 'pending',
                    now() - interval '1 hour', 1, authority_snapshot
             FROM aprumo.outbox WHERE handler = 'remind_later'",
            &[],
        )
        .await?;
        tx.execute("UPDATE aprumo.work_index SET pending = pending + 1", &[])
            .await?;
        tx.commit().await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.dead, 1, "{report:?}");
        let rows = s.rows(ROOT_A, "nightly").await?;
        assert_eq!(rows[0].1, "malformed_row", "{rows:?}");
        s.db.drop().await
    })
}

fn tick_meta(name: &'static str, authority: Authority) -> Result<HandlerMeta, Box<dyn Error>> {
    let text = "0 3 * * *";
    Ok(HandlerMeta {
        name,
        path: name,
        on: On::Tick(TickMeta {
            text,
            cron: Cron::parse(text).map_err(|e| format!("{e:?}"))?,
            zone: None,
        }),
        source: KindSource::Tick,
        after: None,
        authority,
        calls: &[],
        trusts: &[],
        delivers: &[],
    })
}

fn run_nothing(_cx: &HandlerContext<'_>, _calls: &Calls) -> Result<(), HandlerStop> {
    Ok(())
}

#[test]
fn hand_written_ticks_with_a_causer_or_targets_die_with_their_reason() -> TestResult {
    run(async {
        let system = Authority::System {
            owner: "boss",
            ops: &[],
        };
        let targeted = HandlerRun {
            meta: tick_meta("tick_targeted", system)?,
            targets: <app::remind_later as Handler>::RUN.targets,
            run: run_nothing,
        };
        let causer = HandlerRun {
            meta: tick_meta("tick_causer", Authority::Causer)?,
            targets: &[],
            run: run_nothing,
        };
        let mut handlers = app::DECLARATIONS.handlers.to_vec();
        handlers.extend([targeted, causer]);
        let declarations = Declarations {
            handlers: leak(handlers),
            ..app::DECLARATIONS
        };
        let mut s = office_with(declarations, &[ROOT_A]).await?;
        assert_eq!(s.schedules(ROOT_A).await?.len(), 4);
        age_tick(&mut s, ROOT_A, "tick_targeted", 1).await?;
        age_tick(&mut s, ROOT_A, "tick_causer", 1).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!((report.ticks, report.dead), (2, 2), "{report:?}");
        assert_eq!(s.rows(ROOT_A, "tick_targeted").await?[0].1, "tick_targets");
        assert_eq!(s.rows(ROOT_A, "tick_causer").await?[0].1, "tick_causer");
        s.db.drop().await
    })
}

#[test]
fn hand_written_afters_past_their_ceilings_are_born_dead() -> TestResult {
    run(async {
        let base = <app::remind_later as Handler>::RUN;
        let with = |name: &'static str, after: After| HandlerRun {
            meta: HandlerMeta {
                name,
                path: name,
                after: Some(after),
                ..base.meta
            },
            ..base
        };
        let too_long = with(
            "too_long",
            After::Duration {
                secs: MAX_AFTER.as_secs() + 1,
            },
        );
        let too_many = with(
            "too_many",
            After::BusinessDays {
                days: MAX_BUSINESS_DAYS + 1,
                calendar: &EVERY_DAY,
            },
        );
        let mut handlers = app::DECLARATIONS.handlers.to_vec();
        handlers.extend([too_long, too_many]);
        let declarations = Declarations {
            handlers: leak(handlers),
            // The executor refuses a calendar the declarations do not list.
            calendars: leak(vec![MWF, SUNDAYS, EVERY_DAY]),
            ..app::DECLARATIONS
        };
        let mut s = office_with(declarations, &[ROOT_A]).await?;
        s.request(ROOT_A).await?;
        for handler in ["too_long", "too_many"] {
            let rows = s.rows(ROOT_A, handler).await?;
            let [(state, reason, None, _)] = rows.as_slice() else {
                return Err(format!("{handler}: {rows:?}").into());
            };
            assert_eq!((state.as_str(), reason.as_str()), ("dead", "after_too_far"));
        }
        s.db.drop().await
    })
}

// ---------------------------------------------------------------------
// Review 1 of R2: a changed or new `Tick` in roots that exist, rows that
// wait apart from the queue, calendars the executor checks (D-0067 to
// D-0069).

/// The app's declarations with `nightly` firing at `cron` (a binary that
/// changed it).
fn nightly_at(cron: &'static str) -> Result<Declarations, Box<dyn Error>> {
    let tick = TickMeta {
        text: cron,
        cron: Cron::parse(cron).map_err(|e| format!("{e:?}"))?,
        zone: None,
    };
    let handlers: Vec<HandlerRun> = app::DECLARATIONS
        .handlers
        .iter()
        .map(|h| match h.meta.name {
            "nightly" => HandlerRun {
                meta: HandlerMeta {
                    on: On::Tick(tick),
                    ..h.meta
                },
                ..*h
            },
            _ => *h,
        })
        .collect();
    Ok(Declarations {
        handlers: leak(handlers),
        ..app::DECLARATIONS
    })
}

/// A process started after the ones before it: the start instant of an
/// executor orders binaries (D-0067).
async fn later(declarations: Declarations) -> Result<Executor, Box<dyn Error>> {
    tokio::time::sleep(Duration::from_millis(5)).await;
    Ok(Executor::new(declarations, app::catalog())?)
}

/// Stops `handler`'s schedule in `root` (`next_at` = `infinity`), as the
/// app (D-0066).
async fn stop_tick(s: &mut Office, root: RootId, handler: &str) -> TestResult {
    let tx = begin_root(&mut s.app, root).await?;
    tx.execute(
        "UPDATE aprumo.schedules SET next_at = 'infinity' WHERE handler = $1",
        &[&handler],
    )
    .await?;
    tx.execute(
        "UPDATE aprumo.work_index SET next_tick = (SELECT min(next_at) FROM aprumo.schedules)",
        &[],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

impl Office {
    /// `(pending, waiting)` of `root`'s index row.
    async fn counters(&mut self, root: RootId) -> Result<(i64, i64), Box<dyn Error>> {
        let tx = begin_root(&mut self.app, root).await?;
        let row = tx
            .query_one("SELECT pending, waiting FROM aprumo.work_index", &[])
            .await?;
        tx.commit().await?;
        Ok((row.try_get(0)?, row.try_get(1)?))
    }

    /// Sets the index's waiting counter of `root`, as the app (D-0066).
    async fn set_waiting(&mut self, root: RootId, waiting: i64) -> TestResult {
        let tx = begin_root(&mut self.app, root).await?;
        tx.execute("UPDATE aprumo.work_index SET waiting = $1", &[&waiting])
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[test]
fn a_changed_cron_takes_effect_at_the_next_round_and_an_older_worker_leaves_it() -> TestResult {
    run(async {
        let mut s = office().await?;
        let settings = settings(PARTITION)?;
        // Stopped (`infinity`): by itself it would never fire again.
        stop_tick(&mut s, ROOT_A, "nightly").await?;
        // A later binary moved `nightly` to 04:00 UTC: its first round
        // finds the root (nothing is due in it) and reschedules from now.
        let new = later(nightly_at("0 4 * * *")?).await?;
        let report = worker::run_round(&mut s.worker, &new, &settings).await?;
        assert_eq!(report.ticks, 0, "{report:?}");
        let now = db_now(&s.app).await?;
        let schedules = s.schedules(ROOT_A).await?;
        let (morning, nightly) = (schedules[0].1, schedules[1].1);
        assert!(
            nightly > now && nightly <= now + MICROS_PER_DAY,
            "{now} {nightly}"
        );
        assert_eq!(
            nightly.rem_euclid(MICROS_PER_DAY),
            4 * 3_600 * MICROS_PER_SECOND
        );
        assert_eq!(s.index(ROOT_A).await?.1, Some(morning.min(nightly)));
        // Once is enough: the next round has nothing to do there.
        let report = worker::run_round(&mut s.worker, &new, &settings).await?;
        assert_eq!(report, Report::default());
        assert_eq!(s.schedules(ROOT_A).await?[1].1, nightly);
        // The older worker, still running (a deploy rolling out), neither
        // fires a schedule it reads differently nor rewrites it, even due.
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let due = s.schedules(ROOT_A).await?[1].1;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.ticks, 0, "{report:?}");
        assert_eq!(s.schedules(ROOT_A).await?[1].1, due);
        // It says so: the schedule it skipped is in its report, and in
        // the read an operator polls (D-0070, D-0072).
        assert_eq!(report.skipped_ticks, 1, "{report:?}");
        let skipped = worker::skipped_ticks(&mut s.worker, &s.executor, ROOT_A).await?;
        assert_eq!(skipped, ["nightly"]);
        // Its index puts the skipped schedule at the back (never before
        // now, D4 fairness), so its rounds do not visit the root for it
        // every time.
        let now = db_now(&s.app).await?;
        let index = s.index(ROOT_A).await?.1.ok_or("no next_tick")?;
        assert!(index > now, "{index} {now}");
        let report = worker::run_round(&mut s.worker, &s.executor, &settings).await?;
        assert_eq!((report.ticks, report.skipped_ticks), (0, 0), "{report:?}");
        // The binary that reads it the same way skips nothing.
        let skipped = worker::skipped_ticks(&mut s.worker, &new, ROOT_A).await?;
        assert!(skipped.is_empty(), "{skipped:?}");
        // The newer one fires it, then 04:00 again.
        let report = worker::run_pending(&mut s.worker, &new, &settings, ROOT_A).await?;
        assert_eq!((report.ticks, report.done), (1, 1), "{report:?}");
        let next = s.schedules(ROOT_A).await?[1].1;
        assert_eq!(
            next.rem_euclid(MICROS_PER_DAY),
            4 * 3_600 * MICROS_PER_SECOND
        );
        // A rollback: the old binary, started again (later), wins back.
        let back = later(app::DECLARATIONS).await?;
        worker::run_round(&mut s.worker, &back, &settings).await?;
        let next = s.schedules(ROOT_A).await?[1].1;
        assert_eq!(
            next.rem_euclid(MICROS_PER_DAY),
            3 * 3_600 * MICROS_PER_SECOND
        );
        // And the 04:00 binary, older now, leaves it.
        worker::run_round(&mut s.worker, &new, &settings).await?;
        worker::run_pending(&mut s.worker, &new, &settings, ROOT_A).await?;
        assert_eq!(s.schedules(ROOT_A).await?[1].1, next);
        s.db.drop().await
    })
}

#[test]
fn a_changed_calendar_zone_reschedules_too() -> TestResult {
    run(async {
        let mut s = office().await?;
        let settings = settings(PARTITION)?;
        // `morning` read in UTC-5 instead of UTC-3.
        let shifted: &'static CalendarMeta = Box::leak(Box::new(CalendarMeta {
            name: "mwf_west",
            path: "tests::mwf_west",
            zone: "Etc/GMT+5",
            ..MWF
        }));
        let handlers: Vec<HandlerRun> = app::DECLARATIONS
            .handlers
            .iter()
            .map(|h| match h.meta.on {
                On::Tick(tick) if h.meta.name == "morning" => HandlerRun {
                    meta: HandlerMeta {
                        on: On::Tick(TickMeta {
                            zone: Some(shifted),
                            ..tick
                        }),
                        ..h.meta
                    },
                    ..*h
                },
                _ => *h,
            })
            .collect();
        let new = later(Declarations {
            handlers: leak(handlers),
            calendars: leak(vec![MWF, SUNDAYS, *shifted]),
            ..app::DECLARATIONS
        })
        .await?;
        worker::run_round(&mut s.worker, &new, &settings).await?;
        let morning = s.schedules(ROOT_A).await?[0].1;
        // 09:30 at UTC-5 is 14:30 UTC.
        assert_eq!(
            morning.rem_euclid(MICROS_PER_DAY),
            (14 * 60 + 30) * 60 * MICROS_PER_SECOND
        );
        s.db.drop().await
    })
}

#[test]
fn a_new_tick_is_scheduled_in_an_existing_root_by_one_round() -> TestResult {
    run(async {
        // An older binary created the root: only `morning`.
        let mut s = office_with(without_nightly(), &[ROOT_A]).await?;
        assert_eq!(s.schedules(ROOT_A).await?.len(), 1);
        // The binary with `nightly`: one round, nothing called by hand.
        let new = later(app::DECLARATIONS).await?;
        let settings = settings(PARTITION)?;
        let report = worker::run_round(&mut s.worker, &new, &settings).await?;
        assert_eq!(report.ticks, 0, "{report:?}");
        let now = db_now(&s.app).await?;
        let schedules = s.schedules(ROOT_A).await?;
        let names: Vec<&str> = schedules.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(names, ["morning", "nightly"]);
        let nightly = schedules[1].1;
        assert!(
            nightly > now && nightly <= now + MICROS_PER_DAY,
            "{now} {nightly}"
        );
        assert_eq!(
            nightly.rem_euclid(MICROS_PER_DAY),
            3 * 3_600 * MICROS_PER_SECOND
        );
        // The index points at the earliest of the two.
        let first = schedules.iter().map(|(_, n)| *n).min();
        assert_eq!(s.index(ROOT_A).await?.1, first);
        // And it fires when due.
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let report = worker::run_round(&mut s.worker, &new, &settings).await?;
        assert_eq!((report.ticks, report.done), (1, 1), "{report:?}");
        s.db.drop().await
    })
}

#[test]
fn rows_that_wait_count_apart_with_their_own_ceiling() -> TestResult {
    run(async {
        let mut s = office().await?;
        s.request(ROOT_A).await?;
        // `escalate_sla` and `remind_later` wait (`far_away` is born dead):
        // they are not in the queue.
        assert_eq!(s.counters(ROOT_A).await?, (0, 2));
        // A full queue does not refuse an Operation whose handlers wait.
        s.set_pending(ROOT_A, MAX_PENDING_PER_ROOT).await?;
        s.request(ROOT_A).await?;
        assert_eq!(s.counters(ROOT_A).await?, (MAX_PENDING_PER_ROOT, 4));
        s.set_pending(ROOT_A, 0).await?;
        // At the waiting ceiling the Operation is refused, nothing written.
        s.set_waiting(ROOT_A, MAX_WAITING_PER_ROOT - 1).await?;
        let refused = s
            .executor
            .execute::<app::ApprovalRequest>(
                &mut s.app,
                ROOT_A,
                caller(ROOT_A, BRUNO),
                None,
                &app::ApprovalRequestInput {},
            )
            .await;
        assert!(
            matches!(refused, Err(ExecError::TooManyWaiting)),
            "{refused:?}"
        );
        assert_eq!(s.rows(ROOT_A, "remind_later").await?.len(), 2);
        assert_eq!(s.counters(ROOT_A).await?, (0, MAX_WAITING_PER_ROOT - 1));
        // A waiting row that runs leaves the waiting count. A round finds
        // the root by its waiting rows alone (nothing is in the queue).
        s.set_waiting(ROOT_A, 4).await?;
        s.age_rows(ROOT_A, "remind_later", 31).await?;
        let report = worker::run_round(&mut s.worker, &s.executor, &settings(PARTITION)?).await?;
        assert_eq!(report.done, 2, "{report:?}");
        assert_eq!(s.counters(ROOT_A).await?, (0, 2));
        s.db.drop().await
    })
}

#[test]
fn an_unknown_zone_is_named_when_a_root_is_created() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mars: &'static CalendarMeta = Box::leak(Box::new(CalendarMeta {
            name: "mars",
            path: "tests::mars",
            weekend: 0,
            holidays: "",
            zone: "Mars/Olympus",
        }));
        let cron = "0 3 * * *";
        let on_mars = HandlerRun {
            meta: HandlerMeta {
                name: "on_mars",
                path: "on_mars",
                on: On::Tick(TickMeta {
                    text: cron,
                    cron: Cron::parse(cron).map_err(|e| format!("{e:?}"))?,
                    zone: Some(mars),
                }),
                ..tick_meta(
                    "on_mars",
                    Authority::System {
                        owner: "boss",
                        ops: &[],
                    },
                )?
            },
            targets: &[],
            run: run_nothing,
        };
        let mut handlers = app::DECLARATIONS.handlers.to_vec();
        handlers.push(on_mars);
        let executor = Executor::new(
            Declarations {
                handlers: leak(handlers),
                calendars: leak(vec![MWF, SUNDAYS, *mars]),
                ..app::DECLARATIONS
            },
            app::catalog(),
        )?;
        let mut app = db.connect_as(Role::App).await?;
        let created = executor
            .create_root(
                &mut app,
                ROOT_A,
                "",
                BOSS,
                "boss",
                Identity {
                    iss: ISSUER,
                    sub: "boss",
                },
            )
            .await;
        let message = format!("{}", created.as_ref().err().ok_or("created")?);
        assert!(
            message.contains("mars") && message.contains("Mars/Olympus"),
            "{message}"
        );
        db.drop().await
    })
}

#[test]
fn the_executor_refuses_a_calendar_it_cannot_trust() -> TestResult {
    // Every day in the weekend, written by hand.
    let no_day = CalendarMeta {
        name: "no_day",
        weekend: 0x7f,
        ..EVERY_DAY
    };
    let refused = Executor::new(
        Declarations {
            calendars: leak(vec![MWF, SUNDAYS, no_day]),
            ..app::DECLARATIONS
        },
        app::catalog(),
    );
    let message = format!("{}", refused.as_ref().err().ok_or("accepted")?);
    assert!(message.contains("no_day"), "{message}");
    // A calendar a handler uses but the declarations do not list.
    let refused = Executor::new(
        Declarations {
            calendars: leak(vec![MWF]),
            ..app::DECLARATIONS
        },
        app::catalog(),
    );
    let message = format!("{}", refused.as_ref().err().ok_or("accepted")?);
    assert!(
        message.contains("far_away") && message.contains("sundays"),
        "{message}"
    );
    // Listed under its name, but not the same calendar (a shadow).
    let shadow = CalendarMeta {
        zone: "Etc/GMT+1",
        ..SUNDAYS
    };
    let refused = Executor::new(
        Declarations {
            calendars: leak(vec![MWF, shadow]),
            ..app::DECLARATIONS
        },
        app::catalog(),
    );
    assert!(refused.is_err(), "a shadow calendar was accepted");
    Ok(())
}

// ---------------------------------------------------------------------
// Review 2 of R2 (D-0068 revised, D-0070, D-0071).

impl Office {
    /// Sets `ticks_since` of `root`'s index row, as the app (D-0066).
    async fn set_ticks_since(&mut self, root: RootId, since: i64) -> TestResult {
        let tx = begin_root(&mut self.app, root).await?;
        tx.execute("UPDATE aprumo.work_index SET ticks_since = $1", &[&since])
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[test]
fn rows_of_an_after_enter_the_queue_only_when_it_has_room() -> TestResult {
    run(async {
        let mut s = office().await?;
        s.request(ROOT_A).await?;
        s.request(ROOT_A).await?;
        // Four rows of an `after`, all due now (as `after: 1s` would be).
        s.age_rows(ROOT_A, "remind_later", 31).await?;
        s.age_rows(ROOT_A, "escalate_sla", 8 * 24 * 60).await?;
        assert_eq!(s.counters(ROOT_A).await?, (0, 4));
        // A full queue: none of them enters it, none runs; they wait.
        s.set_pending(ROOT_A, MAX_PENDING_PER_ROOT).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.rows(), 0, "{report:?}");
        assert_eq!(s.counters(ROOT_A).await?, (MAX_PENDING_PER_ROOT, 4));
        for handler in ["remind_later", "escalate_sla"] {
            let rows = s.rows(ROOT_A, handler).await?;
            assert!(rows.iter().all(|r| r.0 == "pending"), "{rows:?}");
        }
        // Room for one: each enters as one leaves, never past the ceiling.
        s.set_pending(ROOT_A, MAX_PENDING_PER_ROOT - 1).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.done, 4, "{report:?}");
        assert_eq!(s.counters(ROOT_A).await?, (MAX_PENDING_PER_ROOT - 1, 0));
        s.db.drop().await
    })
}

#[test]
fn an_older_process_that_wins_and_exits_leaves_the_skip_visible() -> TestResult {
    run(async {
        let mut s = office().await?;
        let settings = settings(PARTITION)?;
        // The 04:00 binary realigns; then an old 03:00 process restarts
        // (later) and wins back; then it exits.
        let new = later(nightly_at("0 4 * * *")?).await?;
        worker::run_round(&mut s.worker, &new, &settings).await?;
        let old = later(app::DECLARATIONS).await?;
        worker::run_round(&mut s.worker, &old, &settings).await?;
        drop(old);
        // The 04:00 binary does not fire nor rewrite what it reads
        // differently: its report says so, and so does the read, every
        // time it is asked.
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let report = worker::run_round(&mut s.worker, &new, &settings).await?;
        assert_eq!((report.ticks, report.skipped_ticks), (0, 1), "{report:?}");
        for _ in 0..2 {
            worker::run_round(&mut s.worker, &new, &settings).await?;
            let skipped = worker::skipped_ticks(&mut s.worker, &new, ROOT_A).await?;
            assert_eq!(skipped, ["nightly"]);
        }
        // Restarted after the old one exited, it realigns and fires.
        let restarted = later(nightly_at("0 4 * * *")?).await?;
        worker::run_round(&mut s.worker, &restarted, &settings).await?;
        let next = s.schedules(ROOT_A).await?[1].1;
        assert_eq!(
            next.rem_euclid(MICROS_PER_DAY),
            4 * 3_600 * MICROS_PER_SECOND
        );
        s.db.drop().await
    })
}

#[test]
fn a_since_ahead_of_the_database_clock_is_ignored() -> TestResult {
    run(async {
        let mut s = office().await?;
        let settings = settings(PARTITION)?;
        // A process whose clock ran a day ahead aligned this root.
        let ahead = db_now(&s.app).await? + MICROS_PER_DAY;
        s.set_ticks_since(ROOT_A, ahead).await?;
        // A process started now, with the 04:00 cron, still realigns.
        let new = later(nightly_at("0 4 * * *")?).await?;
        worker::run_round(&mut s.worker, &new, &settings).await?;
        let next = s.schedules(ROOT_A).await?[1].1;
        assert_eq!(
            next.rem_euclid(MICROS_PER_DAY),
            4 * 3_600 * MICROS_PER_SECOND
        );
        s.db.drop().await
    })
}

#[test]
fn a_root_from_before_0_3_is_scheduled_by_executor_schedule_not_by_the_worker() -> TestResult {
    run(async {
        let mut s = office_with(app::DECLARATIONS, &[]).await?;
        // A root as 0.2 left it: no index row, no schedule.
        let tx = begin_root(&mut s.app, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, '')",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        tx.commit().await?;
        // The worker cannot find it (documented): nothing happens.
        let settings = settings(PARTITION)?;
        let report = worker::run_round(&mut s.worker, &s.executor, &settings).await?;
        assert_eq!(report, Report::default());
        assert!(s.schedules(ROOT_A).await?.is_empty());
        // Executor::schedule, once, writes its index row and schedules.
        assert_eq!(s.executor.schedule(&mut s.app, ROOT_A).await?, 2);
        assert_eq!(s.schedules(ROOT_A).await?.len(), 2);
        // From then on the worker finds it.
        age_tick(&mut s, ROOT_A, "nightly", 1).await?;
        let report = worker::run_round(&mut s.worker, &s.executor, &settings).await?;
        assert_eq!(report.ticks, 1, "{report:?}");
        s.db.drop().await
    })
}

#[test]
fn create_root_writes_the_index_row_even_without_a_tick() -> TestResult {
    run(async {
        let handlers: Vec<HandlerRun> = app::DECLARATIONS
            .handlers
            .iter()
            .filter(|h| matches!(h.meta.on, On::Event(_)))
            .copied()
            .collect();
        let mut s = office_with(
            Declarations {
                handlers: leak(handlers),
                ..app::DECLARATIONS
            },
            &[ROOT_A],
        )
        .await?;
        assert_eq!(s.counters(ROOT_A).await?, (0, 0));
        assert_eq!(s.index(ROOT_A).await?.1, None);
        s.db.drop().await
    })
}

// ---------------------------------------------------------------------
// After review 3 of R2 (D-0072).

#[test]
fn a_skipped_schedule_goes_to_the_back_of_the_round() -> TestResult {
    run(async {
        let mut s = office().await?;
        let settings = settings(PARTITION)?;
        // The 04:00 binary aligns; the 03:00 one (s.executor) is older.
        let new = later(nightly_at("0 4 * * *")?).await?;
        worker::run_round(&mut s.worker, &new, &settings).await?;
        // Its schedule, long overdue for the old binary.
        age_tick(&mut s, ROOT_A, "nightly", 48).await?;
        let report = s.work(ROOT_A).await?;
        assert_eq!(report.skipped_ticks, 1, "{report:?}");
        // A handler row due now in the same root would be found by its
        // own due time; the skipped schedule is not ahead of anything:
        // at least SKIPPED_TICK_BACKOFF from now.
        let now = db_now(&s.app).await?;
        let index = s.index(ROOT_A).await?.1.ok_or("no next_tick")?;
        let backoff = i64::try_from(worker::SKIPPED_TICK_BACKOFF.as_micros())?;
        let morning = s.schedules(ROOT_A).await?[0].1;
        let back = now + backoff - MICROS_PER_SECOND;
        assert!(index >= back.min(morning), "{index} {now}");
        // The schedule itself is untouched: the binary that reads it the
        // same way fires the missed firing.
        let report = worker::run_pending(&mut s.worker, &new, &settings, ROOT_A).await?;
        assert_eq!(report.ticks, 1, "{report:?}");
        s.db.drop().await
    })
}
