use aprumo::define_calendar;

// The zone is required: no default.
define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt" }
fn main() {}
