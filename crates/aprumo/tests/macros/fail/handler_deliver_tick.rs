// A `Tick` has no `self`: it cannot `deliver` (a message is about the
// Object of an Event).
use aprumo::{catalog, define_handler, define_role};

define_handler! { nightly, on: Tick("0 3 * * *"), as: system(owner: manager, ops: []),
    do: |_ev| {
        deliver(nobody, fields: [], channel: inbox)?;
        Ok(())
    },
}
define_role! { manager: [staff, aprumo.inbox_own] }
catalog! {
    types: [],
    links: [],
    operations: [],
    roles: [manager],
    handlers: [nightly],
    role_admin: staff,
}

fn main() {}
