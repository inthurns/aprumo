// An Operation's own path never starts with a prefix of the base.
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Note {
    attrs: { body: Text },
    permissions: { read: notes },
    ops: [touch],
}}
define_operation! { touch on Note, group: notes, expose: http(path: "/views/{id}/touch") }
define_role! { admin: [notes, staff] }

catalog! {
    types: [Note],
    links: [],
    operations: [note.touch],
    roles: [admin],
    role_admin: staff,
}

fn main() {}
