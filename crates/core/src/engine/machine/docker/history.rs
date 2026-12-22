//! The processor share of one container over time, kept to answer for the points of
//! `MachineStatus.history` by time.
//!
//! A reading says how busy the container was between the previous reading and this one, so
//! that is what is stored: an interval with a share. A point of the hour view takes the
//! interval it falls into, a point of the day view (a minute) takes the time-weighted mean of
//! the intervals that overlap that minute.

use chrono::{DateTime, Duration, Utc};
use std::collections::VecDeque;
use switchyard_proto::MachinePeriod;

/// A longer gap between two readings tells nothing about what happened in it.
const LONGEST_INTERVAL: Duration = Duration::seconds(120);
const RAW_KEPT: usize = 720;
const MINUTES_KEPT: usize = 24 * 60 + 2;
/// A minute with less than this much reading in it is not known.
const MIN_COVERED_SECONDS: f64 = 10.0;

#[derive(Debug, Clone)]
struct Interval {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    percent: f64,
}

#[derive(Debug, Clone)]
struct Minute {
    number: i64,
    weighted: f64,
    covered: f64,
}

#[derive(Debug, Clone, Default)]
pub struct CpuHistory {
    raw: VecDeque<Interval>,
    minutes: VecDeque<Minute>,
}

fn minute_number(at: DateTime<Utc>) -> i64 {
    at.timestamp().div_euclid(60)
}

impl CpuHistory {
    /// The share the container used between `from` and `to`.
    pub fn record(&mut self, from: DateTime<Utc>, to: DateTime<Utc>, percent: f64) {
        if to <= from || to - from > LONGEST_INTERVAL || !percent.is_finite() {
            return;
        }
        if self.raw.back().is_some_and(|last| from < last.from) {
            return;
        }
        self.raw.push_back(Interval { from, to, percent });
        while self.raw.len() > RAW_KEPT {
            self.raw.pop_front();
        }
        for number in minute_number(from)..=minute_number(to) {
            let start = number * 60;
            let overlap = (to.timestamp_millis().min((start + 60) * 1000)
                - from.timestamp_millis().max(start * 1000))
            .max(0) as f64
                / 1000.0;
            if overlap == 0.0 {
                continue;
            }
            match self.minutes.back_mut() {
                Some(m) if m.number == number => {
                    m.weighted += overlap * percent;
                    m.covered += overlap;
                }
                _ => self.minutes.push_back(Minute {
                    number,
                    weighted: overlap * percent,
                    covered: overlap,
                }),
            }
        }
        let newest = minute_number(to);
        while self
            .minutes
            .front()
            .is_some_and(|m| newest - m.number > 24 * 60 || self.minutes.len() > MINUTES_KEPT)
        {
            self.minutes.pop_front();
        }
    }

    /// One entry for each of `points`, which are oldest first.
    pub fn align(&self, points: &[DateTime<Utc>], period: MachinePeriod) -> Vec<Option<f64>> {
        match period {
            MachinePeriod::Hour => {
                let mut next = 0;
                points
                    .iter()
                    .map(|&at| {
                        while self.raw.get(next).is_some_and(|i| i.to < at) {
                            next += 1;
                        }
                        self.raw
                            .get(next)
                            .filter(|i| i.from < at && at <= i.to)
                            .map(|i| i.percent)
                    })
                    .collect()
            }
            MachinePeriod::Day => points
                .iter()
                .map(|&at| {
                    let number = minute_number(at);
                    let found = self
                        .minutes
                        .binary_search_by_key(&number, |m| m.number)
                        .ok()?;
                    let m = &self.minutes[found];
                    (m.covered >= MIN_COVERED_SECONDS).then(|| m.weighted / m.covered)
                })
                .collect(),
        }
    }

    #[cfg(test)]
    fn minutes_kept(&self) -> usize {
        self.minutes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, 4, 10, minute, second)
            .unwrap()
    }

    #[test]
    fn a_point_of_the_hour_takes_the_reading_that_covers_its_time() {
        let mut h = CpuHistory::default();
        // read at :04, :14, :24 ... while the points are at :00, :10, :20 ...
        h.record(at(0, 4), at(0, 14), 10.0);
        h.record(at(0, 14), at(0, 24), 20.0);
        h.record(at(0, 24), at(0, 34), 30.0);
        let points = [at(0, 0), at(0, 10), at(0, 20), at(0, 30), at(0, 40)];
        assert_eq!(
            h.align(&points, MachinePeriod::Hour),
            [None, Some(10.0), Some(20.0), Some(30.0), None]
        );
    }

    #[test]
    fn a_pause_in_the_reading_is_a_gap_not_an_average_over_the_pause() {
        let mut h = CpuHistory::default();
        h.record(at(0, 0), at(0, 10), 40.0);
        // nobody looked for ten minutes
        h.record(at(0, 10), at(10, 10), 5.0);
        h.record(at(10, 10), at(10, 20), 50.0);
        let points = [at(0, 8), at(5, 0), at(10, 15)];
        assert_eq!(
            h.align(&points, MachinePeriod::Hour),
            [Some(40.0), None, Some(50.0)]
        );
    }

    #[test]
    fn the_day_view_takes_the_mean_of_each_minute_by_the_time_read() {
        let mut h = CpuHistory::default();
        // 30 s at 10 %, 10 s at 40 %, then a minute that is read only briefly
        h.record(at(0, 0), at(0, 30), 10.0);
        h.record(at(0, 30), at(0, 40), 40.0);
        h.record(at(0, 40), at(1, 5), 20.0);
        h.record(at(2, 0), at(2, 4), 99.0);
        let minutes = [at(0, 0), at(1, 0), at(2, 0), at(3, 0)];
        let got = h.align(&minutes, MachinePeriod::Day);
        assert_eq!(got.len(), 4);
        // (30*10 + 10*40 + 20*20) / 60
        assert!((got[0].unwrap() - 1100.0 / 60.0).abs() < 1e-9, "{got:?}");
        // only 5 s of the second minute were read: not enough to say
        assert_eq!(got[1], None);
        assert_eq!(got[2], None);
        assert_eq!(got[3], None);
    }

    #[test]
    fn there_is_always_one_entry_for_each_point_and_old_minutes_go() {
        let mut h = CpuHistory::default();
        assert_eq!(h.align(&[], MachinePeriod::Hour), Vec::<Option<f64>>::new());
        let start = at(0, 0);
        for n in 0..(30 * 60) {
            let from = start + Duration::minutes(n);
            h.record(from, from + Duration::seconds(60), 1.0);
        }
        assert!(h.minutes_kept() <= MINUTES_KEPT);
        let points: Vec<_> = (0..5).map(|n| start + Duration::minutes(n)).collect();
        // the first minutes are older than a day by now
        assert_eq!(h.align(&points, MachinePeriod::Day), vec![None; 5]);
        assert_eq!(h.align(&points, MachinePeriod::Hour).len(), 5);
        assert!(h.raw.len() <= RAW_KEPT);
    }
}
