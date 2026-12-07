use aprumo::{define_link, define_operation, define_type};

define_type! { Account {
    attrs: { balance: Money(BRL) },
    invariants: [balance >= 0],
    actions: { debit: balance -= Money+ },
}}
define_link! { Debit: Transfer -> Account, ref }
define_type! { Transfer {
    attrs: { amount: Money(BRL) },
    interaction: { src: Debit -> Account },
    ops: [make],
}}
define_operation! { make on Transfer, group: payments,
    uses: { src: input.src => account.debit },
}

fn main() {}
