// `cursor` in the query string is the page cursor: never a filter.
use aprumo::{define_read_model, define_type};

define_type! { Folder {
    attrs: { cursor: Text },
    permissions: { read: folders },
}}
define_read_model! { listed on Folder, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [cursor], filters: [cursor], max_page: 10, max_scan: 100 }

fn main() {}
