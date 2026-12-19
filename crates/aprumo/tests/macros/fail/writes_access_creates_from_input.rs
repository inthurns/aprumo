// Creating an Object with an `access` attribute given by the input writes
// it: the Operation declares it in `writes_access`.
use aprumo::{define_operation, define_type};

define_type! { Account {
    attrs: { number: Text, frozen: Bool access },
    permissions: { create: accounts },
    ops: [open],
}}
define_operation! { open on Account, group: accounts, creates: true,
    input: { number: Text max 20, frozen: Bool },
}

fn main() {}
