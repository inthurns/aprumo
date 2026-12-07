use aprumo::{define_operation, define_type};

define_type! { Comment { attrs: { body: Text }, ops: [create] } }
define_operation! { create on Comment, group: commenting,
    uses: { who: input.mentions[] in root.Person => reference },
}

fn main() {}
