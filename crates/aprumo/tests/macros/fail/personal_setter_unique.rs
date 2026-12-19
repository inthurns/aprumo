// (b) `agents: confirm` with a `personal` field on a type with a unique
// attribute a setter may write: the macro does not follow the value in
// `apply` (an over-approximation).
use aprumo::{define_operation, define_type};

define_type! { Customer {
    attrs: { name: Text display, tax_id: Text unique(lookup), note: Text init "" },
    ops: [annotate],
}}
define_operation! { annotate on Customer, group: crm, agents: confirm,
    input: { note: Text max 50 personal },
    apply: |customer, input| customer.set_note(input.note.clone()),
}

fn main() {}
