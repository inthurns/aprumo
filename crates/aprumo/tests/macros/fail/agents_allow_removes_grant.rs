// `agents: allow` on an Operation that removes a `grant` Link: removing
// who may do what is structural too (plan 0.4, D2).
use aprumo::{define_link, define_operation, define_type};

define_type! { Folder {
    attrs: { name: Text display },
    permissions: { read: editing, reference: editing },
    ops: [tidy],
}}
define_link! { Share: Folder -> Person, grant(editing) }
define_operation! { tidy on Folder, group: editing, agents: allow,
    input: { who: Id },
    uses: { who: input.who => reference + unlink(Share) },
    apply: |_folder, _input, who| who.unlink_share(),
}

fn main() {}
