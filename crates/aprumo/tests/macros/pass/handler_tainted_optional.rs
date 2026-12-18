// Passing over a tainted target without stopping the run (review R4-7):
// `authored_by_causer()` and `trusted()` give the handle, or nothing.
use aprumo::{catalog, define_handler, define_link, define_operation, define_role, define_type};

define_type! { Ticket {
    attrs: { title: Text unique(lookup), note: Text init "" },
    permissions: { read: desk, reference: desk, create: desk },
    ops: [open, cite, mark, point, about],
}}
define_link! { Cites: Ticket -> Ticket, ref }
define_operation! { open on Ticket, group: desk, creates: true,
    input: { title: Text max 50 },
}
define_operation! { cite on Ticket, group: desk,
    input: { other: Id },
    uses: { other: input.other => reference + link(Cites) },
    triggers: [mine, trusted],
    apply: |_t, _input, other| other.link_cites(),
}
define_operation! { mark on Ticket, group: desk, callers: [Person, System],
    input: { note: Text max 50 },
    apply: |t, input| t.set_note(input.note.clone()),
}
// Cites an Object by id, finding nothing by it.
define_operation! { about on Ticket, group: desk, callers: [Person, System],
    input: { about: Id },
    apply: |t, _input| t.set_note("about".to_owned()),
}
// Finds a ticket by its title: `input.title` is a path of it (RV-29).
define_operation! { point on Ticket, group: desk, callers: [Person, System],
    input: { title: Text max 50 },
    uses: { other: root.Ticket[title == input.title] => reference },
}
define_handler! { mine, on: ticket.cite, as: causer,
    uses: { t: self => reference, cited: t.links(Cites).to => reference },
    do: |_ev, _t, cited| {
        for other in cited.iter() {
            if let Some(other) = other.authored_by_causer() {
                op!(ticket.mark, other, TicketMarkInput { note: "mine".to_owned() })?;
            }
        }
        Ok(())
    },
}
define_handler! { trusted, on: ticket.cite, as: system(owner: lead, ops: [ticket.mark]),
    uses: { t: self => reference, cited: t.links(Cites).to => reference },
    do: |_ev, _t, cited| {
        for other in cited.iter() {
            let Some(other) = other.trusted() else {
                continue;
            };
            op!(ticket.mark, other, TicketMarkInput { note: "seen".to_owned() })?;
        }
        Ok(())
    },
}
define_role! { lead: [desk, staff] }
catalog! {
    types: [Ticket],
    links: [Cites],
    operations: [ticket.open, ticket.cite, ticket.mark, ticket.point, ticket.about],
    roles: [lead],
    handlers: [mine, trusted],
    role_admin: staff,
}

fn main() {}
