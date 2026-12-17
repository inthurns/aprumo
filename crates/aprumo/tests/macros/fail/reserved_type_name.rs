// `views` and `grants` are the base's: no type takes them (its routes would).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Views {
    attrs: { name: Text },
    permissions: { read: notes },
    ops: [touch],
}}
define_operation! { touch on Views, group: notes }
define_role! { admin: [notes, staff] }

catalog! {
    types: [Views],
    links: [],
    operations: [views.touch],
    roles: [admin],
    role_admin: staff,
}

fn main() {}
