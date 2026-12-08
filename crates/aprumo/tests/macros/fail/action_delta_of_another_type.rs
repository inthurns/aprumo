use aprumo::define_type;

define_type! { Product {
    attrs: { label: Text },
    actions: { weird: label += Qty+ },
}}

fn main() {}
