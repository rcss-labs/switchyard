//! The timeline's axis over a change of the clock. A test binary of its own: it sets the zone of
//! the whole process.

use app_core::timeline::{self, Axis, Scale};
use chrono::{DateTime, Local, Utc};

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

#[test]
fn days_and_hours_stay_round_over_a_change_of_the_clock() {
    std::env::set_var("TZ", "Europe/Berlin");
    let ticks = |from: &str, to: &str, width: f64| {
        let axis = Axis {
            from: at(from),
            to: at(to),
            breaks: vec![],
        };
        timeline::ticks(&Scale::new(&axis, width), Local, false)
            .into_iter()
            .map(|t| (t.words, t.x.round()))
            .collect::<Vec<_>>()
    };
    let says = |words: &str, x: f64| (words.to_string(), x);
    // 24 Oct 00:00 to 28 Oct 00:00 in Berlin: 97 hours, the clock goes back on the 25th. The
    // labels at the two ends are kept inside the axis.
    let found = ticks("2026-10-23T22:00:00Z", "2026-10-27T23:00:00Z", 970.0);
    assert_eq!(
        found[1..4],
        [
            says("25 Oct", 240.0),
            says("26 Oct", 490.0),
            says("27 Oct", 730.0)
        ]
    );
    let words: Vec<String> = found.into_iter().map(|t| t.0).collect();
    assert_eq!(words, ["24 Oct", "25 Oct", "26 Oct", "27 Oct", "28 Oct"]);
    // Every third local hour of that night, the two o'clock that comes twice counted once.
    let found = ticks("2026-10-24T22:00:00Z", "2026-10-25T08:00:00Z", 400.0);
    assert_eq!(found[1..3], [says("03:00", 160.0), says("06:00", 280.0)]);
    let words: Vec<String> = found.into_iter().map(|t| t.0).collect();
    assert_eq!(words, ["00:00", "03:00", "06:00", "09:00"]);
}
