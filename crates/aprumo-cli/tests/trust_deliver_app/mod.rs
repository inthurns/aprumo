//! An app whose handler trusts the recipient of a `deliver` (plan 0.3,
//! R3): `base check` reads that `.trust` from the catalog as a
//! `deliver`'s, never an `op!`'s.

use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Note {
    attrs: { body: Text init "" },
    permissions: { read: desk, reference: desk, create: desk },
    ops: [mention],
}}
define_link! { Mention: Note -> Person, ref }
define_operation! { mention on Note, group: desk,
    input: { who: Id },
    uses: { who: input.who => reference + link(Mention) },
    triggers: [notify],
    apply: |_n, _input, who| who.link_mention(),
}
define_handler! { notify, on: note.mention, as: causer,
    uses: { n: self => read, to: n.links(Mention).to => reference },
    do: |_ev, _n, to| {
        for person in to.iter() {
            deliver(person.trust("every mention is reviewed"), fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
define_role! { clerk: [desk, staff, aprumo.inbox_own] }
catalog! {
    types: [Note],
    links: [Mention],
    operations: [note.mention],
    roles: [clerk],
    handlers: [notify],
    role_admin: staff,
}
