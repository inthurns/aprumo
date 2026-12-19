// `agents: confirm` writing through an Operation that declares
// `writes_access`: the same refusal, through the nested one.
use aprumo::{define_link, define_operation, define_type};

define_type! { Account {
    attrs: { number: Text display, frozen: Bool access init false },
    permissions: { read: accounts, reference: accounts },
    ops: [freeze],
}}
define_type! { Desk {
    attrs: { name: Text display },
    ops: [lock],
}}
define_link! { Holds: Desk -> Account, ref }
define_operation! { freeze on Account, group: accounts, agents: allow,
    writes_access: [frozen],
    apply: |account, _input| account.set_frozen(true),
}
define_operation! { lock on Desk, group: accounts, agents: confirm,
    uses: { accounts: self.links(Holds).to => read + account.freeze },
    apply: |_desk, _input, accounts| for a in accounts.iter() { a.freeze(AccountFreezeInput {}); },
}

fn main() {}
