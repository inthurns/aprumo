// The parent of a new Object is referenced: its type declares `reference`
// (or `read`).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Order { attrs: { note: Text } } }
define_type! { Comment {
    attrs: { body: Text },
    parent: Order,
    permissions: { create: commenting },
    ops: [post],
}}
define_operation! { post on Comment, group: commenting, creates: true,
    input: { body: Text max 2000, order: Id },
    uses: { order: input.order => create },
}
define_role! { writer: [commenting] }
catalog! {
    types: [Order, Comment],
    links: [],
    operations: [comment.post],
    roles: [writer],
    role_admin: commenting,
}

fn main() {}
