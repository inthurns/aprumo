use aprumo::{catalog, define_calendar, define_handler, define_operation, define_role, define_type};

define_type! { Approval {
    attrs: { escalated: Bool init false },
    permissions: { read: approvals, create: approvals },
    ops: [request, escalate],
}}
define_operation! { request on Approval, group: approvals, creates: true,
    triggers: [],
}
define_operation! { escalate on Approval, group: approvals, callers: [Person, System],
    apply: |approval, _input| approval.set_escalated(true),
}
define_role! { manager: [approvals, staff] }
define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }
// The calendar whose zone the cron reads is listed in `calendars`.
define_handler! { nightly, on: Tick("0 9 * * 1-5", tz: br), as: system(owner: manager, ops: []),
    do: |_ev| Ok(()),
}
catalog! {
    types: [Approval],
    links: [],
    operations: [approval.request, approval.escalate],
    roles: [manager],
    handlers: [nightly],
    calendars: [],
    role_admin: staff,
}

fn main() {}
