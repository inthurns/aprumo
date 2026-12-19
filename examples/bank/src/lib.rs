//! Example aprumo app: a bank with accounts and transfers.

use aprumo::{catalog, define_link, define_operation, define_read_model, define_role, define_type};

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
    expose: http(read),
}}

define_type! { Transfer {
    attrs: { amount: Money(BRL) display },
    interaction: { src: Debit -> Account, dst: Credit -> Account },
    permissions: { read: payments, reference: payments, create: payments },
    ops: [make, appoint, dismiss, approve],
}}

define_link! { Debit: Transfer -> Account, ref }
define_link! { Credit: Transfer -> Account, ref }
define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder"), requires: [open(from)] }
define_link! { Approver: Transfer -> Person, ref, cedar_attr: role("approvers"), requires: [appoint(from)] }

// Naming the holder creates a structural Link (`cedar_attr: owner`): an
// agent's call waits for its person to confirm it.
define_operation! { open on Account, group: accounts, agents: confirm, creates: true,
    input: { number: Text max 20, holder: Id },
    uses: { holder: input.holder => reference + link(Holder) },
    apply: |_account, _input, holder| holder.link_holder(),
}

define_operation! { deposit on Account, group: accounts, agents: allow,
    input: { amount: Money(BRL)+ },
    uses: { this: self => account.credit },
    apply: |_account, input, this| this.credit(input.amount),
}

// `frozen` is an `access` attribute: only an Operation that declares it in
// `writes_access` sets it. An agent may call `freeze`, but is refused at
// run time in this release (agents do not write `access` attributes).
define_operation! { freeze on Account, group: accounts, callers: [Person, System], agents: allow,
    writes_access: [frozen],
    apply: |account, _input| account.set_frozen(true),
}

define_operation! { close on Account, group: closing, sensitive: true }

define_operation! { make on Transfer, group: payments, creates: true,
    callers: [Person, Integration],
    context: { amount: Int },
    input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
    uses: {
        src: input.src => read + account.debit + link(Debit),
        dst: root.Account[number == input.dst] => reference + account.credit + link(Credit),
    },
    apply: |_transfer, input, src, dst| {
        src.debit(input.amount);
        src.link_debit();
        dst.credit(input.amount);
        dst.link_credit();
    },
}

// An approver is named on the transfer (`cedar_attr: role("approvers")`):
// root policies can require one to approve; naming oneself is refused. An
// agent's call waits for its person to confirm it, who sees the amount
// (`display`).
define_operation! { appoint on Transfer, group: payments, agents: confirm,
    input: { approver: Id },
    uses: { who: input.approver => reference + link(Approver) },
    apply: |_transfer, _input, who| who.link_approver(),
}

define_operation! { dismiss on Transfer, group: payments, agents: confirm,
    input: { approver: Id },
    uses: { who: input.approver => reference + unlink(Approver) },
    apply: |_transfer, _input, who| who.unlink_approver(),
}

define_operation! { approve on Transfer, group: approving }

// The accounts, a page at a time (`GET /r/{root}/views/accounts`): calling
// it needs `listing`; each row needs `account.read`.
define_read_model! { accounts on Account,
    scope: read,
    group: listing,
    order: id_asc,
    callers: [Person],
    agents: never,
    fields: [number, balance],
    filters: [number],
    max_page: 2,
    max_scan: 100,
}

define_role! { teller: [accounts, payments, listing, aprumo.confirmations_own] }
define_role! { manager: [accounts, approving, closing, payments, staff, listing, aprumo.confirmations_own] }
define_role! { cashier: [payments] }
define_role! { supervisor: [accounts, payments, staff, listing, aprumo.confirmations_own] }

catalog! {
    types: [Account, Transfer],
    links: [Debit, Credit, Holder, Approver],
    operations: [
        account.open,
        account.deposit,
        account.freeze,
        account.close,
        transfer.make,
        transfer.appoint,
        transfer.dismiss,
        transfer.approve,
    ],
    roles: [teller, manager, cashier, supervisor],
    read_models: [accounts],
    role_admin: staff,
}
