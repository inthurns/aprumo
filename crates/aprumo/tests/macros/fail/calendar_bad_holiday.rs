use aprumo::define_calendar;

// February 30th is not a date: the message names the line.
define_calendar! { br, weekend: [sat, sun], holidays: "calendars/bad_holiday.txt", tz: "America/Sao_Paulo" }
fn main() {}
