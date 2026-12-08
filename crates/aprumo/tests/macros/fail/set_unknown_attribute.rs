// `self` sets its attributes through typed setters: an attribute that does
// not exist has no setter.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts,
    apply: |account, _input| account.set_closed(true),
}

fn main() {}
