//! When a routine is to run. Times are wall-clock times of a time zone that the caller reads
//! anew at each look, so a computer that moved goes on by its new clock.

use chrono::{
    DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc,
};
use switchyard_proto::{RoutineSchedule, Weekday};

const MOST_TIMES: usize = 24;

fn time_of(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

fn moment_of(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").ok()
}

/// Why a schedule cannot be saved.
pub(super) fn check(schedule: &RoutineSchedule) -> Result<(), &'static str> {
    match schedule {
        RoutineSchedule::Weekly { days, .. } if days.is_empty() => Err("Choose at least one day."),
        RoutineSchedule::Weekly { times, .. } if times.is_empty() => Err("Add at least one time."),
        RoutineSchedule::Weekly { times, .. } if times.len() > MOST_TIMES => {
            Err("A routine has at most 24 times a day.")
        }
        RoutineSchedule::Weekly { times, .. } if times.iter().any(|t| time_of(t).is_none()) => {
            Err("A time is written as 09:00.")
        }
        RoutineSchedule::Once { at } if moment_of(at).is_none() => {
            Err("A date and time is written as 2027-01-04T09:00.")
        }
        _ => Ok(()),
    }
}

/// When the clocks of `zone` show `local`: the first time when they show it twice, and the first
/// minute after the gap when a change to summer time skips it.
fn instant<Z: TimeZone>(zone: &Z, local: NaiveDateTime) -> Option<DateTime<Utc>> {
    // Two days: a zone once skipped a whole day.
    (0..=48 * 60).find_map(|minutes| {
        let shown = zone.from_local_datetime(&(local + TimeDelta::minutes(minutes)));
        let first = shown.clone().earliest()?.with_timezone(&Utc);
        let second = shown.latest()?.with_timezone(&Utc);
        Some(first.min(second))
    })
}

fn weekday(date: NaiveDate) -> Weekday {
    use Weekday::*;
    [Mon, Tue, Wed, Thu, Fri, Sat, Sun][date.weekday().num_days_from_monday() as usize]
}

/// Every occurrence of the dates around `near`: a week and a day each way.
fn around<Z: TimeZone>(
    schedule: &RoutineSchedule,
    zone: &Z,
    near: DateTime<Utc>,
) -> Vec<DateTime<Utc>> {
    match schedule {
        RoutineSchedule::Once { at } => moment_of(at)
            .and_then(|local| instant(zone, local))
            .into_iter()
            .collect(),
        RoutineSchedule::Weekly { days, times } => {
            let today = near.with_timezone(zone).date_naive();
            let Some(first) = today.checked_sub_days(Days::new(8)) else {
                return Vec::new();
            };
            first
                .iter_days()
                .take(17)
                .filter(|date| days.contains(&weekday(*date)))
                .flat_map(|date| {
                    let at = times.iter().filter_map(|t| time_of(t));
                    at.filter_map(move |time| instant(zone, date.and_time(time)))
                })
                .collect()
        }
    }
}

/// The first occurrence after `t`.
pub(super) fn next_after<Z: TimeZone>(
    schedule: &RoutineSchedule,
    zone: &Z,
    t: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    around(schedule, zone, t)
        .into_iter()
        .filter(|at| *at > t)
        .min()
}

/// The last occurrence after `from` and not after `to`: several missed ones are one.
pub(super) fn latest_between<Z: TimeZone>(
    schedule: &RoutineSchedule,
    zone: &Z,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    around(schedule, zone, to)
        .into_iter()
        .filter(|at| *at > from && *at <= to)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::{Asia, Australia, Europe, Tz};
    use switchyard_proto::Weekday::{self, *};

    fn weekly(days: &[Weekday], times: &[&str]) -> RoutineSchedule {
        RoutineSchedule::Weekly {
            days: days.to_vec(),
            times: times.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn daily(time: &str) -> RoutineSchedule {
        weekly(&[Mon, Tue, Wed, Thu, Fri, Sat, Sun], &[time])
    }

    fn once(at: &str) -> RoutineSchedule {
        RoutineSchedule::Once { at: at.into() }
    }

    fn utc(at: &str) -> DateTime<Utc> {
        format!("{at}:00Z").parse().unwrap()
    }

    /// The first `n` occurrences after `from`.
    fn run_of(schedule: &RoutineSchedule, zone: Tz, from: &str, n: usize) -> Vec<DateTime<Utc>> {
        let mut t = utc(from);
        (0..n)
            .map(|_| {
                t = next_after(schedule, &zone, t).unwrap();
                t
            })
            .collect()
    }

    fn times(at: &[&str]) -> Vec<DateTime<Utc>> {
        at.iter().map(|t| utc(t)).collect()
    }

    #[test]
    fn weekdays_go_across_the_end_of_a_week() {
        // 2027-01-01 is a Friday.
        assert_eq!(
            run_of(
                &weekly(&[Mon, Fri], &["09:00"]),
                Tz::UTC,
                "2027-01-01T08:00",
                3
            ),
            times(&["2027-01-01T09:00", "2027-01-04T09:00", "2027-01-08T09:00"])
        );
        // One weekday only, whose time has just passed.
        assert_eq!(
            run_of(&weekly(&[Fri], &["09:00"]), Tz::UTC, "2027-01-01T09:00", 1),
            times(&["2027-01-08T09:00"])
        );
    }

    #[test]
    fn several_times_a_day_come_in_their_order() {
        let schedule = weekly(&[Mon], &["17:30", "09:00"]);
        assert_eq!(
            run_of(&schedule, Tz::UTC, "2027-01-04T00:00", 3),
            times(&["2027-01-04T09:00", "2027-01-04T17:30", "2027-01-11T09:00"])
        );
    }

    #[test]
    fn the_times_are_those_of_the_zone() {
        // Jerusalem is two hours ahead in January.
        assert_eq!(
            run_of(&daily("09:00"), Asia::Jerusalem, "2027-01-04T00:00", 1),
            times(&["2027-01-04T07:00"])
        );
        // The same look in another zone, after the computer moved.
        assert_eq!(
            run_of(&daily("09:00"), Europe::London, "2027-01-04T07:00", 1),
            times(&["2027-01-04T09:00"])
        );
    }

    #[test]
    fn a_time_the_change_of_clocks_skips_runs_right_after_the_gap() {
        // London goes from 01:00 to 02:00 on 2027-03-28, Sydney from 02:00 to 03:00 on 10-03.
        assert_eq!(
            run_of(&daily("01:30"), Europe::London, "2027-03-27T12:00", 2),
            times(&["2027-03-28T01:00", "2027-03-29T00:30"])
        );
        assert_eq!(
            run_of(&daily("02:30"), Australia::Sydney, "2027-10-02T00:00", 2),
            times(&["2027-10-02T16:00", "2027-10-03T15:30"])
        );
    }

    #[test]
    fn a_time_that_comes_twice_runs_the_first_time_only() {
        // London goes back from 02:00 to 01:00 on 2027-10-31, Sydney from 03:00 to 02:00 on 04-04.
        assert_eq!(
            run_of(&daily("01:30"), Europe::London, "2027-10-30T12:00", 2),
            times(&["2027-10-31T00:30", "2027-11-01T01:30"])
        );
        assert_eq!(
            run_of(&daily("02:30"), Australia::Sydney, "2027-04-03T00:00", 2),
            times(&["2027-04-03T15:30", "2027-04-04T16:30"])
        );
    }

    #[test]
    fn once_comes_one_time() {
        let schedule = once("2027-01-04T09:00");
        assert_eq!(
            next_after(&schedule, &Tz::UTC, utc("2027-01-01T00:00")),
            Some(utc("2027-01-04T09:00"))
        );
        assert_eq!(
            next_after(&schedule, &Tz::UTC, utc("2027-01-04T09:00")),
            None
        );
    }

    #[test]
    fn of_several_missed_the_last_is_taken() {
        let latest = |from, to| latest_between(&daily("09:00"), &Tz::UTC, utc(from), utc(to));
        assert_eq!(
            latest("2027-01-01T10:00", "2027-01-20T12:00"),
            Some(utc("2027-01-20T09:00"))
        );
        // `to` counts, `from` does not.
        assert_eq!(
            latest("2027-01-01T09:00", "2027-01-02T09:00"),
            Some(utc("2027-01-02T09:00"))
        );
        assert_eq!(latest("2027-01-02T09:00", "2027-01-02T10:00"), None);
        // A clock that was set back.
        assert_eq!(latest("2027-01-05T00:00", "2027-01-02T10:00"), None);
    }

    #[test]
    fn nothing_before_from_is_taken() {
        let latest = |from| {
            latest_between(
                &once("2027-01-04T09:00"),
                &Tz::UTC,
                utc(from),
                utc("2027-02-01T00:00"),
            )
        };
        assert_eq!(latest("2027-01-01T00:00"), Some(utc("2027-01-04T09:00")));
        assert_eq!(latest("2027-01-04T09:00"), None);
    }

    #[test]
    fn what_cannot_be_run_is_refused() {
        assert!(check(&daily("09:00")).is_ok());
        assert!(check(&once("2027-01-04T09:00")).is_ok());
        for bad in [
            weekly(&[], &["09:00"]),
            weekly(&[Mon], &[]),
            weekly(&[Mon], &["25:00"]),
            weekly(&[Mon], &["9"]),
            weekly(&[Mon], &["09:00"; 25]),
            once("2027-02-30T09:00"),
            once("tomorrow"),
        ] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
    }
}
