use aprumo::define_calendar;

// Not a zone name (a space); the database checks the name itself when a worker starts.
define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao Paulo" }
fn main() {}
