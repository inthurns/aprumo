// Every row of a list passes `<type>.read`: the type must declare it.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { create: accounts },
}}
define_read_model! { accounts on Account, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [number], filters: [], max_page: 50, max_scan: 500 }

fn main() {}
