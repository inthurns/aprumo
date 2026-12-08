use aprumo::{define_link, define_operation, define_type};

define_type! { Comment { permissions: { read: g, reference: g },  attrs: { body: Text }, ops: [edit] } }
define_link! { Mention: Comment -> Person, ref }
define_operation! { edit on Comment, group: commenting,
    input: { person: Id },
    uses: { who: input.person => reference + link(Mention) },
    apply: |c, _input, who| { c.unlink(&Mention, who) },
}

fn main() {}
