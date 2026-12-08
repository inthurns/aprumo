use aprumo::{define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { balance: Money(BRL) } } }
define_type! { Transfer { permissions: { read: g, reference: g },  attrs: { amount: Money(BRL) }, ops: [make] } }
define_operation! { make on Transfer, group: payments,
    input: { src: Id },
    uses: { src: input.src => read + write },
}

fn main() {}
