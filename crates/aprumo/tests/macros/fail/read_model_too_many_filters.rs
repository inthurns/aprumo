// At most MAX_FILTERS (8) filters, written: here nine.
use aprumo::{define_read_model, define_type};

define_type! { Folder {
    attrs: { a: Text, b: Text, c: Text, d: Text, e: Text, f: Text, g: Text, h: Text, i: Text },
    permissions: { read: folders },
}}
define_read_model! { listed on Folder, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [a], filters: [a, b, c, d, e, f, g, h, i], max_page: 10, max_scan: 100 }

fn main() {}
