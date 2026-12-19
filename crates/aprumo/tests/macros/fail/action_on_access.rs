// An action never writes an `access` attribute: only an Operation that
// declares `writes_access` does.
use aprumo::define_type;

define_type! { Account {
    attrs: { frozen: Int access init 0 },
    actions: { thaw: frozen -= Qty+ },
}}

fn main() {}
