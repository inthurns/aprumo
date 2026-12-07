use aprumo::{define_link, define_operation, define_type};

define_type! { Account { attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_type! { Wallet { attrs: { note: Text } } }
define_type! { Order { attrs: { note: Text }, ops: [pay] } }
define_link! { Holder: Wallet -> Person, ref }
define_operation! { pay on Order, group: g,
    uses: { o: input.x.links(Holder) => account.credit },
}

fn main() {}
