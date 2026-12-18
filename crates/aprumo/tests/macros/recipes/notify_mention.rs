// Design §14, the comment with mentions: each person mentioned gets the
// comment in the inbox (`deliver`, 0.3 milestone R3). The mentions are a
// `ref` Link, so each one arrives `Tainted` (milestone R4): the handler
// delivers only to whom the causer itself mentioned, and the members read
// their inbox through `aprumo.inbox_own`. The handler listens on the
// Operation's own Event (`comment.post`), once per comment: on
// `Mention.created` it would run once per mention, each run reaching every
// mention of the comment (a handler on a Link's Event cannot reach just
// the Link of its own Event), so N mentions would send N² messages.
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
define_handler! { notify_mention, on: comment.post, as: causer,
    uses: { c: self => read, to: c.links(Mention).to => reference },
    do: |_ev, _c, to| {
        for person in to.iter() {
            deliver(person.if_authored_by_causer()?, fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
define_role! { member: [commenting, staff, aprumo.inbox_own] }
catalog! {
    types: [Post, Comment],
    links: [Mention],
    operations: [comment.post],
    roles: [member],
    handlers: [notify_mention],
    role_admin: staff,
}

fn main() {}
