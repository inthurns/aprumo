use aprumo::{define_operation, define_type};

define_type! { Comment { permissions: { read: g, reference: g },  attrs: { body: Text }, ops: [post] } }
define_operation! { post on Comment, group: commenting,
    input: { mentions: Id },
    uses: { who: input.mentions[] in root.Person => reference },
}

fn main() {}
