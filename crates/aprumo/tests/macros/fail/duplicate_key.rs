use aprumo::define_type;

define_type! { Account {
    attrs: { balance: Money(BRL) },
    invariants: [balance >= 0],
    invariants: [],
}}

fn main() {}
