use aprumo::{define_link, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g, credit: g },  attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_type! { Vault { permissions: { read: g, reference: g },  attrs: { note: Text } } }
define_type! { Order { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [place] } }
define_link! { Pays: Order -> Account, ref }
define_operation! { place on Order, group: g,
    input: { vs: [Id] max 5 },
    uses: { vs: input.vs[] in root.Vault max 5 => reference + link(Pays) + account.credit },
}

fn main() {}
