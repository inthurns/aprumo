// `writes_access` lists only `access` attributes of the Operation's type.
use aprumo::{define_operation, define_type};

define_type! { Account {
    attrs: { balance: Int, frozen: Bool access init false },
    ops: [freeze],
}}
define_operation! { freeze on Account, group: accounts,
    writes_access: [balance],
    apply: |account, _input| account.set_balance(0),
}

fn main() {}
