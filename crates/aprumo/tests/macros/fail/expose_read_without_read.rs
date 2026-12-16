// `expose: http(read)` needs a declared `read`: reading is authorized by it.
use aprumo::define_type;

define_type! { Note {
    attrs: { body: Text },
    permissions: { create: notes },
    expose: http(read),
}}

fn main() {}
