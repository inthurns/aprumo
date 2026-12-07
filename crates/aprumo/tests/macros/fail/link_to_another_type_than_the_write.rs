use aprumo::{define_link, define_operation, define_type};

define_type! { Account {
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_type! { Wallet {
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_type! { Order { attrs: { note: Text }, ops: [pay] } }
define_link! { PaysTo: Order -> Wallet, ref }
define_operation! { pay on Order, group: g,
    uses: { o: input.x => read + link(PaysTo) + account.credit },
}

fn main() {}
