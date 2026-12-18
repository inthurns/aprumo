// A helper of the app, outside `apply` (where the macro does not look),
// cannot give a value the authors it likes: the base has no constructor
// of `Authored` that takes authors (R5, the condition of review R4 for
// the 0.3 tag).
use aprumo::provenance::{Authored, Authors};
use aprumo::{catalog, define_operation, define_role, define_type};

fn vouched(body: String) -> Authored<String> {
    Authored::__aprumo_read(body, Authors::Listed(std::collections::BTreeSet::new()))
}

define_type! { Ticket {
    attrs: { body: Text init "" },
    permissions: { read: desk, reference: desk, create: desk },
    ops: [write],
}}
define_operation! { write on Ticket, group: desk,
    input: { body: Text max 50 },
    apply: |t, input| t.set_body(vouched(input.body.to_string())),
}
define_role! { clerk: [desk, staff] }
catalog! {
    types: [Ticket],
    operations: [ticket.write],
    roles: [clerk],
    role_admin: staff,
}

fn main() {}
