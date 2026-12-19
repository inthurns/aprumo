// (c) `agents: confirm` creating an Object whose unique attribute comes
// from a `personal` field.
use aprumo::{define_operation, define_type};

define_type! { Customer {
    attrs: { name: Text display, tax_id: Text },
    constraints: [unique(tax_id)],
    permissions: { create: crm },
    ops: [register],
}}
define_operation! { register on Customer, group: crm, creates: true, agents: confirm,
    input: { name: Text max 50, tax_id: Text max 20 personal },
}

fn main() {}
