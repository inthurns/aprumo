// A read model's `fields` name attributes of its type.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
}}
define_read_model! { accounts on Account, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [numbr], filters: [], max_page: 50, max_scan: 500 }

fn main() {}
