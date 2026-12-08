use aprumo::{define_operation, define_type};

define_type! { Approval { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [approve] } }
define_operation! { approve on Approval, group: approvals,
    uses: { far: self.parent.parent.parent.parent => read },
}

fn main() {}
