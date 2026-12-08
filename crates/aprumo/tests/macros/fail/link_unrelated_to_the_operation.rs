use aprumo::{define_link, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g, credit: g }, 
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
    ops: [touch],
}}
define_type! { Transfer { permissions: { read: g, reference: g },  attrs: { amount: Money(BRL) } } }
define_link! { Approver: Transfer -> Person, ref }
define_operation! { touch on Account, group: g,
    input: { x: Id },
    uses: { o: input.x => read + link(Approver) + account.credit },
}

fn main() {}
