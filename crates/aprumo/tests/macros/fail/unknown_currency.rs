use aprumo::define_type;

define_type! { Account { permissions: { read: g, reference: g },  attrs: { balance: Money(XYZ) } } }

fn main() {}
