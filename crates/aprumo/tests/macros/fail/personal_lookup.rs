// (a) `agents: confirm` finding a target by a `personal` field: a proposal
// would reveal, try by try, whether that value exists (D-0197).
use aprumo::{define_link, define_operation, define_type};

define_type! { Customer {
    attrs: { name: Text display, tax_id: Text unique(lookup) },
    permissions: { read: crm, reference: crm },
    ops: [merge],
}}
define_link! { Twin: Customer -> Customer, ref }
define_operation! { merge on Customer, group: crm, agents: confirm,
    input: { tax_id: Text max 20 personal },
    uses: { other: root.Customer[tax_id == input.tax_id] => read + link(Twin) },
    apply: |_customer, _input, other| other.link_twin(),
}

fn main() {}
