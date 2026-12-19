// `agents:` as written (plan 0.4): `never` by name, `allow` with
// `writes_access` (refused at run time for agents in 0.4), and `confirm`
// on targets that are principals, which a confirmation shows by id and
// identities (no `display` needed: RV3-12).
use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { number: Text display, frozen: Bool access init false },
    permissions: { read: accounts, reference: accounts, create: accounts },
    ops: [open, freeze, close, note],
}}
define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder"), requires: [open(from)] }
define_link! { Notary: Account -> Person, ref }
// The holder is a person: shown by id and identities.
define_operation! { open on Account, group: accounts, creates: true, agents: confirm,
    input: { number: Text max 20, holder: Id },
    uses: { holder: input.holder => reference + link(Holder) },
    apply: |_account, _input, holder| holder.link_holder(),
}
define_operation! { freeze on Account, group: accounts, agents: allow,
    writes_access: [frozen],
    apply: |account, _input| account.set_frozen(true),
}
define_operation! { close on Account, group: accounts, agents: never }
// The actor is a principal: shown by id and identities.
define_operation! { note on Account, group: accounts, agents: confirm,
    uses: { me: actor => reference + link(Notary) },
    apply: |_account, _input, me| me.link_notary(),
}
define_role! { teller: [accounts, staff, aprumo.confirmations_own] }
catalog! {
    types: [Account],
    links: [Holder, Notary],
    operations: [account.open, account.freeze, account.close, account.note],
    roles: [teller],
    role_admin: staff,
}

fn main() {}
