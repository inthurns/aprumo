use aprumo::define_calendar;

// Holidays in increasing order, each once: the message names the line.
define_calendar! { br, weekend: [sat, sun], holidays: "calendars/unsorted.txt", tz: "America/Sao_Paulo" }
fn main() {}
