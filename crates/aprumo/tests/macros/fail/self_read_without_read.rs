// The Operation's rule does not read `self`: its attributes need a
// `self => read` target.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, permissions: { read: accounts }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts,
    check: |account, _input| account.view().frozen() == Some(false),
}

fn main() {}
