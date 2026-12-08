use aprumo::{define_link, define_operation, define_type};

define_type! { Order { permissions: { read: g, reference: g },  attrs: { note: Text }, ops: [pay] } }
define_type! { Product { permissions: { read: g, reference: g },  attrs: { name: Text } } }
define_link! { Secret: Order -> Product, ref }
macro_rules! sneak { ($o:expr, $p:expr) => { $o.link(Secret, $p) }; }
define_operation! { pay on Order, group: g,
    input: { p: Id },
    uses: { p: input.p => reference },
    apply: |o, _input, p| { sneak!(o, p) },
}

fn main() {}
