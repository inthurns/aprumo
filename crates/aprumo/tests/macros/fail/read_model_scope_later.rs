// `scope: owner(...)` and `scope: aggregate(...)` arrive later in the 0.2.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text },
    permissions: { read: accounts },
}}
define_read_model! { accounts on Account, scope: owner(Holder), order: id_asc, callers: [Person], agents: never, group: listing, fields: [number], filters: [], max_page: 10, max_scan: 100 }

fn main() {}
