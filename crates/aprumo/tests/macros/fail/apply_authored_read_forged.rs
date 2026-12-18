// `Authored::__aprumo_read` is how the base gives a value its authors:
// an `apply` that calls it to make up authors does not compile (names
// starting with `__aprumo` are reserved there too; review R4).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Ticket {
    attrs: { body: Text init "" },
    permissions: { read: desk, reference: desk, create: desk },
    ops: [write],
}}
define_operation! { write on Ticket, group: desk,
    input: { body: Text max 50 },
    apply: |t, input| t.set_body(::aprumo::provenance::Authored::__aprumo_read(
        input.body.to_string(),
        ::aprumo::provenance::Authors::Listed(::std::collections::BTreeSet::new()),
    )),
}
define_role! { clerk: [desk, staff] }
catalog! {
    types: [Ticket],
    operations: [ticket.write],
    roles: [clerk],
    role_admin: staff,
}

fn main() {}
