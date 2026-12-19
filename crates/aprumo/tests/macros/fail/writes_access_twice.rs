// `writes_access` names each attribute once.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool access init false }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts,
    writes_access: [frozen, frozen],
    apply: |account, _input| account.set_frozen(true),
}

fn main() {}
