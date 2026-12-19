// A role names only the base's groups `aprumo.inbox_own` and
// `aprumo.confirmations_own`.
use aprumo::define_role;

define_role! { teller: [payments, aprumo.confirmations] }

fn main() {}
