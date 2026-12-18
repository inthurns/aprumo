use aprumo::define_calendar;

// No business day at all: every count would run forever.
define_calendar! { never, weekend: [mon, tue, wed, thu, fri, sat, sun], holidays: "calendars/br.txt", tz: "UTC" }
fn main() {}
