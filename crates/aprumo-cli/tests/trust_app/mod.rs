//! An app whose handlers `.trust`, one written by `macro_rules!` (review
//! R4-5): `base check` reads the `.trust`s from the catalog.

use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Ticket {
    attrs: { title: Text unique(lookup), note: Text init "" },
    permissions: { read: desk, reference: desk, create: desk },
    ops: [open, cite, mark],
}}
define_link! { Cites: Ticket -> Ticket, ref }
define_operation! { open on Ticket, group: desk, creates: true,
    input: { title: Text max 50 },
}
define_operation! { cite on Ticket, group: desk,
    input: { other: Id },
    uses: { other: input.other => reference + link(Cites) },
    triggers: [vouched, relayed],
    apply: |_t, _input, other| other.link_cites(),
}
define_operation! { mark on Ticket, group: desk, callers: [Person, System],
    input: { note: Text max 50 },
    apply: |t, input| t.set_note(input.note.to_string()),
}
define_handler! { vouched, on: ticket.cite, as: system(owner: lead, ops: [ticket.mark]),
    uses: { t: self => reference, cited: t.links(Cites).to => reference },
    do: |_ev, _t, cited| {
        for other in cited.iter() {
            op!(ticket.mark, other.trust("a lead reviews every citation"), TicketMarkInput { note: "seen".to_owned() })?;
        }
        Ok(())
    },
}
// A handler a macro writes: no source scan sees its `.trust`.
macro_rules! trusting {
    ($name:ident) => {
        define_handler! { $name, on: ticket.cite, as: system(owner: lead, ops: [ticket.mark]),
            uses: { t: self => reference, cited: t.links(Cites).to => reference },
            do: |_ev, _t, cited| {
                for other in cited.iter() {
                    op!(ticket.mark, other.trust("relayed by a lead"), TicketMarkInput { note: "relayed".to_owned() })?;
                }
                Ok(())
            },
        }
    };
}
trusting!(relayed);
define_role! { lead: [desk, staff] }
catalog! {
    types: [Ticket],
    links: [Cites],
    operations: [ticket.open, ticket.cite, ticket.mark],
    roles: [lead],
    handlers: [vouched, relayed],
    role_admin: staff,
}
