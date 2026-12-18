use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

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
// `after` delays an Event's handler; a Tick says when in its cron.
define_handler! { nightly, on: Tick("0 3 * * *"), as: system(owner: manager, ops: []), after: 30m,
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
