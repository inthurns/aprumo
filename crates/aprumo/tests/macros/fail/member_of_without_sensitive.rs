use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Team { permissions: { read: g, reference: g },  attrs: { name: Text }, ops: [join] } }
define_link! { Member: Team -> Person, member_of }
define_operation! { join on Team, group: teams,
    uses: { who: actor => reference + link(Member) },
}
define_role! { lead: [teams] }
catalog! {
    types: [Team],
    links: [Member],
    operations: [team.join],
    roles: [lead],
    role_admin: teams,
}

fn main() {}
