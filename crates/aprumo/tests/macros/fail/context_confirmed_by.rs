// `confirmed_by` is the base's context attribute.
use aprumo::{define_operation, define_type};

define_type! { Note { attrs: { body: Text }, ops: [edit] } }
define_operation! { edit on Note, group: notes,
    context: { confirmed_by: Text },
}

fn main() {}
