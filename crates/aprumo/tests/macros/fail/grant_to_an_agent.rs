// A grant goes to a Person or a Contact; agents act with their delegate's
// authority.
use aprumo::{define_link, define_type};

define_type! { Folder { attrs: { name: Text } } }
define_link! { Share: Folder -> Agent, grant(editing) }

fn main() {}
