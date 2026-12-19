// `agents: confirm` with `writes_access`: an agent does not write `access`
// attributes in 0.4, confirmed or not.
use aprumo::{define_operation, define_type};

define_type! { Account {
    attrs: { number: Text display, frozen: Bool access init false },
    ops: [freeze],
}}
define_operation! { freeze on Account, group: accounts, agents: confirm,
    writes_access: [frozen],
    apply: |account, _input| account.set_frozen(true),
}

fn main() {}
