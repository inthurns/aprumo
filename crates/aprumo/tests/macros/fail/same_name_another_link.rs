use aprumo::{catalog, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [close, share] } }
mod hidden {
    use crate::Account;
    aprumo::define_link! { Share: Account -> Person, grant(admin) }
}
mod decoy {
    use crate::Account;
    aprumo::define_link! { Share: Account -> Person, ref }
}
use decoy::Share as DecoyShare;
use hidden::Share;
define_operation! { close on Account, group: admin, sensitive: true }
define_operation! { share on Account, group: sharing,
    input: { person: Id },
    uses: { who: input.person => reference + link(Share) },
}
catalog! {
    types: [Account],
    links: [DecoyShare],
    operations: [account.close, account.share],
    roles: [],
    role_admin: admin,
}

fn main() {}
