// A grant to a Contact gives only groups whose Operations a Contact may call.
use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Folder { attrs: { name: Text }, ops: [write] } }
define_link! { Guest: Folder -> Contact, grant(editing) }
define_operation! { write on Folder, group: editing }
define_role! { owner: [editing, admin] }
catalog! {
    types: [Folder],
    links: [Guest],
    operations: [folder.write],
    roles: [owner],
    role_admin: admin,
}

fn main() {}
