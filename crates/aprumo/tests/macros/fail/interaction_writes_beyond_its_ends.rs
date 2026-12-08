use aprumo::{define_link, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g, credit: g },  attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_type! { Wallet { permissions: { read: g, reference: g, credit: g },  attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
define_link! { Debit: Transfer -> Account, ref }
define_type! { Transfer { permissions: { read: g, reference: g },  attrs: { amount: Money(BRL) }, interaction: { src: Debit -> Account }, ops: [make] } }
define_operation! { make on Transfer, group: payments,
    input: { w: Id },
    uses: { w: input.w => wallet.credit },
}

fn main() {}
