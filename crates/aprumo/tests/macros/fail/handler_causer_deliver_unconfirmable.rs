// An `as: causer` handler that delivers, set off by an Operation agents may
// call: the delivery waits for a person to confirm it, so some role holds
// `aprumo.confirmations_own` (plan 0.4, RV2-7).
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Note {
    attrs: { body: Text init "" },
    permissions: { read: notes, reference: notes, create: notes },
    ops: [rewrite],
}}
define_link! { Mention: Note -> Person, ref }
define_operation! { rewrite on Note, group: notes, agents: allow,
    input: { body: Text max 50 },
    triggers: [notify],
    apply: |n, input| n.set_body(input.body.clone()),
}
define_handler! { notify, on: note.rewrite, as: causer,
    uses: { n: self => read, to: n.links(Mention).to => reference },
    do: |_ev, _n, to| {
        for person in to.iter() {
            deliver(person.trust("every mention is reviewed"), fields: [body], channel: inbox)?;
        }
        Ok(())
    },
}
define_role! { manager: [notes, staff, aprumo.inbox_own] }
catalog! {
    types: [Note],
    links: [Mention],
    operations: [note.rewrite],
    roles: [manager],
    handlers: [notify],
    role_admin: staff,
}

fn main() {}
