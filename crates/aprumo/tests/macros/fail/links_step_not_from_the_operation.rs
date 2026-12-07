use aprumo::{define_link, define_operation, define_type};

define_type! { Account { attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_type! { Wallet { attrs: { note: Text } } }
define_type! { Order { attrs: { note: Text }, ops: [pay] } }
define_link! { Funds: Wallet -> Account, ref }
define_operation! { pay on Order, group: g,
    uses: { o: input.w.links(Funds).to => account.credit },
}

fn main() {}
