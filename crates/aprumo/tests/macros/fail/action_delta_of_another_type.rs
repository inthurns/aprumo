use aprumo::define_type;

define_type! { Product { permissions: { read: g, reference: g, weird: g }, 
    attrs: { label: Text },
    actions: { weird: label += Qty+ },
}}

fn main() {}
