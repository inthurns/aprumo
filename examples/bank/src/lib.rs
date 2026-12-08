//! Example aprumo app: a bank with accounts and transfers.

use aprumo::{catalog, define_link, define_operation, define_role, define_type};

define_type! { Account {
    attrs: {
        number: Text unique(lookup),
        balance: Money(BRL) init 0,
        frozen: Bool access init false,
    },
    invariants: [balance >= 0],
    actions: { credit: balance += Money+, debit: balance -= Money+ },
    permissions: {
        read: accounts,
        reference: payments,
        create: accounts,
        credit: payments,
        debit: payments,
    },
    ops: [open, deposit, freeze, close],
}}

define_type! { Transfer {
    attrs: { amount: Money(BRL) },
    interaction: { src: Debit -> Account, dst: Credit -> Account },
    permissions: { read: payments, reference: payments, create: payments },
    ops: [make],
}}

define_link! { Debit: Transfer -> Account, ref }
define_link! { Credit: Transfer -> Account, ref }
define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder") }
define_link! { Approver: Transfer -> Person, ref, cedar_attr: role("approvers") }

define_operation! { open on Account, group: accounts, agents: allow, creates: true,
    input: { number: Text max 20, holder: Id },
    uses: { holder: input.holder => reference + link(Holder) },
    apply: |_account, _input, holder| holder.link_holder(),
}

define_operation! { deposit on Account, group: accounts,
    input: { amount: Money(BRL)+ },
    uses: { this: self => account.credit },
    apply: |_account, input, this| this.credit(input.amount),
}

define_operation! { freeze on Account, group: accounts, callers: [Person, System],
    apply: |account, _input| account.set("frozen", true),
}

define_operation! { close on Account, group: closing, sensitive: true }

define_operation! { make on Transfer, group: payments, creates: true,
    callers: [Person, Integration],
    context: { amount: Int },
    input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
    uses: {
        src: input.src => read + account.debit + link(Debit),
        dst: root.Account[number == input.dst] => account.credit + link(Credit),
    },
    apply: |_transfer, input, src, dst| {
        src.debit(input.amount);
        src.link_debit();
        dst.credit(input.amount);
        dst.link_credit();
    },
}

define_role! { teller: [accounts, payments] }
define_role! { manager: [accounts, closing, payments] }
define_role! { cashier: [payments] }

catalog! {
    types: [Account, Transfer],
    links: [Debit, Credit, Holder, Approver],
    operations: [account.open, account.deposit, account.freeze, account.close, transfer.make],
    roles: [teller, manager, cashier],
}
