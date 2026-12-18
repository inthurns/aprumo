//! The pure parts of plan 0.3, D5 against naive models: dates, business
//! days (holidays, the turn of the year) and the next firing of a cron.
//! Time zones are Postgres's (tested in `aprumo-postgres/tests/schedule.rs`).

use std::collections::BTreeSet;

use aprumo::schedule::{
    CalendarMeta, Cron, CronProblem, Date, LocalMinute, MAX_AFTER_DAYS, MINUTES_PER_DAY, Weekday,
    calendar_problem,
};
use proptest::prelude::*;

/// Every Tuesday and Thursday of 2026 and 2027, and the two New Years.
fn holiday_text() -> String {
    let mut out = String::new();
    let mut day = Date::parse("2026-01-01")
        .map(Date::days_since_epoch)
        .unwrap_or(0);
    let last = Date::parse("2028-01-01")
        .map(Date::days_since_epoch)
        .unwrap_or(0);
    while day <= last {
        let Some(date) = Date::from_days_since_epoch(day) else {
            break;
        };
        let new_year = date.month() == 1 && date.day() == 1;
        if new_year || matches!(date.weekday(), Weekday::Tue | Weekday::Thu) {
            out.push_str(&date.to_string());
            out.push('\n');
        }
        day += 1;
    }
    out
}

fn calendar(weekend: u8, holidays: &'static str) -> CalendarMeta {
    CalendarMeta {
        name: "model",
        path: "tests::model",
        weekend,
        holidays,
        zone: "UTC",
    }
}

/// Day by day, from first principles: 1970-01-01 was a Thursday.
fn model_add(from: i64, n: u32, weekend: u8, holidays: &BTreeSet<i64>) -> Option<i64> {
    let mut day = from;
    let mut left = n;
    while left > 0 {
        day += 1;
        if day - from > i64::from(MAX_AFTER_DAYS) {
            return None;
        }
        let weekday = (day + 3).rem_euclid(7);
        if weekend & (1 << weekday) == 0 && !holidays.contains(&day) {
            left -= 1;
        }
    }
    Some(day)
}

proptest! {
    #[test]
    fn dates_round_trip(days in -719_162i64..2_932_896) {
        let date = Date::from_days_since_epoch(days).ok_or("in range").map_err(TestCaseError::fail)?;
        prop_assert_eq!(date.days_since_epoch(), days);
        prop_assert_eq!(Date::parse(&date.to_string()), Some(date));
        // The weekday follows the day count (Thursday 1970-01-01).
        prop_assert_eq!(i64::from(date.weekday().index()), (days + 3).rem_euclid(7));
    }

    #[test]
    fn business_days_match_the_model(
        from in 20_300i64..20_900,
        n in 0u32..=60,
        weekend in 0u8..0x7f,
    ) {
        let text: &'static str = Box::leak(holiday_text().into_boxed_str());
        let set: BTreeSet<i64> = text.lines().filter_map(Date::parse).map(Date::days_since_epoch).collect();
        let cal = calendar(weekend, text);
        let start = Date::from_days_since_epoch(from).ok_or("in range").map_err(TestCaseError::fail)?;
        let got = cal.add_business_days(start, n).map(Date::days_since_epoch);
        let want = if n == 0 { Some(from) } else { model_add(from, n, weekend, &set) };
        prop_assert_eq!(got, want);
        for day in [from, from + 1, from + 2] {
            let date = Date::from_days_since_epoch(day).ok_or("in range").map_err(TestCaseError::fail)?;
            let off = weekend & (1 << (day + 3).rem_euclid(7)) != 0 || set.contains(&day);
            prop_assert_eq!(cal.is_business_day(date), !off);
        }
    }

    #[test]
    fn the_next_firing_is_the_first_matching_minute(
        minute in prop::sample::select(vec!["*", "0", "30", "*/15", "5-10", "0,45"]),
        hour in prop::sample::select(vec!["*", "3", "9-17", "*/6", "23"]),
        dom in prop::sample::select(vec!["*", "1", "29", "31", "10-12"]),
        month in prop::sample::select(vec!["*", "2", "1-3", "12"]),
        dow in prop::sample::select(vec!["*", "0", "1-5", "6"]),
        from in 20_400i64..20_800,
        at in 0u16..MINUTES_PER_DAY,
    ) {
        // At most one of the two days restricted: the other is `*`.
        let (dom, dow) = if dom != "*" && dow != "*" { (dom, "*") } else { (dom, dow) };
        let text = format!("{minute} {hour} {dom} {month} {dow}");
        let cron = match Cron::parse(&text) {
            Ok(cron) => cron,
            // `31 2` or `29 2`-free years: refused only when it never fires.
            Err(error) => {
                prop_assert_eq!(error.problem, CronProblem::Never, "{}", text);
                return Ok(());
            }
        };
        let date = Date::from_days_since_epoch(from).ok_or("in range").map_err(TestCaseError::fail)?;
        let start = LocalMinute::new(date, at).ok_or("a minute").map_err(TestCaseError::fail)?;
        let got = cron.next_after(start);
        // Brute force, minute by minute, up to five years.
        let mut want = None;
        let mut day = from;
        let mut minute_of_day = u32::from(at) + 1;
        'search: while day < from + 5 * 366 {
            let d = Date::from_days_since_epoch(day).ok_or("in range").map_err(TestCaseError::fail)?;
            while minute_of_day < u32::from(MINUTES_PER_DAY) {
                let m = u16::try_from(minute_of_day).map_err(|_| TestCaseError::fail("minute"))?;
                let candidate = LocalMinute::new(d, m).ok_or("a minute").map_err(TestCaseError::fail)?;
                if cron.fires_at(candidate) {
                    want = Some(candidate);
                    break 'search;
                }
                minute_of_day += 1;
            }
            day += 1;
            minute_of_day = 0;
        }
        prop_assert_eq!(got, want, "{} after {}", text, start);
    }
}

#[test]
fn the_turn_of_the_year_skips_new_year() -> Result<(), &'static str> {
    let text: &'static str = Box::leak(holiday_text().into_boxed_str());
    let cal = calendar(0b110_0000, text);
    // Wednesday 2026-12-30 + 1: Thursday 31 is a holiday (every Thursday),
    // Friday 2027-01-01 too (New Year): Monday 2027-01-04.
    let wednesday = Date::parse("2026-12-30").ok_or("a date")?;
    assert_eq!(
        cal.add_business_days(wednesday, 1),
        Date::parse("2027-01-04")
    );
    // Two years of Tuesdays and Thursdays, and 2028-01-01 (a Saturday).
    assert_eq!(cal.last_holiday(), Date::parse("2028-01-01"));
    Ok(())
}

#[test]
fn a_calendar_is_checked_line_by_line() {
    let ok = calendar(0b110_0000, "2026-01-01\n2026-12-25\n");
    assert!(calendar_problem(&ok).is_none());
    let no_newline = calendar(0b110_0000, "2026-01-01\n2026-12-25");
    assert!(calendar_problem(&no_newline).is_none());
    let message = |cal: &CalendarMeta| {
        calendar_problem(cal)
            .map(|m| m.as_str().to_owned())
            .unwrap_or_default()
    };
    let crlf = calendar(0, "2026-01-01\r\n");
    assert!(message(&crlf).contains("line 1"), "{}", message(&crlf));
    let blank = calendar(0, "2026-01-01\n\n2026-02-01\n");
    assert!(message(&blank).contains("line 2"), "{}", message(&blank));
    let twice = calendar(0, "2026-01-01\n2026-01-01\n");
    assert!(message(&twice).contains("line 2"), "{}", message(&twice));
    let leap = calendar(0, "2027-02-29\n");
    assert!(message(&leap).contains("2027-02-29"), "{}", message(&leap));
}
