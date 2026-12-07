//! Example aprumo app: a bank with accounts and transfers.

use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Account {
    attrs: { number: Text unique(lookup), balance: Money(BRL), frozen: Bool access },
    invariants: [balance >= 0],
    actions: { credit: balance += Money+, debit: balance -= Money+ },
    ops: [open, freeze, close],
}}

define_type! { Transfer {
    attrs: { amount: Money(BRL) },
    ops: [make],
}}

define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder") }
define_link! { Approver: Transfer -> Person, ref, cedar_attr: role("approvers") }

define_operation! { open on Account, group: accounts, agents: allow }
define_operation! { freeze on Account, group: accounts, callers: [Person, System] }
define_operation! { close on Account, group: closing, sensitive: true }
define_operation! { make on Transfer, group: payments,
    callers: [Person, Integration],
    context: { amount: Int },
}

define_role! { teller: [accounts, payments] }
define_role! { manager: [accounts, closing, payments] }

catalog! {
    types: [Account, Transfer],
    links: [Holder, Approver],
    operations: [account.open, account.freeze, account.close, transfer.make],
    roles: [teller, manager],
}
