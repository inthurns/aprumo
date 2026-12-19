// `agents: confirm`: `self`, shown as a reference unless `self => read`,
// needs a `display` attribute.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { number: Text, label: Text init "" }, ops: [rename] } }
define_operation! { rename on Account, group: accounts, agents: confirm,
    input: { label: Text max 20 },
    apply: |account, input| account.set_label(input.label.clone()),
}

fn main() {}
