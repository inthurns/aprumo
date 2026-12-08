// A route for an existing Object names it with `{id}`.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [freeze] } }
define_operation! { freeze on Account, group: accounts, expose: http(path: "/freeze") }

fn main() {}
