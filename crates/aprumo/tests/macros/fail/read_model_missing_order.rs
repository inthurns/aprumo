// Every key of a read model is written: here `order` is missing.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
}}
define_read_model! { accounts on Account, scope: read, callers: [Person], agents: never, group: listing, fields: [number], filters: [], max_page: 10, max_scan: 100 }

fn main() {}
