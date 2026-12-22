//! The last hour in full and the last 24 hours as one-minute averages, in memory.

use chrono::{DateTime, Duration, Utc};
use std::collections::{BTreeMap, VecDeque};
use switchyard_proto::{Load, MachinePeriod, MachinePoint};

pub const HOUR_POINTS: usize = 360;
pub const DAY_MINUTES: usize = 24 * 60;

#[derive(Default)]
pub struct History {
    hour: VecDeque<MachinePoint>,
    minutes: VecDeque<MachinePoint>,
    open: Vec<MachinePoint>,
}

fn minute_of(at: DateTime<Utc>) -> i64 {
    at.timestamp().div_euclid(60)
}

fn mean<T: Copy>(values: impl Iterator<Item = Option<T>>, to_f: impl Fn(T) -> f64) -> Option<f64> {
    let (sum, n) = values
        .flatten()
        .fold((0.0, 0u32), |(s, n), v| (s + to_f(v), n + 1));
    (n > 0).then(|| sum / f64::from(n))
}

fn average_load<'a>(loads: impl Iterator<Item = &'a Load> + Clone) -> Load {
    Load {
        cpu_percent: mean(loads.clone().map(|l| l.cpu_percent), |v| v),
        memory_bytes: mean(loads.clone().map(|l| l.memory_bytes), |v| v as f64)
            .map(|v| v.round() as u64),
        disk_bytes_per_second: mean(loads.clone().map(|l| l.disk_bytes_per_second), |v| v),
        network_bytes_per_second: mean(loads.map(|l| l.network_bytes_per_second), |v| v),
    }
}

/// The points of one minute as a single point stamped with the start of that minute.
fn average(points: &[MachinePoint]) -> MachinePoint {
    let minute_start =
        DateTime::from_timestamp(minute_of(points[0].at) * 60, 0).unwrap_or(points[0].at);
    let mut ids: Vec<&String> = points.iter().flat_map(|p| p.sessions.keys()).collect();
    ids.sort();
    ids.dedup();
    let sessions: BTreeMap<String, Load> = ids
        .into_iter()
        .map(|id| {
            (
                id.clone(),
                average_load(points.iter().filter_map(|p| p.sessions.get(id))),
            )
        })
        .collect();
    MachinePoint {
        at: minute_start,
        total: average_load(points.iter().map(|p| &p.total)),
        sessions,
    }
}

impl History {
    pub fn push(&mut self, point: MachinePoint) {
        let now = point.at;
        if let Some(open) = self.open.first() {
            if minute_of(open.at) != minute_of(point.at) {
                let closed = average(&self.open);
                self.open.clear();
                self.minutes.push_back(closed);
            }
        }
        self.hour.push_back(point.clone());
        self.open.push(point);
        while self.hour.len() > HOUR_POINTS
            || self
                .hour
                .front()
                .is_some_and(|p| now - p.at > Duration::hours(1))
        {
            self.hour.pop_front();
        }
        while self.minutes.len() > DAY_MINUTES
            || self
                .minutes
                .front()
                .is_some_and(|p| now - p.at > Duration::hours(24))
        {
            self.minutes.pop_front();
        }
    }

    pub fn points(&self, period: MachinePeriod) -> Vec<MachinePoint> {
        match period {
            MachinePeriod::Hour => self.hour.iter().cloned().collect(),
            MachinePeriod::Day => {
                let mut out: Vec<MachinePoint> = self.minutes.iter().cloned().collect();
                if !self.open.is_empty() {
                    out.push(average(&self.open));
                }
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap()
    }

    fn point(secs: i64, cpu: f64, session: Option<(&str, f64)>) -> MachinePoint {
        MachinePoint {
            at: at(secs),
            total: Load {
                cpu_percent: Some(cpu),
                memory_bytes: Some(100),
                disk_bytes_per_second: None,
                network_bytes_per_second: Some(10.0),
            },
            sessions: session
                .map(|(id, c)| {
                    (
                        id.to_string(),
                        Load {
                            cpu_percent: Some(c),
                            ..Load::default()
                        },
                    )
                })
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn the_hour_keeps_full_samples_up_to_its_bound() {
        let mut h = History::default();
        for i in 0..400 {
            h.push(point(i * 10, 1.0, None));
        }
        let pts = h.points(MachinePeriod::Hour);
        assert_eq!(pts.len(), HOUR_POINTS);
        assert_eq!(pts.last().unwrap().at, at(3990));
        assert_eq!(pts[0].at, at(3990 - 359 * 10));
    }

    #[test]
    fn old_hour_points_are_dropped_by_age_after_a_pause() {
        let mut h = History::default();
        h.push(point(0, 1.0, None));
        h.push(point(5000, 1.0, None));
        assert_eq!(h.points(MachinePeriod::Hour).len(), 1);
    }

    #[test]
    fn day_points_are_one_minute_averages_including_the_open_minute() {
        let mut h = History::default();
        // 1_800_000_000 is a multiple of 60: seconds 0..59 are one minute
        h.push(point(0, 10.0, Some(("s1", 20.0))));
        h.push(point(10, 20.0, Some(("s1", 40.0))));
        h.push(point(70, 50.0, None));
        let day = h.points(MachinePeriod::Day);
        assert_eq!(day.len(), 2);
        assert_eq!(day[0].at, at(0));
        assert_eq!(day[0].total.cpu_percent, Some(15.0));
        assert_eq!(day[0].total.disk_bytes_per_second, None);
        assert_eq!(day[0].sessions["s1"].cpu_percent, Some(30.0));
        assert_eq!(day[1].at, at(60));
        assert_eq!(day[1].total.cpu_percent, Some(50.0));
        // the full samples are still all there for the hour
        assert_eq!(h.points(MachinePeriod::Hour).len(), 3);
    }

    #[test]
    fn a_session_that_ended_keeps_its_past_points() {
        let mut h = History::default();
        h.push(point(0, 1.0, Some(("gone", 5.0))));
        h.push(point(10, 1.0, None));
        let hour = h.points(MachinePeriod::Hour);
        assert!(hour[0].sessions.contains_key("gone"));
        assert!(hour[1].sessions.is_empty());
    }

    #[test]
    fn the_day_is_bounded_in_count_and_age() {
        let mut h = History::default();
        for m in 0..(DAY_MINUTES as i64 + 50) {
            h.push(point(m * 60, 1.0, None));
        }
        let day = h.points(MachinePeriod::Day);
        // closed minutes are bounded; the open one is added on top
        assert!(day.len() <= DAY_MINUTES + 1);
        assert!(day.len() > DAY_MINUTES - 5);
        let mut h = History::default();
        h.push(point(0, 1.0, None));
        h.push(point(120, 1.0, None));
        h.push(point(200_000, 1.0, None));
        assert!(h.points(MachinePeriod::Day).len() <= 2);
    }
}
