// `agents: confirm` and no role with `aprumo.confirmations_own`: nobody
// could confirm what an agent proposes (R13).
use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Transfer {
    attrs: { amount: Int display },
    permissions: { read: payments, reference: payments },
    ops: [appoint],
}}
define_link! { Approver: Transfer -> Person, ref, cedar_attr: role("approvers"), requires: [appoint(from)] }
define_operation! { appoint on Transfer, group: payments, agents: confirm,
    input: { approver: Id },
    uses: { who: input.approver => reference + link(Approver) },
    apply: |_transfer, _input, who| who.link_approver(),
}
define_role! { teller: [payments, staff] }
catalog! {
    types: [Transfer],
    links: [Approver],
    operations: [transfer.appoint],
    roles: [teller],
    role_admin: staff,
}

fn main() {}
