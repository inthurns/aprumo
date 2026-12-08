use aprumo::{define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [touch] } }
define_type! { Wallet { permissions: { read: g, reference: g, credit: g }, 
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_operation! { touch on Account, group: g,
    uses: { o: self => read + wallet.credit },
}

fn main() {}
