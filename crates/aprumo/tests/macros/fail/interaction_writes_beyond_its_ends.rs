use aprumo::{define_link, define_operation, define_type};

define_type! { Account { attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_type! { Wallet { attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_link! { Debit: Transfer -> Account, ref }
define_type! { Transfer { attrs: { amount: Money(BRL) }, interaction: { src: Debit -> Account }, ops: [make] } }
define_operation! { make on Transfer, group: payments,
    uses: { w: input.w => wallet.credit },
}

fn main() {}
