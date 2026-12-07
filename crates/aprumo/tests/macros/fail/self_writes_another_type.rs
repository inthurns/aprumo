use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { frozen: Bool }, ops: [touch] } }
define_type! { Wallet {
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_operation! { touch on Account, group: g,
    uses: { o: self => read + wallet.credit },
}

fn main() {}
