use aprumo::define_link;
use aprumo::define_type;

define_type! { Account { attrs: { frozen: Bool } } }
define_link! { Holder: Account -> Person, ref, requires: edit(from) }

fn main() {}
