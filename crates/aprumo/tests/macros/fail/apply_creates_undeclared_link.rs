use aprumo::{define_link, define_operation, define_type};

define_type! { Comment { attrs: { body: Text }, ops: [create] } }
define_link! { Mention: Comment -> Person, ref }
define_operation! { create on Comment, group: commenting,
    uses: { who: input.mentions[] in root.Person max 20 => reference },
    apply: |c, who| { c.link_all(Mention, who) },
}

fn main() {}
