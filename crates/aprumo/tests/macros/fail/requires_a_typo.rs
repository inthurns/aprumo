// A typo in `requires`: the error points at the misspelled Operation.
use aprumo::{define_link, define_operation, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
    ops: [open],
}}
define_operation! { open on Account, group: accounts }
define_link! { Holder: Account -> Person, ref, requires: [opne(from)] }

fn main() {}
