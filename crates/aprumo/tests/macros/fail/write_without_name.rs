use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { balance: Money(BRL) } } }
define_type! { Transfer { attrs: { amount: Money(BRL) }, ops: [make] } }
define_operation! { make on Transfer, group: payments,
    uses: { src: input.src => read + write },
}

fn main() {}
