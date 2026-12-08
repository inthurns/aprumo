use aprumo::{define_link, define_operation, define_type};

define_type! { Account { attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_type! { Vault { attrs: { note: Text } } }
define_type! { Order { attrs: { note: Text }, ops: [place] } }
define_link! { Pays: Order -> Account, ref }
define_operation! { place on Order, group: g,
    uses: { vs: input.vs[] in root.Vault max 5 => link(Pays) + account.credit },
}

fn main() {}
