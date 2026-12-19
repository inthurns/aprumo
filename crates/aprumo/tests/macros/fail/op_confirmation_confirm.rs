// `op!(aprumo.confirmation.confirm, ..)`: not an Operation a handler can
// call (RV2-29).
use aprumo::{define_handler, define_operation, define_type};

define_type! { Note { attrs: { body: Text init "" }, ops: [edit] } }
define_operation! { edit on Note, group: notes,
    input: { body: Text max 50 },
    apply: |n, input| n.set_body(input.body.clone()),
}
define_handler! { h, on: note.edit, as: causer,
    uses: { n: self => reference },
    do: |_ev, n| op!(aprumo.confirmation.confirm, n),
}

fn main() {}
