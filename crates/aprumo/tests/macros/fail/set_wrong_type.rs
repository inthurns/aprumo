// A typed setter takes the attribute's type.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts,
    apply: |account, _input| account.set_frozen("yes"),
}

fn main() {}
