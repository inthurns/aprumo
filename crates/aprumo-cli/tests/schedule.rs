//! `base explain`, `base check` and `base fix` on `after`, calendars and
//! `Tick` (plan 0.3, D5, RV-35).

use aprumo_cli::check::{Finding, check_sources};
use aprumo_cli::explain::explain_at;
use aprumo_cli::fix::fix_sources;

mod app {
    use aprumo::{
        catalog, define_calendar, define_handler, define_operation, define_role, define_type,
    };

    define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }

    define_type! { Approval {
        attrs: { escalated: Bool init false },
        permissions: { read: approvals, create: approvals },
        ops: [request, escalate],
    }}
    define_operation! { request on Approval, group: approvals, creates: true,
        triggers: [escalate_sla],
    }
    define_operation! { escalate on Approval, group: approvals, callers: [Person, System],
        apply: |approval, _input| approval.set_escalated(true),
    }
    define_handler! { escalate_sla, on: Approval.created, after: 2 business_days(br),
        as: system(owner: manager, ops: [approval.escalate]),
        uses: { a: self => reference },
        do: |_ev, a| op!(approval.escalate, a),
    }
    define_handler! { nightly, on: Tick("0 3 * * *"), as: system(owner: manager, ops: []),
        do: |_ev| Ok(()),
    }
    define_handler! { morning, on: Tick("30 9 * * 1-5", tz: br),
        as: system(owner: manager, ops: []),
        do: |_ev| Ok(()),
    }
    define_role! { manager: [approvals, staff] }
    catalog! {
        types: [Approval],
        links: [],
        operations: [approval.request, approval.escalate],
        roles: [manager],
        handlers: [escalate_sla, nightly, morning],
        calendars: [br],
        role_admin: staff,
    }
}

/// Friday 2026-12-18 12:00 UTC.
const NOW: i64 = 1_797_595_200;

fn explain(name: &str) -> String {
    explain_at(name, &app::DECLARATIONS, &app::catalog(), None, NOW).unwrap_or_default()
}

#[test]
fn explain_shows_the_next_firing_of_a_tick() {
    let text = explain("nightly");
    assert!(
        text.contains("on: Tick(\"0 3 * * *\") (a schedule, not an Event)"),
        "{text}"
    );
    assert!(text.contains("next firing: 2026-12-19 03:00 UTC"), "{text}");
    // In a calendar's zone the instant is the database's to tell.
    let text = explain("morning");
    assert!(
        text.contains("on: Tick(\"30 9 * * 1-5\", tz: br)"),
        "{text}"
    );
    assert!(text.contains("in America/Sao_Paulo (local time"), "{text}");
    assert!(text.contains("its holidays end at 2027-01-01"), "{text}");
}

#[test]
fn explain_shows_an_after_and_its_calendar() {
    let text = explain("escalate_sla");
    assert!(
        text.contains("after: 2 business days of calendar br after its Event"),
        "{text}"
    );
    let text = explain("br");
    assert!(text.contains("calendar br"), "{text}");
    assert!(text.contains("weekend: sat, sun"), "{text}");
    assert!(text.contains("zone: America/Sao_Paulo"), "{text}");
    assert!(
        text.contains("holidays: 14; its holidays end at 2027-01-01"),
        "{text}"
    );
    assert!(text.contains("used by: escalate_sla, morning"), "{text}");
}

#[test]
fn a_calendar_outside_the_catalog_is_found() {
    let sources = [(
        "src/calendars.rs".to_owned(),
        "aprumo::define_calendar! { us, weekend: [sat, sun], holidays: \"us.txt\", tz: \"America/New_York\" }"
            .to_owned(),
    )];
    let findings = check_sources(&sources, &app::DECLARATIONS, &app::catalog(), None);
    assert!(
        findings.contains(&Finding::NotListed {
            file: "src/calendars.rs".into(),
            macro_name: "define_calendar".into(),
            name: "us".into(),
        }),
        "{findings:?}"
    );
}

#[test]
fn fix_reads_a_tick_and_no_operation_lists_it() {
    let sources = vec![(
        "app.rs".to_owned(),
        r#"
define_operation! { request on Approval, group: approvals, creates: true,
    triggers: [escalate_sla],
}
define_handler! { escalate_sla, on: Approval.created, after: 2 business_days(br),
    as: system(owner: manager, ops: [approval.escalate]),
    uses: { a: self => reference },
    do: |_ev, a| op!(approval.escalate, a),
}
define_handler! { nightly, on: Tick("0 3 * * *"), as: system(owner: manager, ops: []),
    do: |_ev| Ok(()),
}
catalog! {
    operations: [approval.request],
    handlers: [escalate_sla, nightly],
}
"#
        .to_owned(),
    )];
    let (changed, fixed, unreadable) = fix_sources(&sources);
    assert!(unreadable.is_empty(), "{unreadable:?}");
    assert!(
        changed.is_empty() && fixed.is_empty(),
        "{changed:?} {fixed:?}"
    );
}
