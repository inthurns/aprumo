// Names starting with `aprumo` belong to the base (RV-15).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { AprumoNote {
    attrs: { body: Text },
    permissions: { read: notes, create: notes },
    ops: [post],
}}
define_operation! { post on AprumoNote, group: notes, creates: true,
    input: { body: Text max 100 },
    apply: |note, input| note.set_body(input.body.clone()),
}
define_role! { writer: [notes, staff] }
catalog! {
    types: [AprumoNote],
    links: [],
    operations: [aprumo_note.post],
    roles: [writer],
    role_admin: staff,
}

fn main() {}
