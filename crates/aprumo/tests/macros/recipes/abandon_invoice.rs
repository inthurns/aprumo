// Design §14, the abandoned invoice: its number is voided (`n.void`, a
// numbering no release plans yet) and the authority told by `call` (0.8).
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Invoice {
    attrs: { number: Int },
    permissions: { read: invoicing, create: invoicing },
    ops: [abandon, void],
}}
define_operation! { abandon on Invoice, group: invoicing, triggers: [inutilizar_sefaz],
    uses: { i: self => read },
    apply: |_invoice, _input, i| n.void(i.view().number()),
}
define_operation! { void on Invoice, group: fiscal, callers: [System] }
define_handler! { inutilizar_sefaz, on: invoice.abandon, as: system(owner: fiscal_role, ops: [invoice.void]),
    uses: { i: self => read },
    do: |_ev, i| call(sefaz.inutilizar, i, on_response: invoice.void),
}
define_role! { fiscal_role: [invoicing, fiscal, staff] }
catalog! {
    types: [Invoice],
    links: [],
    operations: [invoice.abandon, invoice.void],
    roles: [fiscal_role],
    handlers: [inutilizar_sefaz],
    role_admin: staff,
}

fn main() {}
