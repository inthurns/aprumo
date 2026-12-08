use aprumo::{define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [open] } }
use Account as Acct;
define_operation! { open on Acct, group: accounts }

fn main() {}
