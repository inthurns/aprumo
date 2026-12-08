use aprumo::define_type;

define_type! { Booking { permissions: { read: g, reference: g },  attrs: { owner: Person } } }

fn main() {}
