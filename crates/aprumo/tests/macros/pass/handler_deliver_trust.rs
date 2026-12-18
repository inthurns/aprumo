// `deliver` to a recipient passed through `.trust("reason")` (plan 0.3, RV-32),
// and with no field (a notice that names only what it is about).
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
    triggers: [h, h2],
    apply: |_n, _input, who| who.link_mention(),
}
define_handler! { h, on: note.mention, as: causer,
    uses: { n: self => read, to: n.links(Mention).to => reference },
    do: |_ev, _n, to| {
        for person in to.iter() {
            deliver(person.trust("every mention is reviewed"), fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
define_handler! { h2, on: note.mention, as: causer,
    uses: { n: self => reference, to: n.links(Mention).to => reference },
    do: |_ev, _n, to| {
        for person in to.iter() {
            if let Some(person) = person.authored_by_causer() {
                deliver(person, fields: [], channel: inbox)?;
            }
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
    handlers: [h, h2],
    role_admin: staff,
}

fn main() {}
