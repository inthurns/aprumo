use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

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
define_role! { manager: [approvals, staff] }
// Past MAX_AFTER (365 days); the message names the value.
define_handler! { escalate_sla, on: Approval.created, after: 366d,
    as: system(owner: manager, ops: [approval.escalate]),
    uses: { a: self => reference },
    do: |_ev, a| op!(approval.escalate, a),
}
catalog! {
    types: [Approval],
    links: [],
    operations: [approval.request, approval.escalate],
    roles: [manager],
    handlers: [escalate_sla],
    calendars: [],
    role_admin: staff,
}

fn main() {}
