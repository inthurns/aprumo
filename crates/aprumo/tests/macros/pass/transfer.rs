// An interaction type writes to its ends: `credit` (+=) needs no `read`
// when the only invariant is `>=`; `debit` (-=) has `read`.
use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { number: Text unique(lookup), balance: Money(BRL) init 0 },
    invariants: [balance >= 0],
    actions: { credit: balance += Money+, debit: balance -= Money+ },
    permissions: { read: payments, reference: payments, credit: payments, debit: payments },
}}
define_link! { Debit: Transfer -> Account, ref }
define_link! { Credit: Transfer -> Account, ref }
define_type! { Transfer {
    attrs: { amount: Money(BRL) },
    interaction: { src: Debit -> Account, dst: Credit -> Account },
    permissions: { create: payments },
    ops: [make],
}}
define_operation! { make on Transfer, group: payments, creates: true,
    input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
    uses: { src: input.src => read + account.debit,
            dst: root.Account[number == input.dst] => account.credit },
    check: |_t, input, src, _dst| src.view().balance().is_some_and(|b| b.minor >= i128::from(input.amount.minor())),
    apply: |_t, input, src, dst| { src.debit(input.amount); dst.credit(input.amount) },
}
define_role! { teller: [payments] }
catalog! {
    types: [Account, Transfer],
    links: [Debit, Credit],
    operations: [transfer.make],
    roles: [teller],
    role_admin: payments,
}

fn main() {
    let _ = catalog();
}
