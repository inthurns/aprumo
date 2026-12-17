// Design §14, the invoice sent to the tax authority: `call` with
// `on_response`/`on_reject`/`on_unknown` arrives with integrations (0.8).
use aprumo::{catalog, define_handler, define_operation, define_role, define_type};

define_type! { Invoice {
    attrs: { state: Text init "draft" },
    permissions: { read: invoicing, create: invoicing },
    ops: [issue, authorize, reject],
}}
define_operation! { issue on Invoice, group: invoicing, creates: true, triggers: [send_sefaz] }
define_operation! { authorize on Invoice, group: fiscal, callers: [System],
    apply: |invoice, _input| invoice.set_state("authorized".to_owned()),
}
define_operation! { reject on Invoice, group: fiscal, callers: [System],
    apply: |invoice, _input| invoice.set_state("rejected".to_owned()),
}
define_handler! { send_sefaz, on: invoice.issue,
    as: system(owner: fiscal_role, ops: [invoice.authorize, invoice.reject]),
    uses: { i: self => read },
    do: |_ev, i| call(sefaz.send, i, on_response: invoice.authorize, on_reject: invoice.reject, on_unknown: reconcile(sefaz.status)),
}
define_role! { fiscal_role: [invoicing, fiscal, staff] }
catalog! {
    types: [Invoice],
    links: [],
    operations: [invoice.issue, invoice.authorize, invoice.reject],
    roles: [fiscal_role],
    handlers: [send_sefaz],
    role_admin: staff,
}

fn main() {}
