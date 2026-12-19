// An Operation on a type with an `access` attribute, which neither declares
// `writes_access` nor writes the attribute, is still structural for a
// `system` handler (the criterion of 0.3, D7): the type alone decides. It
// stays out of a `system` handler's `ops`.
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { frozen: Bool access init false, total: Int },
    permissions: { read: sales, create: sales },
    ops: [open, bump],
}}
define_operation! { open on Account, group: sales, creates: true,
    input: { total: Int },
    triggers: [h],
    apply: |account, input| account.set_total(input.total),
}
define_operation! { bump on Account, group: review, callers: [Person, System],
    apply: |account, _input| account.set_total(1),
}
define_handler! { h, on: Account.created, as: system(owner: clerk, ops: [account.bump]),
    uses: { a: self => reference },
    do: |_ev, a| op!(account.bump, a),
}
define_role! { clerk: [sales, review, staff] }
catalog! {
    types: [Account],
    links: [],
    operations: [account.open, account.bump],
    roles: [clerk],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
