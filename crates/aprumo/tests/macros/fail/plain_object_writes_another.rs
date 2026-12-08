use aprumo::{define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g, credit: g }, 
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_type! { Comment { permissions: { read: g, reference: g },  attrs: { body: Text }, ops: [tip] } }
define_operation! { tip on Comment, group: comments,
    input: { account: Id },
    uses: { account: input.account => account.credit },
}

fn main() {}
