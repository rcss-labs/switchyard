//! The timeline of all agents: what it says about the pieces, the waits and the sums. It shows
//! recorded times and their sums only. Times are shown in the local zone. No GTK.

use crate::plan::{each, plain, replace_unknown};
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::Deserialize;
use serde_json::Value;
use switchyard_proto::timeline::{Lane, LaneMark, LaneMarkKind, Piece, PieceKind, Timeline};
use switchyard_proto::{AgentKind, WaitingReason};

pub fn supported(capabilities: &[String]) -> bool {
    let wanted = switchyard_proto::CAPABILITY_TIMELINE;
    capabilities.iter().any(|c| c == wanted)
}

/// The answer of `timeline.get`. A kind of a later Core is shown as mixed, a reason or a mark that
/// is unknown here is left out.
pub fn read(mut value: Value) -> Result<Timeline, String> {
    for lane in each(&mut value, "lanes") {
        if let Some(agent) = lane.get("agent") {
            if AgentKind::deserialize(agent).is_err() {
                lane["agent"] = Value::Null;
            }
        }
        for piece in each(lane, "pieces") {
            replace_unknown::<PieceKind>(piece, "kind", "mixed");
            if let Some(reason) = piece.get("reason") {
                if WaitingReason::deserialize(reason).is_err() {
                    piece["reason"] = Value::Null;
                }
            }
        }
        if let Some(marks) = lane.get_mut("marks").and_then(Value::as_array_mut) {
            marks.retain(|m| LaneMarkKind::deserialize(&m["kind"]).is_ok());
        }
    }
    // Only its name and its length are shown; the whole answer is not lost for its reason.
    if let Some(reason) = value.pointer_mut("/waited/longest/reason") {
        if WaitingReason::deserialize(&*reason).is_err() {
            *reason = "question".into();
        }
    }
    serde_json::from_value(value).map_err(|e| format!("The timeline could not be read: {e}"))
}

/// The spans offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Hours6,
    Day,
    Week,
    Month,
}

pub const SPANS: [(Span, &str); 4] = [
    (Span::Hours6, "6 hours"),
    (Span::Day, "24 hours"),
    (Span::Week, "7 days"),
    (Span::Month, "30 days"),
];

impl Span {
    /// The span ending at `now`.
    pub fn range(self, now: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>) {
        let long = match self {
            Span::Hours6 => Duration::hours(6),
            Span::Day => Duration::days(1),
            Span::Week => Duration::days(7),
            Span::Month => Duration::days(30),
        };
        (now - long, now)
    }
}

/// What one pixel stands for.
pub fn resolution(from: DateTime<Utc>, to: DateTime<Utc>, width: u32) -> u64 {
    let seconds = (to - from).num_seconds().max(0) as u64;
    (seconds / u64::from(width.max(1))).max(1)
}

pub fn x(at: DateTime<Utc>, from: DateTime<Utc>, to: DateTime<Utc>, width: f64) -> f64 {
    let span = (to - from).num_milliseconds().max(1) as f64;
    (at - from).num_milliseconds() as f64 / span * width
}

pub fn time_at(x: f64, from: DateTime<Utc>, to: DateTime<Utc>, width: f64) -> DateTime<Utc> {
    let span = (to - from).num_milliseconds() as f64;
    from + Duration::milliseconds((x / width.max(1.0) * span) as i64)
}

pub fn piece_at(lane: &Lane, at: DateTime<Utc>) -> Option<usize> {
    lane.pieces.iter().position(|p| p.from <= at && at < p.to)
}

/// "48 min", "5 h 12 min", "3 days 4 h".
pub fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    if seconds == 0 {
        "0 min".into()
    } else if minutes == 0 {
        "under 1 min".into()
    } else if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 48 * 60 {
        match minutes % 60 {
            0 => format!("{} h", minutes / 60),
            rest => format!("{} h {rest} min", minutes / 60),
        }
    } else {
        format!("{} days {} h", minutes / 1440, minutes % 1440 / 60)
    }
}

pub fn kind_word(kind: PieceKind) -> &'static str {
    match kind {
        PieceKind::Worked => "Worked",
        PieceKind::Waited => "Waited for you",
        PieceKind::YourTurn => "Finished, your turn",
        PieceKind::Review => "In review",
        PieceKind::Limit => "Stopped by a limit",
        PieceKind::Failed => "Failed",
        PieceKind::Ended => "Ended",
        PieceKind::Mixed => "Several things, too short to show apart",
    }
}

fn reason_words(reason: WaitingReason) -> &'static str {
    match reason {
        WaitingReason::Question => "a question",
        WaitingReason::Terminal => "something asked in its terminal",
        WaitingReason::Interrupted => "it was interrupted",
    }
}

/// "14:05", with the day when `dated`.
fn stamp(at: DateTime<Utc>, zone: FixedOffset, dated: bool) -> String {
    let at = at.with_timezone(&zone);
    at.format(if dated { "%-d %b %H:%M" } else { "%H:%M" })
        .to_string()
}

/// One piece exactly: what, from, to, how long and the step when it is known.
pub fn piece_words(piece: &Piece, zone: FixedOffset) -> String {
    let mut what = kind_word(piece.kind).to_string();
    if let (PieceKind::Waited, Some(reason)) = (piece.kind, piece.reason) {
        what = format!("{what}: {}", reason_words(reason));
    }
    let days =
        piece.from.with_timezone(&zone).date_naive() != piece.to.with_timezone(&zone).date_naive();
    let seconds = (piece.to - piece.from).num_seconds().max(0) as u64;
    let mut parts = vec![
        what,
        format!(
            "{} to {}",
            stamp(piece.from, zone, days),
            stamp(piece.to, zone, days)
        ),
        duration(seconds),
    ];
    if let Some(step) = &piece.step {
        parts.push(format!("step: {}", plain(step, 120)));
    }
    parts.join(" \u{b7} ")
}

/// A mark in words; one that stands for several says how many.
pub fn mark_words(mark: &LaneMark) -> String {
    let what = match mark.kind {
        LaneMarkKind::Subagent => "Subagent",
        LaneMarkKind::Question => "Question",
        LaneMarkKind::PullOpened => "Pull request opened",
        LaneMarkKind::ChecksFailed => "Checks failed",
        LaneMarkKind::Merged => "Merged",
        LaneMarkKind::Tag => "Tag",
        LaneMarkKind::Circles => "Going in circles",
        LaneMarkKind::Step => "Step finished",
    };
    let count = match mark.count.filter(|n| *n > 1) {
        Some(n) => format!(" ({n})"),
        None => String::new(),
    };
    match mark.text.as_deref().filter(|t| !t.is_empty()) {
        Some(text) => format!("{what}{count}: {}", plain(text, 120)),
        None => format!("{what}{count}"),
    }
}

/// The waits of all agents added up, when that is more than the time in which any waited. It is said
/// only beside the sentence, in its tooltip.
pub fn added_words(timeline: &Timeline) -> Option<String> {
    let added = timeline.waited.added_seconds;
    (added > timeline.waited.seconds)
        .then(|| format!("Added up over the agents: {}.", duration(added)))
}

pub fn lane_name(lane: &Lane) -> String {
    match lane.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => plain(name, 120),
        None => "Not available".into(),
    }
}

/// The lanes that have something in the span: by project, then by their first activity.
pub fn lanes(timeline: &Timeline, only_waited: bool) -> Vec<&Lane> {
    let mut lanes: Vec<&Lane> = timeline
        .lanes
        .iter()
        .filter(|l| !l.pieces.is_empty() || !l.marks.is_empty())
        .filter(|l| !only_waited || l.waited_seconds > 0)
        .collect();
    let first = |l: &Lane| {
        let pieces = l.pieces.iter().map(|p| p.from);
        pieces.chain(l.marks.iter().map(|m| m.at)).min()
    };
    lanes.sort_by_cached_key(|l| (l.project.is_none(), l.project.clone(), first(l)));
    lanes
}

/// The one sentence above the lanes.
pub fn sentence(timeline: &Timeline, zone: FixedOffset) -> String {
    if timeline.waited.seconds == 0 {
        return "No agent waited for you in this span.".into();
    }
    let mut words = format!(
        "Agents waited for you {} in this span",
        duration(timeline.waited.seconds)
    );
    if let Some(longest) = &timeline.waited.longest {
        let name = timeline
            .lanes
            .iter()
            .find(|l| l.session_id == longest.session_id)
            .map_or_else(|| "Not available".into(), lane_name);
        let dated = (timeline.to - timeline.from) > Duration::days(1);
        words.push_str(&format!(
            "; the longest was {} ({name}, {})",
            duration(longest.seconds),
            stamp(longest.from, zone, dated)
        ));
    }
    words + "."
}

/// Where the record begins, when that is inside what is looked at or the marks have a beginning.
pub fn since_words(timeline: &Timeline, zone: FixedOffset) -> Option<String> {
    let day = |at: DateTime<Utc>| at.with_timezone(&zone).format("%-d %B").to_string();
    if let Some(at) = timeline.details_since {
        return Some(format!("Details since {}.", day(at)));
    }
    let at = timeline.states_since.filter(|at| *at > timeline.from)?;
    Some(format!("Recorded since {}.", day(at)))
}
