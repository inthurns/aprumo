use aprumo::{catalog, define_link, define_operation, define_type};

define_type! { Account { permissions: { read: g, reference: g },  attrs: { frozen: Bool }, ops: [close, share] } }
define_link! { CanClose: Account -> Person, grant(closing) }
define_operation! { close on Account, group: closing, sensitive: true }
define_operation! { share on Account, group: sharing,
    input: { person: Id },
    uses: { who: input.person => reference + link(CanClose) },
}
catalog! {
    types: [Account],
    links: [CanClose],
    operations: [account.close, account.share],
    roles: [],
    role_admin: closing,
}

fn main() {}
