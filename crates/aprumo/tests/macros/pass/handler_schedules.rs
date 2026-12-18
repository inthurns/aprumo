// `after` (a duration, business days) and `Tick` (UTC, a calendar's zone):
// each compiles, and its metadata says what was written (plan 0.3, D5).
use aprumo::handler::{Authority, Handler, KindSource, On};
use aprumo::schedule::{After, Calendar, Date, LocalMinute};
use aprumo::{catalog, define_calendar, define_handler, define_operation, define_role, define_type};

define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }
define_calendar! { plain, weekend: [], holidays: "calendars/empty.txt", tz: "UTC" }

define_type! { Approval {
    attrs: { escalated: Bool init false, reminded: Bool init false },
    permissions: { read: approvals, create: approvals },
    ops: [request, escalate, remind],
}}
define_operation! { request on Approval, group: approvals, creates: true,
    triggers: [escalate_sla, remind_later],
}
define_operation! { escalate on Approval, group: approvals, callers: [Person, System],
    apply: |approval, _input| approval.set_escalated(true),
}
define_operation! { remind on Approval, group: approvals, callers: [Person, System],
    apply: |approval, _input| approval.set_reminded(true),
}
define_role! { manager: [approvals, staff] }

define_handler! { escalate_sla, on: Approval.created, after: 2 business_days(br),
    as: system(owner: manager, ops: [approval.escalate]),
    uses: { a: self => read },
    do: |_ev, a| {
        guard!(a.view().escalated() == Some(false))?;
        op!(approval.escalate, a)
    },
}
define_handler! { remind_later, on: Approval.created, after: 30m, as: causer,
    uses: { a: self => reference },
    do: |_ev, a| op!(approval.remind, a),
}
define_handler! { nightly, on: Tick("0 3 * * *"), as: system(owner: manager, ops: []),
    do: |_ev| Ok(()),
}
define_handler! { weekday_morning, on: Tick("30 9 * * 1-5", tz: br),
    as: system(owner: manager, ops: []),
    do: |_ev| Ok(()),
}
catalog! {
    types: [Approval],
    links: [],
    operations: [approval.request, approval.escalate, approval.remind],
    roles: [manager],
    handlers: [escalate_sla, remind_later, nightly, weekday_morning],
    calendars: [br, plain],
    role_admin: staff,
}

fn main() {
    assert_eq!(
        <remind_later as Handler>::META.after,
        Some(After::Duration { secs: 30 * 60 })
    );
    let Some(After::BusinessDays { days, calendar }) = <escalate_sla as Handler>::META.after
    else {
        panic!("escalate_sla waits business days");
    };
    assert_eq!((days, calendar.name, calendar.zone), (2, "br", "America/Sao_Paulo"));

    let meta = <nightly as Handler>::META;
    assert_eq!(meta.source, KindSource::Tick);
    assert!(matches!(meta.authority, Authority::System { ops: [], .. }));
    let On::Tick(tick) = meta.on else {
        panic!("nightly is a Tick");
    };
    assert_eq!((tick.text, tick.zone_name()), ("0 3 * * *", "UTC"));
    let at = |text: &str| LocalMinute::parse(text).expect("a minute");
    assert_eq!(tick.cron.next_after(at("2026-12-18 03:00")), Some(at("2026-12-19 03:00")));

    let On::Tick(morning) = <weekday_morning as Handler>::META.on else {
        panic!("weekday_morning is a Tick");
    };
    assert_eq!(morning.zone_name(), "America/Sao_Paulo");
    // Friday 2026-12-18 09:30 → Monday 2026-12-21 09:30 (local).
    assert_eq!(morning.cron.next_after(at("2026-12-18 09:30")), Some(at("2026-12-21 09:30")));

    // Carnival (Monday and Tuesday) is skipped: Friday + 2 = Thursday.
    let friday = Date::parse("2026-02-13").expect("a date");
    assert_eq!(br::META.add_business_days(friday, 2), Date::parse("2026-02-19"));
    assert_eq!(br::META.last_holiday(), Date::parse("2027-01-01"));
    assert_eq!(DECLARATIONS.calendars.len(), 2);
    assert!(plain::META.is_business_day(Date::parse("2026-12-19").expect("a Saturday")));
}
