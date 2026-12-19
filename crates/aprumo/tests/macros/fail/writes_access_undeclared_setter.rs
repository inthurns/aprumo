// The setter of an `access` attribute exists only for an Operation that
// declares it in `writes_access` (plan 0.4, RV4-1): E0277 at the call.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool access init false }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts,
    apply: |account, _input| account.set_frozen(true),
}

fn main() {}
