// A `deliver` names at most `MAX_DELIVER_FIELDS` (16) attributes: 17 do
// not compile, and the error says both numbers.
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Note {
    attrs: { body: Text init "", f0: Text init "", f1: Text init "", f2: Text init "", f3: Text init "", f4: Text init "", f5: Text init "", f6: Text init "", f7: Text init "", f8: Text init "", f9: Text init "", f10: Text init "", f11: Text init "", f12: Text init "", f13: Text init "", f14: Text init "", f15: Text init "", f16: Text init "" },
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
            deliver(person.if_authored_by_causer()?, fields: [f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15, f16], channel: inbox)?;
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
