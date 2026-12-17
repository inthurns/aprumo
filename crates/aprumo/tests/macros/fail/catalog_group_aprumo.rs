// A group is a name too: `aprumo.*` groups are the base's (RV-15).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Note {
    attrs: { body: Text },
    permissions: { read: aprumo_notes, create: aprumo_notes },
    ops: [post],
}}
define_operation! { post on Note, group: aprumo_notes, creates: true,
    input: { body: Text max 100 },
    apply: |note, input| note.set_body(input.body.clone()),
}
define_role! { writer: [aprumo_notes, staff] }
catalog! {
    types: [Note],
    links: [],
    operations: [note.post],
    roles: [writer],
    role_admin: staff,
}

fn main() {}
