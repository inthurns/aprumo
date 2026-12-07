// An interaction type writes to its ends: `credit` (+=) needs no `read`
// when the only invariant is `>=`; `debit` (-=) has `read`.
use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { number: Text unique(lookup), balance: Money(BRL) },
    invariants: [balance >= 0],
    actions: { credit: balance += Money+, debit: balance -= Money+ },
}}
define_link! { Debit: Transfer -> Account, ref }
define_link! { Credit: Transfer -> Account, ref }
define_type! { Transfer {
    attrs: { amount: Money(BRL) },
    interaction: { src: Debit -> Account, dst: Credit -> Account },
    ops: [make],
}}
define_operation! { make on Transfer, group: payments,
    uses: { src: input.src => read + account.debit,
            dst: root.Account[number == input.dst] => account.credit },
    apply: |t, src, dst| { src.debit(t.amount); dst.credit(t.amount) },
}
define_role! { teller: [payments] }
catalog! {
    types: [Account, Transfer],
    links: [Debit, Credit],
    operations: [transfer.make],
    roles: [teller],
}

fn main() {
    let _ = catalog();
}
