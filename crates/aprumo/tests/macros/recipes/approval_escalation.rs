// Design §5, the approval that escalates, as it compiles in 0.3 R1a: on
// creation, without the delay (`after` arrives in R2; see escalate_sla.rs).
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Approval {
    attrs: { state: Text init "pending", escalated: Bool init false },
    permissions: { read: approvals, create: approvals },
    ops: [request, escalate],
}}
define_operation! { request on Approval, group: approvals, creates: true,
    triggers: [escalate_sla],
}
define_operation! { escalate on Approval, group: approvals_admin, callers: [Person, System],
    apply: |approval, _input| approval.set_escalated(true),
}
define_handler! { escalate_sla, on: Approval.created, as: system(owner: manager, ops: [approval.escalate]),
    uses: { a: self => read },
    do: |_ev, a| {
        guard!(a.view().state().as_deref() == Some("pending"))?;
        op!(approval.escalate, a)
    },
}
define_role! { manager: [approvals, approvals_admin, staff] }
catalog! {
    types: [Approval],
    links: [],
    operations: [approval.request, approval.escalate],
    roles: [manager],
    handlers: [escalate_sla],
    role_admin: staff,
}

fn main() {}
