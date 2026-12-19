// `agents:` takes `allow`, `confirm` or `never` (omitted is `never`).
use aprumo::{define_operation, define_type};

define_type! { Note { attrs: { body: Text }, ops: [edit] } }
define_operation! { edit on Note, group: notes, agents: sometimes }

fn main() {}
