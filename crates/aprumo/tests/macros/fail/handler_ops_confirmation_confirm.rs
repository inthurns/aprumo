// `aprumo.confirmation.confirm` is no Operation of the app: a handler
// never lists it (RV2-29).
use aprumo::{define_handler, define_operation, define_type};

define_type! { Note { attrs: { body: Text init "" }, ops: [edit] } }
define_operation! { edit on Note, group: notes,
    input: { body: Text max 50 },
    apply: |n, input| n.set_body(input.body.clone()),
}
define_handler! { h, on: note.edit, as: system(owner: clerk, ops: [aprumo.confirmation.confirm]),
    uses: { n: self => reference },
    do: |_ev, _n| Ok(()),
}

fn main() {}
