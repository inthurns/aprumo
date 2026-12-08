// Creating a Link references its target: the target needs `reference` (or
// `read`).
use aprumo::{define_link, define_operation, define_type};

define_type! { Expense { attrs: { note: Text }, ops: [assign] } }
define_link! { Approver: Expense -> Person, ref }
define_operation! { assign on Expense, group: expenses,
    input: { who: Id },
    uses: { who: input.who => link(Approver) },
    apply: |_expense, _input, who| who.link_approver(),
}

fn main() {}
