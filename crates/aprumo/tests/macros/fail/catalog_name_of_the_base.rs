// `role.give` is an Operation of the base: the app cannot take its name,
// nor the kind of its Event (RV-24).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Role {
    attrs: { label: Text },
    permissions: { read: roles_view, create: roles_view },
    ops: [give],
}}
define_operation! { give on Role, group: roles_view, creates: true,
    input: { label: Text max 100 },
    apply: |role, input| role.set_label(input.label.clone()),
}
define_role! { writer: [roles_view, staff] }
catalog! {
    types: [Role],
    links: [],
    operations: [role.give],
    roles: [writer],
    role_admin: staff,
}

fn main() {}
