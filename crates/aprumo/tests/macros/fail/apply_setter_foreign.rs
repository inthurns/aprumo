// A setter takes the value, an input field or an `Authored` value: nothing
// else can say where a value came from (`Given` is sealed, RV-30).
use aprumo::provenance::{Given, Source};
use aprumo::{catalog, define_operation, define_role, define_type};

struct Clean(String);

impl Given<String> for Clean {
    fn given(self) -> (String, Source) {
        (self.0, Source::Input)
    }
}

define_type! { Ticket {
    attrs: { note: Text init "" },
    permissions: { read: desk, reference: desk, create: desk },
    ops: [mark],
}}
define_operation! { mark on Ticket, group: desk,
    apply: |t, _input| t.set_note(Clean("clean".to_owned())),
}
define_role! { clerk: [desk, staff] }
catalog! {
    types: [Ticket],
    operations: [ticket.mark],
    roles: [clerk],
    role_admin: staff,
}

fn main() {}
