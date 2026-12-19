// `agents: allow` on an Operation that creates a structural Link (here a
// `cedar_attr: role`): an agent may not run it unless a person confirms
// (plan 0.4, D2).
use aprumo::{define_link, define_operation, define_type};

define_type! { Transfer {
    attrs: { amount: Int display },
    permissions: { read: payments, reference: payments },
    ops: [appoint],
}}
define_link! { Approver: Transfer -> Person, ref, cedar_attr: role("approvers"), requires: [appoint(from)] }
define_operation! { appoint on Transfer, group: payments, agents: allow,
    input: { approver: Id },
    uses: { who: input.approver => reference + link(Approver) },
    apply: |_transfer, _input, who| who.link_approver(),
}

fn main() {}
