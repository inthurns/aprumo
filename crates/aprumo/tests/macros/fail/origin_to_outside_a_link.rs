use aprumo::{define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g, credit: g }, 
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
    ops: [touch],
}}
define_operation! { touch on Account, group: g,
    uses: { o: to => read + account.credit },
}

fn main() {}
