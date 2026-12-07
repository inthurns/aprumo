use aprumo::{define_operation, define_type};

define_type! { Account {
    attrs: { balance: Money(BRL) },
    actions: { credit: balance += Money+ },
}}
define_type! { Comment { attrs: { body: Text }, ops: [tip] } }
define_operation! { tip on Comment, group: comments,
    uses: { account: input.account => account.credit },
}

fn main() {}
