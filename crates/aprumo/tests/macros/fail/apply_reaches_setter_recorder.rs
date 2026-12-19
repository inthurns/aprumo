// The setters' recorder is out of reach of `apply`.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [freeze] } }
define_operation! { freeze on Account, group: g,
    apply: |account, _input| {
        let setters: &AccountSet<'_, AccountFreeze> = &account;
        let _ = setters.0;
    },
}

fn main() {}
