// Creating an Object needs the type's `create` permission, written.
use aprumo::{define_operation, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
    ops: [open],
}}
define_operation! { open on Account, group: accounts, creates: true,
    input: { number: Text max 20 },
}

fn main() {}
