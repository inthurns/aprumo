// Ceilings are written and bounded: the scan covers at least a page.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
}}
define_read_model! { accounts on Account, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [number], filters: [], max_page: 50, max_scan: 10 }

fn main() {}
