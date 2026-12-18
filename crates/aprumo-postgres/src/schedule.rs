//! Time zones for `after: N business_days(<calendar>)` and
//! `Tick("<cron>", tz: <calendar>)`, from Postgres.
//!
//! The calendar arithmetic is `aprumo::schedule`'s, in pure Rust; what a
//! local date and time is in a zone comes from the database's own time zone
//! data, so the base carries no copy of its own (and no new dependency).
//! Instants travel as microseconds since 1970-01-01 UTC (an `i64`), the
//! resolution of `timestamptz`.
//!
//! Daylight saving: a local time that does not exist (the hour skipped in
//! spring) is read forward (02:30 becomes 03:30); one that happens twice
//! (the hour repeated in autumn) is the later one, as Postgres reads them.
// Refs: plan 0.3; D5.

use aprumo::schedule::{CalendarMeta, Date, LocalMinute, MINUTES_PER_DAY, TickMeta};
use tokio_postgres::GenericClient;

use crate::Error;

/// SQLSTATE `invalid_parameter_value`: what Postgres says of a time zone
/// it does not know.
const UNKNOWN_ZONE: &str = "22023";

/// A failure of a query in `calendar`'s zone: an unknown zone is named
/// (`Error::UnknownZone`), anything else is as the database said.
fn in_zone(calendar: &CalendarMeta) -> impl Fn(tokio_postgres::Error) -> Error + '_ {
    move |error| {
        let unknown = error
            .as_db_error()
            .is_some_and(|db| db.code().code() == UNKNOWN_ZONE);
        match unknown {
            true => Error::UnknownZone {
                calendar: calendar.name.to_owned(),
                zone: calendar.zone.to_owned(),
            },
            false => error.into(),
        }
    }
}

/// A local time the database gave that does not read as one.
fn unreadable(calendar: &CalendarMeta, micros: i64, local: String) -> Error {
    Error::LocalTime {
        calendar: calendar.name.to_owned(),
        zone: calendar.zone.to_owned(),
        micros,
        local,
    }
}

/// Microseconds in a minute.
const MICROS_PER_MINUTE: i64 = 60_000_000;
/// Microseconds in a day.
const MICROS_PER_DAY: i64 = 24 * 60 * MICROS_PER_MINUTE;
/// Most local candidates [`next_tick`] tries: each one at or before the
/// instant it starts from (a repeated hour) sends it to the next. Two are
/// enough for any zone; the rest is margin.
pub const MAX_TICK_CANDIDATES: usize = 4;

/// A calendar whose zone the database does not know.
#[derive(Debug, thiserror::Error)]
pub enum ZoneError {
    /// The zone of `calendar` is not in `pg_timezone_names`.
    #[error("calendar `{calendar}`: the database does not know the time zone `{zone}`")]
    Unknown {
        /// The calendar.
        calendar: String,
        /// Its zone, as written.
        zone: String,
    },
    /// The check itself failed.
    #[error(transparent)]
    Storage(#[from] Error),
}

impl From<tokio_postgres::Error> for ZoneError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Storage(error.into())
    }
}

/// Refuses the first calendar whose zone the database does not know (the
/// worker checks its catalog's calendars before it starts).
pub async fn check_zones<C: GenericClient>(
    client: &C,
    calendars: &[CalendarMeta],
) -> Result<(), ZoneError> {
    for calendar in calendars {
        let known = client
            .query_opt(
                "SELECT 1 FROM pg_catalog.pg_timezone_names WHERE name = $1",
                &[&calendar.zone],
            )
            .await?;
        if known.is_none() {
            return Err(ZoneError::Unknown {
                calendar: calendar.name.to_owned(),
                zone: calendar.zone.to_owned(),
            });
        }
    }
    Ok(())
}

/// `base` plus `days` business days of `calendar`, at the same local time
/// of its zone; `None` past `aprumo::schedule::MAX_AFTER_DAYS` days (a row
/// due that far is born dead, `after_too_far`).
pub async fn business_days_due<C: GenericClient>(
    client: &C,
    base: i64,
    days: u32,
    calendar: &CalendarMeta,
) -> Result<Option<i64>, Error> {
    let row = client
        .query_one(
            "SELECT to_char((timestamptz 'epoch' + $1::bigint * interval '1 microsecond')
                            AT TIME ZONE $2, 'YYYY-MM-DD')",
            &[&base, &calendar.zone],
        )
        .await
        .map_err(in_zone(calendar))?;
    let local: String = row.try_get(0)?;
    let Some(from) = Date::parse(&local) else {
        return Err(unreadable(calendar, base, local));
    };
    let Some(due) = calendar.add_business_days(from, days) else {
        return Ok(None);
    };
    let row = client
        .query_one(
            "SELECT (extract(epoch FROM
                        (($3::text::date
                          + ((timestamptz 'epoch' + $1::bigint * interval '1 microsecond')
                             AT TIME ZONE $2)::time)
                         AT TIME ZONE $2)) * 1000000)::bigint",
            &[&base, &calendar.zone, &due.to_string()],
        )
        .await
        .map_err(in_zone(calendar))?;
    Ok(Some(row.try_get(0)?))
}

/// The first firing of `tick` strictly after `after` (both in µs), read in
/// its zone; `None` if its cron names no minute within
/// `aprumo::schedule::MAX_CRON_DAYS`.
pub async fn next_tick<C: GenericClient>(
    client: &C,
    after: i64,
    tick: &TickMeta,
) -> Result<Option<i64>, Error> {
    // In UTC, no zone data is needed.
    let Some(calendar) = tick.zone else {
        let Some(minute) = utc_minute(after) else {
            return Ok(None);
        };
        return Ok(tick.cron.next_after(minute).map(utc_micros));
    };
    let row = client
        .query_one(
            "SELECT to_char((timestamptz 'epoch' + $1::bigint * interval '1 microsecond')
                            AT TIME ZONE $2, 'YYYY-MM-DD HH24:MI')",
            &[&after, &calendar.zone],
        )
        .await
        .map_err(in_zone(calendar))?;
    let local: String = row.try_get(0)?;
    let Some(mut from) = LocalMinute::parse(&local) else {
        return Err(unreadable(calendar, after, local));
    };
    for _ in 0..MAX_TICK_CANDIDATES {
        let Some(candidate) = tick.cron.next_after(from) else {
            return Ok(None);
        };
        let row = client
            .query_one(
                "SELECT (extract(epoch FROM ($1::text::timestamp AT TIME ZONE $2)) * 1000000)::bigint",
                &[&candidate.to_string(), &calendar.zone],
            )
            .await
            .map_err(in_zone(calendar))?;
        let instant: i64 = row.try_get(0)?;
        if instant > after {
            return Ok(Some(instant));
        }
        from = candidate;
    }
    Ok(None)
}

/// The UTC minute an instant falls in.
fn utc_minute(micros: i64) -> Option<LocalMinute> {
    let day = micros.div_euclid(MICROS_PER_DAY);
    let minute = micros.rem_euclid(MICROS_PER_DAY) / MICROS_PER_MINUTE;
    let date = Date::from_days_since_epoch(day)?;
    LocalMinute::new(date, u16::try_from(minute).ok()?)
}

/// The instant a UTC minute starts.
fn utc_micros(minute: LocalMinute) -> i64 {
    minute.date.days_since_epoch() * MICROS_PER_DAY + i64::from(minute.minute) * MICROS_PER_MINUTE
}

/// Keeps [`MINUTES_PER_DAY`] and the constants here in step.
const _: () = assert!(MICROS_PER_DAY == MINUTES_PER_DAY as i64 * MICROS_PER_MINUTE);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_minutes_round_trip() {
        for micros in [0, 59_999_999, 60_000_000, -1, 1_797_554_671_515_741] {
            let minute = utc_minute(micros);
            let back = minute.map(utc_micros);
            assert_eq!(
                back,
                Some(micros.div_euclid(MICROS_PER_MINUTE) * MICROS_PER_MINUTE)
            );
        }
    }
}
