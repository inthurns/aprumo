// Design §14, the comment with mentions: each person mentioned gets the
// comment in the inbox. Needs `deliver` (0.3, milestone R3) and a target
// along a `ref` Link, which `Tainted` opens (0.3, milestone R4).
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Post { attrs: { title: Text }, permissions: { read: commenting, reference: commenting } } }
define_type! { Comment {
    attrs: { body: Text },
    parent: Post,
    permissions: { read: commenting, create: commenting },
    ops: [post],
}}
define_link! { Mention: Comment -> Person, ref }
define_operation! { post on Comment, group: commenting, creates: true,
    input: { body: Text max 2000 personal, post: Id, mentions: [Id] max 20 },
    uses: {
        post: input.post => create,
        who: input.mentions[] in root.Person max 20 => reference + link(Mention),
    },
    triggers: [notify_mention],
    apply: |comment, input, _post, who| {
        comment.set_body(input.body.clone());
        for person in who.iter() {
            person.link_mention();
        }
    },
}
define_handler! { notify_mention, on: Mention.created, as: causer,
    uses: { c: self => read, to: c.links(Mention).to => reference },
    do: |_ev, _c, to| deliver(to, fields: [body], channel: inbox),
}
define_role! { member: [commenting, staff] }
catalog! {
    types: [Post, Comment],
    links: [Mention],
    operations: [comment.post],
    roles: [member],
    handlers: [notify_mention],
    role_admin: staff,
}

fn main() {}
