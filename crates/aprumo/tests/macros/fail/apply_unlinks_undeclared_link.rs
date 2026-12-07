use aprumo::{define_link, define_operation, define_type};

define_type! { Comment { attrs: { body: Text }, ops: [edit] } }
define_link! { Mention: Comment -> Person, ref }
define_operation! { edit on Comment, group: commenting,
    uses: { who: input.person => reference + link(Mention) },
    apply: |c, who| { c.unlink(&Mention, who) },
}

fn main() {}
