// A recipient along a `ref` Link arrives `Tainted`: `deliver` takes it only
// cleared (`if_authored_by_causer()?`, `if_trusted()?`) or through
// `.trust("reason")` (plan 0.3, R3).
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Note {
    attrs: { body: Text init "", secret: Text init "" },
    permissions: { read: notes, reference: notes, create: notes },
    ops: [open, mention],
}}
define_link! { Mention: Note -> Person, ref }
define_link! { Guest: Note -> Contact, ref }
define_operation! { open on Note, group: notes, creates: true,
    input: { body: Text max 50 },
    apply: |n, input| n.set_body(input.body.clone()),
}
define_operation! { mention on Note, group: notes,
    input: { who: Id },
    uses: { who: input.who => reference + link(Mention) },
    triggers: [h],
    apply: |_n, _input, who| who.link_mention(),
}
define_handler! { h, on: note.mention, as: causer,
    uses: { n: self => read, to: n.links(Mention).to => reference },
    do: |_ev, _n, to| {
        for person in to.iter() {
            deliver(person, fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
define_role! { writer: [notes, staff, aprumo.inbox_own] }
catalog! {
    types: [Note],
    links: [Mention, Guest],
    operations: [note.open, note.mention],
    roles: [writer],
    handlers: [h],
    role_admin: staff,
}

fn main() {}
