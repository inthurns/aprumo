// Agents never run `sensitive` Operations, confirmed or not.
use aprumo::{define_operation, define_type};

define_type! { Account { attrs: { number: Text display }, ops: [close] } }
define_operation! { close on Account, group: closing, sensitive: true, agents: confirm }

fn main() {}
