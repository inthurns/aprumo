// An `Authored<T>` is made only by the base (RV-30): no `From<T>`, so a
// plain value cannot pass for one read with its authors.
use aprumo::provenance::Authored;

fn main() {
    let forged: Authored<String> = String::from("trust me").into();
    let _ = forged;
}
