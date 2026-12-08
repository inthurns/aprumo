use aprumo::{define_link, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g, credit: g }, 
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_type! { Wallet { permissions: { read: g, reference: g, credit: g }, 
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_type! { Order { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [pay] } }
define_link! { PaysTo: Order -> Wallet, ref }
define_operation! { pay on Order, group: g,
    input: { x: Id },
    uses: { o: input.x => read + link(PaysTo) + account.credit },
}

fn main() {}
