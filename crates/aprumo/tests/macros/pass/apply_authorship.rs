// What an app writes keeps saying where it came from, with the base's own
// wrappers only: an input field, a value read with its authors, a derived
// value and an action's delta from the input (R5: sealing `WriteArg` and
// `Source` leaves this compiling; an Operation written through is in
// `handler_kinds.rs`).
use aprumo::{catalog, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { owner: Text init "", note: Text init "", balance: Money(BRL) init 0 },
    actions: { credit: balance += Money+ },
    permissions: { read: payments, reference: payments, credit: payments, create: payments },
    ops: [rename, copy, pay, stamp],
}}
define_operation! { rename on Account, group: payments,
    input: { owner: Text max 50 },
    apply: |t, input| t.set_owner(input.owner.clone()),
}
define_operation! { copy on Account, group: payments,
    input: { from: [Id] max 1 },
    uses: { src: input.from[] in root.Account max 1 => read },
    apply: |t, _input, src| {
        for src in src.iter() {
            if let Some(owner) = src.view().with_authors().owner() {
                t.set_owner(owner.clone());
                t.set_note(format!("from {}", *owner));
            }
        }
    },
}
define_operation! { pay on Account, group: payments,
    input: { amount: Money(BRL)+ },
    uses: { me: self => account.credit },
    apply: |_t, input, me| me.credit(input.amount),
}
define_operation! { stamp on Account, group: payments,
    apply: |t, _input| t.set_note("stamped"),
}
define_role! { teller: [payments] }
catalog! {
    types: [Account],
    operations: [account.rename, account.copy, account.pay, account.stamp],
    roles: [teller],
    role_admin: payments,
}

fn main() {
    let _ = catalog();
}
