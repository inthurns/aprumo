// Filters compare text, booleans and integers; never money.
use aprumo::{define_read_model, define_type};

define_type! { Account {
    attrs: { number: Text, balance: Money(BRL) },
    permissions: { read: accounts },
}}
define_read_model! { accounts on Account, scope: read, order: id_asc, callers: [Person], agents: never, group: listing, fields: [number], filters: [balance], max_page: 50, max_scan: 500 }

fn main() {}
