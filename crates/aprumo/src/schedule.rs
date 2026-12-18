//! Time for handlers (design §5): `after`
//! (a duration or business days of a calendar) and `Tick(<cron>)`.
//!
//! Everything here is pure: civil dates, calendars declared with
//! `define_calendar!`, business days, and the five-field cron of a `Tick`.
//! What depends on a time zone (the local date and time of an instant, and
//! back) is the database's (`aprumo_postgres::schedule`): the base reads
//! time from Postgres, never from a clock of its own (R27).
//!
//! - A calendar lists its weekend, its holidays (a file of one
//!   `YYYY-MM-DD` per line, in increasing order, read with `include_str!`
//!   when the app compiles) and its time zone (required).
//! - `after: N business_days(cal)` ends at the same local time, on the
//!   N-th business day after the local date it starts on (a business day
//!   is neither in the weekend nor a holiday); never more than
//!   [`MAX_AFTER`] ahead.
//! - A cron has five fields (minute, hour, day of the month, month, day of
//!   the week, Sunday = 0), each `*`, `a`, `a-b`, `*/step` or `a-b/step`,
//!   or a list of those (`a/step` is refused); it restricts the day of the month or the day of
//!   the week, never both. It is read in UTC, or in the zone of a calendar
//!   (`Tick("<cron>", tz: <calendar>)`).
// Refs: plan 0.3 D5; milestone R2.

use core::time::Duration;

use crate::decl::{Message, same_name};

/// The longest `after`: a duration up to it; business days whose end
/// lands past it make the row be born `dead` (`after_too_far`).
// Refs: D5.
pub const MAX_AFTER: Duration = Duration::from_secs(365 * 24 * 60 * 60);
/// [`MAX_AFTER`] in days: the most days `add_business_days` looks ahead.
/// Derived from it, so the two never disagree.
// Refs: D-0067.
pub const MAX_AFTER_DAYS: u32 = (MAX_AFTER.as_secs() / SECONDS_PER_DAY) as u32;
/// Seconds in a day (of UTC; a local day across daylight saving is not).
const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
// A whole number of days, and the cast above loses nothing.
const _: () = assert!(MAX_AFTER.as_secs().is_multiple_of(SECONDS_PER_DAY));
const _: () = assert!(MAX_AFTER.as_secs() / SECONDS_PER_DAY <= u32::MAX as u64);
/// Most business days an `after` may count (checked when the app
/// compiles): with a weekend of two days and a few holidays, they end
/// well within [`MAX_AFTER`].
pub const MAX_BUSINESS_DAYS: u32 = 200;
/// Most holidays a calendar lists.
pub const MAX_HOLIDAYS: usize = 4_096;
/// Longest time zone name of a calendar (IANA names are far shorter).
pub const MAX_ZONE_BYTES: usize = 64;
/// The shortest interval between two firings of a `Tick`. A cron of
/// five fields never fires more often than once a minute; a sixth field
/// (seconds) is refused.
// Refs: D5.
pub const MIN_TICK: Duration = Duration::from_secs(60);
/// Most days `Cron::next_after` looks ahead: a cron that fires only on
/// February 29 waits up to eight years (2096 to 2104).
pub const MAX_CRON_DAYS: u32 = 366 * 8 + 2;
/// Earliest and latest years a date may have.
pub const MIN_YEAR: i32 = 1;
/// See [`MIN_YEAR`].
pub const MAX_YEAR: i32 = 9_999;

// --- Civil dates --------------------------------------------------------------

/// A day of the week.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weekday {
    /// Monday.
    Mon,
    /// Tuesday.
    Tue,
    /// Wednesday.
    Wed,
    /// Thursday.
    Thu,
    /// Friday.
    Fri,
    /// Saturday.
    Sat,
    /// Sunday.
    Sun,
}

impl Weekday {
    /// Monday is 0, Sunday 6.
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// As in a cron: Sunday is 0, Saturday 6.
    pub const fn cron_number(self) -> u8 {
        (self as u8 + 1) % 7
    }

    const ALL: [Weekday; 7] = [
        Self::Mon,
        Self::Tue,
        Self::Wed,
        Self::Thu,
        Self::Fri,
        Self::Sat,
        Self::Sun,
    ];

    /// The day `index` (Monday is 0), if below 7.
    pub const fn from_index(index: u8) -> Option<Self> {
        if index < 7 {
            return Some(Self::ALL[index as usize]);
        }
        None
    }

    /// By its three-letter name (`mon`, ..., `sun`), as `define_calendar!`
    /// writes it.
    pub const fn from_name(name: &str) -> Option<Self> {
        let names = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
        let mut i = 0;
        while i < names.len() {
            if same_name(names[i], name) {
                return Some(Self::ALL[i]);
            }
            i += 1;
        }
        None
    }
}

/// A date of the proleptic Gregorian calendar, years [`MIN_YEAR`] to
/// [`MAX_YEAR`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}

/// Whether `year` is a leap year.
pub const fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days in `month` (1 to 12) of `year`; 0 for another month.
pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

impl Date {
    /// The date, if it exists.
    pub const fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if year < MIN_YEAR || year > MAX_YEAR || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// The year.
    pub const fn year(self) -> i32 {
        self.year
    }

    /// The month, 1 to 12.
    pub const fn month(self) -> u8 {
        self.month
    }

    /// The day of the month, 1 to 31.
    pub const fn day(self) -> u8 {
        self.day
    }

    /// Days since 1970-01-01 (negative before).
    pub const fn days_since_epoch(self) -> i64 {
        // H. Hinnant, "chrono-Compatible Low-Level Date Algorithms".
        let month = self.month as i64;
        let year = self.year as i64 - if month <= 2 { 1 } else { 0 };
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let shifted = if month > 2 { month - 3 } else { month + 9 };
        let day_of_year = (153 * shifted + 2) / 5 + self.day as i64 - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// The date `days` after 1970-01-01, if within the years allowed.
    pub const fn from_days_since_epoch(days: i64) -> Option<Self> {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted + 2) / 5 + 1;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
        if year < MIN_YEAR as i64 || year > MAX_YEAR as i64 {
            return None;
        }
        // In range: month 1..=12, day 1..=31, year within i32.
        Self::new(year as i32, month as u8, day as u8)
    }

    /// The next day, if within the years allowed.
    pub const fn next(self) -> Option<Self> {
        Self::from_days_since_epoch(self.days_since_epoch() + 1)
    }

    /// Its day of the week.
    pub const fn weekday(self) -> Weekday {
        // 1970-01-01 was a Thursday (index 3).
        let index = (self.days_since_epoch() + 3).rem_euclid(7);
        match Weekday::from_index(index as u8) {
            Some(day) => day,
            None => Weekday::Mon,
        }
    }

    /// `YYYY-MM-DD` (exactly ten ASCII bytes).
    pub const fn parse(text: &str) -> Option<Self> {
        let b = text.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let (Some(year), Some(month), Some(day)) =
            (digits(b, 0, 4), digits(b, 5, 2), digits(b, 8, 2))
        else {
            return None;
        };
        Self::new(year as i32, month as u8, day as u8)
    }

    /// `YYYY-MM-DD`, as ten ASCII bytes.
    pub const fn iso_bytes(self) -> [u8; 10] {
        let mut out = [b'-'; 10];
        let year = self.year as u32;
        out[0] = b'0' + (year / 1000 % 10) as u8;
        out[1] = b'0' + (year / 100 % 10) as u8;
        out[2] = b'0' + (year / 10 % 10) as u8;
        out[3] = b'0' + (year % 10) as u8;
        out[5] = b'0' + self.month / 10;
        out[6] = b'0' + self.month % 10;
        out[8] = b'0' + self.day / 10;
        out[9] = b'0' + self.day % 10;
        out
    }
}

impl core::fmt::Display for Date {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// `len` ASCII digits of `bytes` from `at`, as a number.
const fn digits(bytes: &[u8], at: usize, len: usize) -> Option<u32> {
    let mut value: u32 = 0;
    let mut i = 0;
    while i < len {
        let byte = bytes[at + i];
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + (byte - b'0') as u32;
        i += 1;
    }
    Some(value)
}

/// A local date and minute of the day (a cron fires on whole minutes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalMinute {
    /// The date.
    pub date: Date,
    /// Minutes since midnight, 0 to 1 439.
    pub minute: u16,
}

/// Minutes in a day.
pub const MINUTES_PER_DAY: u16 = 24 * 60;

impl LocalMinute {
    /// The minute, if `minute` is below [`MINUTES_PER_DAY`].
    pub const fn new(date: Date, minute: u16) -> Option<Self> {
        if minute >= MINUTES_PER_DAY {
            return None;
        }
        Some(Self { date, minute })
    }

    /// `YYYY-MM-DD HH:MM` (what the database writes with
    /// `to_char(..., 'YYYY-MM-DD HH24:MI')`).
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.split_once(' ')?;
        let date = Date::parse(date)?;
        let b = time.as_bytes();
        if b.len() != 5 || b[2] != b':' {
            return None;
        }
        let (hour, minute) = (digits(b, 0, 2)?, digits(b, 3, 2)?);
        if hour > 23 || minute > 59 {
            return None;
        }
        Self::new(date, (hour * 60 + minute) as u16)
    }
}

impl core::fmt::Display for LocalMinute {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{} {:02}:{:02}",
            self.date,
            self.minute / 60,
            self.minute % 60
        )
    }
}

// --- Calendars ----------------------------------------------------------------

/// A calendar declared with `define_calendar!`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarMeta {
    /// Name (what `business_days(<name>)` and `tz: <name>` cite).
    pub name: &'static str,
    /// Identity: module path and name.
    pub path: &'static str,
    /// The weekend: bit `i` set for [`Weekday`] index `i` (Monday is 0).
    pub weekend: u8,
    /// The holidays: one `YYYY-MM-DD` per line, in increasing order, as
    /// the file holds them (checked when the app compiles).
    pub holidays: &'static str,
    /// The IANA time zone its local times are in (`America/Sao_Paulo`).
    pub zone: &'static str,
}

/// Implemented by `define_calendar!` on the calendar.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a calendar declared with define_calendar!",
    note = "calendars are declared with `define_calendar! {{ {Self}, weekend: [sat, sun], holidays: \"<file>\", tz: \"<zone>\" }}`"
)]
pub trait Calendar {
    /// Metadata.
    const META: CalendarMeta;
}

/// Bytes of one line of a holidays file, its `\n` included.
const HOLIDAY_LINE: usize = 11;

impl CalendarMeta {
    /// How many holidays it lists.
    pub const fn holiday_count(&self) -> usize {
        let len = self.holidays.len();
        len.div_ceil(HOLIDAY_LINE)
    }

    /// Holiday `index`, in order.
    pub const fn holiday(&self, index: usize) -> Option<Date> {
        if index >= self.holiday_count() {
            return None;
        }
        let bytes = self.holidays.as_bytes();
        let (_, rest) = bytes.split_at(index * HOLIDAY_LINE);
        let (line, _) = rest.split_at(10);
        match core::str::from_utf8(line) {
            Ok(text) => Date::parse(text),
            Err(_) => None,
        }
    }

    /// The last holiday it lists (after it, no day is a holiday).
    pub const fn last_holiday(&self) -> Option<Date> {
        let count = self.holiday_count();
        if count == 0 {
            return None;
        }
        self.holiday(count - 1)
    }

    /// Whether `date` is a holiday (a binary search over the ordered
    /// lines: ISO dates sort as text).
    pub fn is_holiday(&self, date: Date) -> bool {
        let wanted = date.iso_bytes();
        let bytes = self.holidays.as_bytes();
        let (mut low, mut high) = (0, self.holiday_count());
        while low < high {
            let middle = low + (high - low) / 2;
            let start = middle * HOLIDAY_LINE;
            let Some(line) = bytes.get(start..start + 10) else {
                return false;
            };
            match line.cmp(&wanted[..]) {
                core::cmp::Ordering::Equal => return true,
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
            }
        }
        false
    }

    /// Whether `day` is in the weekend.
    pub const fn in_weekend(&self, day: Weekday) -> bool {
        self.weekend & (1 << day.index()) != 0
    }

    /// Whether `date` is a business day: not in the weekend, not a
    /// holiday.
    pub fn is_business_day(&self, date: Date) -> bool {
        !self.in_weekend(date.weekday()) && !self.is_holiday(date)
    }

    /// The `days`-th business day after `from` (whatever `from` is), or
    /// `None` if it is more than [`MAX_AFTER_DAYS`] days after `from`.
    /// `days` = 0 is `from` itself.
    pub fn add_business_days(&self, from: Date, days: u32) -> Option<Date> {
        if days == 0 {
            return Some(from);
        }
        let mut date = from;
        let mut counted = 0;
        for _ in 0..MAX_AFTER_DAYS {
            date = date.next()?;
            if self.is_business_day(date) {
                counted += 1;
                if counted == days {
                    return Some(date);
                }
            }
        }
        None
    }
}

/// What is wrong with a calendar's declaration, if anything: the message
/// `define_calendar!` stops the build with (each names the culprit).
pub const fn calendar_problem(meta: &CalendarMeta) -> Option<Message> {
    let head = Message::new()
        .push("define_calendar!: calendar `")
        .push(meta.name)
        .push("`: ");
    if meta.weekend & 0x7f == 0x7f {
        return Some(head.push("every day is in its weekend: leave at least one business day"));
    }
    if let Some(message) = zone_problem(meta.zone) {
        return Some(head.push(message.as_str()));
    }
    holidays_problem(head, meta.holidays)
}

/// What is wrong with a zone name: empty, too long, or with a byte an IANA
/// name never has. Whether the database knows it is checked when the
/// worker starts (`aprumo_postgres::schedule::check_zones`).
const fn zone_problem(zone: &str) -> Option<Message> {
    let bytes = zone.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_ZONE_BYTES {
        return Some(
            Message::new()
                .push("`tz: \"")
                .push(zone)
                .push("\"` is not a time zone name (1 to 64 bytes, like \"America/Sao_Paulo\")"),
        );
    }
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let fits = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+');
        if !fits {
            return Some(Message::new().push("`tz: \"").push(zone).push(
                "\"` has a character no time zone name has (letters, digits, `/`, `_`, `-`, `+`)",
            ));
        }
        i += 1;
    }
    None
}

/// What is wrong with a holidays file: a line that is not `YYYY-MM-DD`, a
/// date not after the one before, more than [`MAX_HOLIDAYS`] lines.
const fn holidays_problem(head: Message, text: &str) -> Option<Message> {
    let bytes = text.as_bytes();
    let mut line = 0usize;
    let mut at = 0usize;
    let mut previous: Option<Date> = None;
    while at < bytes.len() {
        line += 1;
        if line > MAX_HOLIDAYS {
            return Some(
                head.push("its holidays file has more than ")
                    .push_number(MAX_HOLIDAYS as u64)
                    .push(" lines (MAX_HOLIDAYS)"),
            );
        }
        // The line: up to the next `\n` or the end.
        let mut end = at;
        while end < bytes.len() && bytes[end] != b'\n' {
            end += 1;
        }
        let (_, rest) = bytes.split_at(at);
        let (content, _) = rest.split_at(end - at);
        let text = match core::str::from_utf8(content) {
            Ok(text) => text,
            Err(_) => "(not UTF-8)",
        };
        let Some(date) = Date::parse(text) else {
            return Some(
                head.push("holidays line ")
                    .push_number(line as u64)
                    .push(" is `")
                    .push(text)
                    .push("`, not a date `YYYY-MM-DD` (one per line, nothing else)"),
            );
        };
        if let Some(before) = previous
            && date.days_since_epoch() <= before.days_since_epoch()
        {
            return Some(
                head.push("holidays line ")
                    .push_number(line as u64)
                    .push(" is `")
                    .push(text)
                    .push("`, not after the line before: list each date once, in increasing order"),
            );
        }
        previous = Some(date);
        // A last line with no `\n` is fine; a blank line is not a date.
        at = end + 1;
    }
    None
}

// --- `after` ------------------------------------------------------------------

/// How long after its Event a handler runs (`after:`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// `after: 30m`: a duration, in seconds (1 to [`MAX_AFTER`]).
    Duration {
        /// Seconds.
        secs: u64,
    },
    /// `after: 2 business_days(br)`.
    BusinessDays {
        /// How many (1 to [`MAX_BUSINESS_DAYS`]).
        days: u32,
        /// The calendar.
        calendar: &'static CalendarMeta,
    },
}

// --- Cron ---------------------------------------------------------------------

/// The names of the five fields, in order.
pub const CRON_FIELDS: [&str; 5] = [
    "minute",
    "hour",
    "day of the month",
    "month",
    "day of the week",
];
/// The range of each field.
const CRON_RANGES: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)];

/// A five-field cron, as bit sets: bit `n` of a field set when value `n`
/// matches. A day matches when both its day of the month and its day of
/// the week do (an unrestricted field has every bit set, and at most one
/// of the two is restricted).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
}

/// Why a cron was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronProblem {
    /// Not five fields (the number found).
    FieldCount(usize),
    /// Six fields: seconds are below [`MIN_TICK`].
    Seconds,
    /// An item of a field is empty, not a number, or badly formed.
    Malformed,
    /// A value outside the field's range.
    OutOfRange,
    /// `a-b` with `a > b`, or a step of 0 or larger than the range.
    BadRange,
    /// Both the day of the month and the day of the week are restricted.
    BothDays,
    /// The days of the month and the months never meet (`0 0 31 2 *`).
    Never,
    /// Two firings closer than [`MIN_TICK`].
    TooFrequent,
}

/// A refused cron: the problem, and where (the field and the bytes of the
/// item), to name it in the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CronError {
    /// The problem.
    pub problem: CronProblem,
    /// The field (0 to 4), when it is about one.
    pub field: Option<usize>,
    /// The item's bytes in the text (`start..end`).
    pub item: (usize, usize),
}

const fn cron_error(problem: CronProblem, field: Option<usize>, item: (usize, usize)) -> CronError {
    CronError {
        problem,
        field,
        item,
    }
}

/// One field's values, and whether it was written `*` alone.
#[derive(Clone, Copy)]
struct Field {
    bits: u64,
    any: bool,
}

impl Cron {
    /// Reads a cron (see the module), checking every rule: five fields,
    /// each value in range, not both days restricted, firing at least
    /// once, and never closer than [`MIN_TICK`].
    pub const fn parse(text: &str) -> Result<Self, CronError> {
        let bytes = text.as_bytes();
        let mut fields = [Field {
            bits: 0,
            any: false,
        }; 5];
        let mut count = 0usize;
        let mut at = 0usize;
        loop {
            while at < bytes.len() && bytes[at] == b' ' {
                at += 1;
            }
            if at >= bytes.len() {
                break;
            }
            let mut end = at;
            while end < bytes.len() && bytes[end] != b' ' {
                end += 1;
            }
            if count < 5 {
                fields[count] = match parse_field(bytes, at, end, count) {
                    Ok(field) => field,
                    Err(error) => return Err(error),
                };
            }
            count += 1;
            at = end;
        }
        if count == 6 {
            return Err(cron_error(CronProblem::Seconds, None, (0, bytes.len())));
        }
        if count != 5 {
            return Err(cron_error(
                CronProblem::FieldCount(count),
                None,
                (0, bytes.len()),
            ));
        }
        if !fields[2].any && !fields[4].any {
            return Err(cron_error(CronProblem::BothDays, None, (0, bytes.len())));
        }
        let cron = Self {
            minutes: fields[0].bits,
            hours: fields[1].bits as u32,
            days: fields[2].bits as u32,
            months: fields[3].bits as u16,
            weekdays: fields[4].bits as u8,
        };
        if !cron.some_day_exists() {
            return Err(cron_error(CronProblem::Never, None, (0, bytes.len())));
        }
        if (cron.min_gap_minutes() as u64) * 60 < MIN_TICK.as_secs() {
            return Err(cron_error(CronProblem::TooFrequent, None, (0, bytes.len())));
        }
        Ok(cron)
    }

    /// Whether some month holds some day of the month it names (February
    /// counts 29 days: it fires in leap years).
    const fn some_day_exists(&self) -> bool {
        let mut month = 1u8;
        while month <= 12 {
            if self.months & (1 << month) != 0 {
                let last = days_in_month(2000, month);
                let mut day = 1u8;
                while day <= last {
                    if self.days & (1 << day) != 0 {
                        return true;
                    }
                    day += 1;
                }
            }
            month += 1;
        }
        false
    }

    /// The shortest interval its minutes allow, in minutes: the closest
    /// two minutes it names (around the hour too), or 60 with one. A
    /// lower bound of the interval between two firings.
    pub const fn min_gap_minutes(&self) -> u32 {
        let (mut first, mut last, mut gap) = (u32::MAX, u32::MAX, 60u32);
        let mut minute = 0u32;
        while minute < 60 {
            if self.minutes & (1 << minute) != 0 {
                if last != u32::MAX && minute - last < gap {
                    gap = minute - last;
                }
                if first == u32::MAX {
                    first = minute;
                }
                last = minute;
            }
            minute += 1;
        }
        if first != u32::MAX && first != last && 60 - last + first < gap {
            gap = 60 - last + first;
        }
        gap
    }

    /// Whether the cron fires on `date`.
    pub const fn fires_on(&self, date: Date) -> bool {
        self.months & (1 << date.month()) != 0
            && self.days & (1 << date.day()) != 0
            && self.weekdays & (1 << date.weekday().cron_number()) != 0
    }

    /// Whether the cron fires at `at`.
    pub const fn fires_at(&self, at: LocalMinute) -> bool {
        let (hour, minute) = (at.minute / 60, at.minute % 60);
        self.fires_on(at.date) && self.hours & (1 << hour) != 0 && self.minutes & (1 << minute) != 0
    }

    /// The first minute strictly after `after` when it fires, within
    /// [`MAX_CRON_DAYS`] days.
    pub fn next_after(&self, after: LocalMinute) -> Option<LocalMinute> {
        let (mut date, mut from) = match after.minute + 1 {
            MINUTES_PER_DAY => (after.date.next()?, 0),
            minute => (after.date, minute),
        };
        for _ in 0..MAX_CRON_DAYS {
            if self.fires_on(date) {
                for minute in from..MINUTES_PER_DAY {
                    let at = LocalMinute { date, minute };
                    if self.fires_at(at) {
                        return Some(at);
                    }
                }
            }
            date = date.next()?;
            from = 0;
        }
        None
    }
}

/// Field `index` of a cron: items separated by `,`.
const fn parse_field(
    bytes: &[u8],
    start: usize,
    end: usize,
    index: usize,
) -> Result<Field, CronError> {
    let (low, high) = CRON_RANGES[index];
    let any = end == start + 1 && bytes[start] == b'*';
    let mut bits: u64 = 0;
    let mut at = start;
    while at <= end {
        let mut stop = at;
        while stop < end && bytes[stop] != b',' {
            stop += 1;
        }
        bits |= match parse_item(bytes, at, stop, low, high) {
            Ok(item) => item,
            Err(problem) => return Err(cron_error(problem, Some(index), (at, stop))),
        };
        at = stop + 1;
    }
    Ok(Field { bits, any })
}

/// One item: `*`, `a`, `a-b`, `*/step` or `a-b/step` (never `a/step`).
const fn parse_item(
    bytes: &[u8],
    start: usize,
    end: usize,
    low: u32,
    high: u32,
) -> Result<u64, CronProblem> {
    if start >= end {
        return Err(CronProblem::Malformed);
    }
    // The `/step`, if any.
    let mut slash = start;
    while slash < end && bytes[slash] != b'/' {
        slash += 1;
    }
    let step = if slash < end {
        match number(bytes, slash + 1, end) {
            Some(step) => step,
            None => return Err(CronProblem::Malformed),
        }
    } else {
        1
    };
    let (from, to) = if slash == start + 1 && bytes[start] == b'*' {
        (low, high)
    } else {
        let mut dash = start;
        while dash < slash && bytes[dash] != b'-' {
            dash += 1;
        }
        let Some(from) = number(bytes, start, dash) else {
            return Err(CronProblem::Malformed);
        };
        let to = if dash < slash {
            match number(bytes, dash + 1, slash) {
                Some(to) => to,
                None => return Err(CronProblem::Malformed),
            }
        } else if slash < end {
            // `a/step` (from a to the end) is not accepted: write `a-b/step`.
            return Err(CronProblem::Malformed);
        } else {
            from
        };
        (from, to)
    };
    if from < low || to > high {
        return Err(CronProblem::OutOfRange);
    }
    if from > to || step == 0 || step > high - low + 1 {
        return Err(CronProblem::BadRange);
    }
    let mut bits = 0u64;
    let mut value = from;
    while value <= to {
        bits |= 1 << value;
        value += step;
    }
    Ok(bits)
}

/// The decimal number in `bytes[start..end]` (1 to 4 digits).
const fn number(bytes: &[u8], start: usize, end: usize) -> Option<u32> {
    if start >= end || end - start > 4 {
        return None;
    }
    digits(bytes, start, end - start)
}

impl CronError {
    /// The message `define_handler!` stops the build with, naming the
    /// handler, the cron and what is wrong.
    pub const fn message(&self, handler: &str, text: &str) -> Message {
        let head = Message::new()
            .push("handler `")
            .push(handler)
            .push("`: cron `")
            .push(text)
            .push("`: ");
        let head = match self.field {
            Some(field) => {
                let (_, rest) = text.as_bytes().split_at(self.item.0);
                let (item, _) = rest.split_at(self.item.1 - self.item.0);
                let item = match core::str::from_utf8(item) {
                    Ok(item) => item,
                    Err(_) => "?",
                };
                head.push("field ")
                    .push_number(field as u64 + 1)
                    .push(" (")
                    .push(CRON_FIELDS[field])
                    .push(", ")
                    .push_number(CRON_RANGES[field].0 as u64)
                    .push("-")
                    .push_number(CRON_RANGES[field].1 as u64)
                    .push("): `")
                    .push(item)
                    .push("` ")
            }
            None => head,
        };
        match self.problem {
            CronProblem::FieldCount(count) => head
                .push("has ")
                .push_number(count as u64)
                .push(" fields; write five: minute hour day-of-month month day-of-week (in UTC, or `tz: <calendar>`)"),
            CronProblem::Seconds => head.push(
                "has six fields: a field of seconds would fire more often than MIN_TICK (one minute); write five: minute hour day-of-month month day-of-week",
            ),
            CronProblem::Malformed => head.push(
                "is not `*`, `a`, `a-b`, `*/step` or `a-b/step` (numbers only; lists with `,`)",
            ),
            CronProblem::OutOfRange => head.push("is out of the field's range"),
            CronProblem::BadRange => head.push(
                "is an empty range or a step of 0 or larger than the field",
            ),
            CronProblem::BothDays => head.push(
                "restricts both the day of the month and the day of the week; restrict one, and write `*` in the other",
            ),
            CronProblem::Never => head.push(
                "never fires: no month it names has a day of the month it names",
            ),
            CronProblem::TooFrequent => head.push("fires more often than MIN_TICK"),
        }
    }
}

/// A `Tick` handler's schedule: its cron and the calendar whose zone it is
/// read in (`None`: UTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickMeta {
    /// The cron, as written.
    pub text: &'static str,
    /// The cron.
    pub cron: Cron,
    /// The calendar whose time zone it is read in; `None` is UTC.
    pub zone: Option<&'static CalendarMeta>,
}

impl TickMeta {
    /// The time zone it is read in.
    pub const fn zone_name(&self) -> &'static str {
        match self.zone {
            Some(calendar) => calendar.zone,
            None => "UTC",
        }
    }
}
