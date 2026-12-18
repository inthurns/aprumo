use aprumo::define_calendar;

// `weekend` names days of the week, each once.
define_calendar! { br, weekend: [sat, sunday], holidays: "calendars/br.txt", tz: "UTC" }
fn main() {}
