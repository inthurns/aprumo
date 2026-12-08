use aprumo::{define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [open] } }
define_operation! { open on Account, callers: [Person] }

fn main() {}
