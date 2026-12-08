use aprumo::{define_link, define_operation, define_type};

define_type! { Comment { permissions: { read: g, reference: g },  attrs: { body: Text }, ops: [post] } }
define_link! { Mention: Comment -> Person, ref }
define_operation! { post on Comment, group: commenting,
    input: { mentions: [Id] max 20 },
    uses: { who: input.mentions[] in root.Person max 20 => reference },
    apply: |c, _input, who| { c.link_all(Mention, who) },
}

fn main() {}
