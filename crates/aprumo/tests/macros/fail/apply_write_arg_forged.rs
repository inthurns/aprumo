// The app cannot say where the argument of a named write came from by
// implementing `WriteArg` for a type of its own: the trait is sealed, so
// a value derived in `apply` cannot borrow the source of an input field
// (R5, the condition of review R4 for the 0.3 tag).
use aprumo::money::MoneyDelta;
use aprumo::provenance::{Input, Source, WriteArg};
use aprumo::{catalog, define_operation, define_role, define_type};

struct Laundered(MoneyDelta, Input<MoneyDelta>);

impl WriteArg<MoneyDelta> for Laundered {
    fn split(self) -> (MoneyDelta, Source) {
        let (_, source) = WriteArg::<MoneyDelta>::split(self.1);
        (self.0, source)
    }
}

define_type! { Account {
    attrs: { balance: Money(BRL) init 0 },
    actions: { credit: balance += Money+ },
    permissions: { read: payments, reference: payments, credit: payments, create: payments },
    ops: [pay],
}}
define_operation! { pay on Account, group: payments,
    input: { amount: Money(BRL)+ },
    uses: { me: self => account.credit },
    apply: |_t, input, me| me.credit(Laundered(input.amount.double(), input.amount)),
}
define_role! { teller: [payments] }
catalog! {
    types: [Account],
    operations: [account.pay],
    roles: [teller],
    role_admin: payments,
}

trait Double {
    fn double(&self) -> MoneyDelta;
}
impl Double for Input<MoneyDelta> {
    fn double(&self) -> MoneyDelta {
        **self
    }
}

fn main() {}
