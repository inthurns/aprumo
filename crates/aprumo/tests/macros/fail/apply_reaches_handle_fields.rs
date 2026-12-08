// The handles' fields are out of reach of `apply` and `check`: no reading a
// target without `read`, no recording effects by hand.
use aprumo::{define_link, define_operation, define_type};

define_type! { Account {
    attrs: { frozen: Bool },
    permissions: { read: g, reference: g },
    ops: [peek],
}}
define_type! { Note { attrs: { body: Text }, ops: [touch] } }
define_link! { About: Note -> Account, ref }
define_operation! { peek on Account, group: g,
    check: |account, _input| account.object.attrs.is_empty(),
}
define_operation! { touch on Note, group: g,
    input: { account: Id },
    uses: { a: input.account => reference + link(About) },
    apply: |note, _input, a| {
        let _ = a.recorder;
        let _ = note.set;
    },
}

fn main() {}
