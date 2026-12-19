// An Operation on a type with an `access` attribute may write it (its
// `apply` sets any attribute of `self`): structural, so not in a `system`
// handler's `ops` in 0.3 (D7).
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { frozen: Bool access init false, total: Int },
    permissions: { read: sales, create: sales },
    ops: [open, freeze],
}}
define_operation! { open on Account, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |account, input| account.set_total(input.total),
}
define_operation! { freeze on Account, group: review, callers: [Person, System], writes_access: [frozen],
    apply: |account, _input| account.set_frozen(true),
}
define_handler! { h, on: Account.created, as: system(owner: clerk, ops: [account.freeze]),
    uses: { a: self => reference },
    do: |_ev, a| op!(account.freeze, a),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Account],
    links: [],
    operations: [account.open, account.freeze],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
