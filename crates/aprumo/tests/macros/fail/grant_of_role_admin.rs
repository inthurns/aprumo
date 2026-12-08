// Managing roles is a power of the whole root: a subtree cannot scope it,
// so no grant gives the role_admin group.
use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Folder { attrs: { name: Text }, ops: [write] } }
define_link! { Share: Folder -> Person, grant(admin) }
define_operation! { write on Folder, group: editing }
define_role! { owner: [editing, admin] }
catalog! {
    types: [Folder],
    links: [Share],
    operations: [folder.write],
    roles: [owner],
    role_admin: admin,
}

fn main() {}
