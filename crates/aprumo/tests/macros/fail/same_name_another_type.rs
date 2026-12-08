// Two types named `Account`: Transfer's interaction end is `a::Account`, but
// the Operation writes the other one.
mod a {
    aprumo::define_type! { Account { permissions: { read: g, reference: g, credit: g },  attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
}
mod b {
    aprumo::define_type! { Account { permissions: { read: g, reference: g, credit: g },  attrs: { balance: Money(BRL) }, actions: { credit: balance += Money+ } } }
}
mod ops {
    use crate::Transfer;
    use crate::b::Account;
    aprumo::define_operation! { make on Transfer, group: payments,
    input: { dst: Id },
        uses: { dst: input.dst => account.credit },
    }
}
use a::Account as EndAccount;
aprumo::define_link! { Credit: Transfer -> EndAccount, ref }
aprumo::define_type! { Transfer { permissions: { read: g, reference: g },  attrs: { amount: Money(BRL) }, interaction: { dst: Credit -> EndAccount }, ops: [make] } }

fn main() {}
