// The view has `with_authors()` of its own (plan 0.3, RV-30).
use aprumo::define_type;

define_type! { Note {
    attrs: { with_authors: Text },
    permissions: { read: desk },
}}

fn main() {}
