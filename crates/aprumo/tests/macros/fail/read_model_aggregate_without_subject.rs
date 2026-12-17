// An aggregate names its subject (the owner Link that counts for `k`): nothing is implicit.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
}}
define_read_model! { accounts on Account, scope: aggregate(dims: [number]), order: id_asc, callers: [Person], agents: never, group: listing, fields: [number], filters: [], max_page: 10, max_scan: 100 }

fn main() {}
