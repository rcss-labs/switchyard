//! The timeline of all agents: its sentence and rows, its axis, how short pieces are joined into
//! a bar that can be read, and the words about them. It shows recorded times only, in the local
//! zone. No GTK.

use crate::plan::{each, plain, replace_unknown};
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::Deserialize;
use serde_json::Value;
use switchyard_proto::timeline::{Lane, LaneMark, LaneMarkKind, PieceKind, Timeline};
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

/// "Agents waited for you 17 min".
pub fn sentence(timeline: &Timeline) -> String {
    match timeline.waited.seconds {
        0 => "No agent waited for you.".into(),
        seconds => format!("Agents waited for you {}", duration(seconds)),
    }
}

/// "Longest: 8 min (NAME, 13:10)", under the sentence.
pub fn longest_words(timeline: &Timeline, zone: FixedOffset) -> Option<String> {
    let longest = timeline.waited.longest.as_ref()?;
    if timeline.waited.seconds == 0 {
        return None;
    }
    let name = timeline
        .lanes
        .iter()
        .find(|l| l.session_id == longest.session_id)
        .map_or_else(|| "Not available".into(), lane_name);
    let dated = (timeline.to - timeline.from) > Duration::days(1);
    Some(format!(
        "Longest: {} ({name}, {})",
        duration(longest.seconds),
        stamp(longest.from, zone, dated)
    ))
}

/// Where the record begins, when what was asked for begins before it.
pub fn since_words(
    timeline: &Timeline,
    asked_from: DateTime<Utc>,
    zone: FixedOffset,
) -> Option<String> {
    let at = timeline.states_since.filter(|at| *at > asked_from)?;
    Some(format!(
        "Nothing recorded before {}.",
        stamp(at, zone, true)
    ))
}

pub fn lane_name(lane: &Lane) -> String {
    match lane.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => plain(name, 120),
        None => "Not available".into(),
    }
}

/// What a row says under the name. One that lies before the axis says when it was.
pub fn row_words(lane: &Lane, axis_from: DateTime<Utc>, zone: FixedOffset) -> String {
    if let (Some(first), Some(last)) = (lane.pieces.first(), lane.pieces.last()) {
        if last.to < axis_from {
            return stamp(first.from, zone, true);
        }
    }
    match lane.waited_seconds {
        0..60 => "did not wait".into(),
        seconds => format!("waited for you {}", duration(seconds)),
    }
}

/// How long the agent was there.
fn active(lane: &Lane) -> i64 {
    lane.pieces
        .iter()
        .filter(|p| p.kind != PieceKind::Ended)
        .map(|p| (p.to - p.from).num_seconds())
        .sum()
}

pub struct Rows<'a> {
    pub shown: Vec<&'a Lane>,
    /// Removed agents that ran for under a minute: one line until they are asked for.
    pub short: Vec<&'a Lane>,
}

/// The agents that exist first, then the removed ones; inside, the most active first. An agent
/// that was never there in the span has no row.
pub fn rows(timeline: &Timeline) -> Rows<'_> {
    let mut lanes: Vec<&Lane> = timeline
        .lanes
        .iter()
        .filter(|l| l.pieces.iter().any(|p| p.kind != PieceKind::Ended))
        .collect();
    lanes.sort_by_cached_key(|l| (l.removed, -active(l), l.session_id.clone()));
    // A Core without `fit` does not say which are short.
    let (short, shown) = lanes
        .into_iter()
        .partition(|l| l.short || (l.removed && active(l) < 60));
    Rows { shown, short }
}

pub fn short_words(count: usize) -> String {
    match count {
        1 => "1 agent ran for under a minute.".into(),
        n => format!("{n} agents ran for under a minute."),
    }
}

/// What a part of a bar stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Worked,
    Waited,
    YourTurn,
    Failed,
    Limit,
    Review,
    Ended,
    Unrecorded,
}

/// The word of the legend; the neutral parts have none.
pub fn look_word(look: Look) -> Option<&'static str> {
    Some(match look {
        Look::Worked => "worked",
        Look::Waited => "waited for you",
        Look::YourTurn => "finished, idle",
        Look::Failed => "failed",
        Look::Limit => "at a limit",
        Look::Review => "in review",
        Look::Ended | Look::Unrecorded => return None,
    })
}

/// The kinds of the legend that are in the picture, in its order.
pub fn legend(in_picture: impl Iterator<Item = Look>) -> Vec<Look> {
    let there: Vec<Look> = in_picture.collect();
    [
        Look::Worked,
        Look::Waited,
        Look::YourTurn,
        Look::Failed,
        Look::Limit,
        Look::Review,
    ]
    .into_iter()
    .filter(|look| there.contains(look))
    .collect()
}

/// The time the bars are drawn over, with the long empty times that are folded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Axis {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// In order, inside the axis, apart from each other.
    pub breaks: Vec<(DateTime<Utc>, DateTime<Utc>)>,
}

/// The round local time before `at`, by Core's steps for an axis of this length.
fn round_before(at: DateTime<Utc>, long: Duration, zone: FixedOffset) -> DateTime<Utc> {
    let step = match long.num_hours() {
        0 => 5 * 60,
        1..=11 => 15 * 60,
        12..=71 => 3600,
        _ => 6 * 3600,
    };
    let shift = i64::from(zone.local_minus_utc());
    let round = (at.timestamp() + shift).div_euclid(step) * step - shift;
    DateTime::from_timestamp(round, 0).unwrap_or(at)
}

/// From a round time before the first activity of the rows to the end of the span, never before
/// what Core answered. Only Core says where there are breaks.
pub fn axis(timeline: &Timeline, rows: &[&Lane], zone: FixedOffset) -> Option<Axis> {
    let first = rows
        .iter()
        .flat_map(|l| l.pieces.iter())
        .filter(|p| p.kind != PieceKind::Ended)
        .map(|p| p.from)
        .min()?;
    let to = timeline.to;
    let from = round_before(first, to - first, zone)
        .max(timeline.from)
        .min(to - Duration::minutes(1));
    let mut breaks: Vec<_> = timeline
        .breaks
        .iter()
        .map(|b| (b.from.max(from), b.to.min(to)))
        .filter(|(a, b)| a < b)
        .collect();
    breaks.sort();
    Some(Axis { from, to, breaks })
}

const BREAK: f64 = 28.0;

/// An axis put on a width in pixels.
pub struct Scale<'a> {
    axis: &'a Axis,
    width: f64,
    /// The pixels of one break, and of one second outside them.
    fold: f64,
    rate: f64,
}

fn seconds(span: Duration) -> f64 {
    span.num_milliseconds() as f64 / 1000.0
}

impl<'a> Scale<'a> {
    pub fn new(axis: &'a Axis, width: f64) -> Scale<'a> {
        let count = axis.breaks.len() as f64;
        let fold = BREAK.min(width / (3.0 * count.max(1.0)));
        let folded: f64 = axis.breaks.iter().map(|(a, b)| seconds(*b - *a)).sum();
        let open = (seconds(axis.to - axis.from) - folded).max(1.0);
        Scale {
            axis,
            width,
            fold,
            rate: (width - fold * count).max(1.0) / open,
        }
    }

    pub fn width(&self) -> f64 {
        self.width
    }

    pub fn x(&self, at: DateTime<Utc>) -> f64 {
        let at = at.clamp(self.axis.from, self.axis.to);
        let (mut x, mut last) = (0.0, self.axis.from);
        for &(from, to) in &self.axis.breaks {
            if at <= from {
                break;
            }
            x += seconds(from - last) * self.rate;
            if at < to {
                return x + seconds(at - from) / seconds(to - from) * self.fold;
            }
            x += self.fold;
            last = to;
        }
        (x + seconds(at - last) * self.rate).min(self.width)
    }

    pub fn time_at(&self, x: f64) -> DateTime<Utc> {
        let x = x.clamp(0.0, self.width);
        let after = |from: DateTime<Utc>, seconds: f64| {
            from + Duration::milliseconds((seconds * 1000.0).round() as i64)
        };
        let (mut left, mut last) = (0.0, self.axis.from);
        for &(from, to) in &self.axis.breaks {
            let start = left + seconds(from - last) * self.rate;
            if x <= start {
                break;
            }
            if x < start + self.fold {
                return after(from, (x - start) / self.fold * seconds(to - from));
            }
            left = start + self.fold;
            last = to;
        }
        after(last, (x - left) / self.rate).min(self.axis.to)
    }

    /// Each break: its left and right pixel and its times.
    pub fn breaks(&self) -> Vec<(f64, f64, DateTime<Utc>, DateTime<Utc>)> {
        let breaks = self.axis.breaks.iter();
        breaks.map(|&(a, b)| (self.x(a), self.x(b), a, b)).collect()
    }
}

/// "19 h": the length of a break, in its largest unit.
pub fn break_label(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let minutes = (to - from).num_minutes().max(0);
    if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 48 * 60 {
        format!("{} h", (minutes + 30) / 60)
    } else {
        format!("{} days", (minutes + 720) / 1440)
    }
}

pub fn break_words(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    format!("Nothing happened for {}", break_label(from, to))
}

pub struct Tick {
    pub x: f64,
    pub words: String,
}

/// The room "now" takes at the right end, and a break's length takes around its band.
const AT_END: f64 = 44.0;
const AT_BREAK: f64 = 36.0;

/// The round local times of the axis, at least `apart` pixels from each other, and its right end.
pub fn ticks(scale: &Scale, zone: FixedOffset, ends_now: bool, apart: f64) -> Vec<Tick> {
    const STEPS: [i64; 14] = [
        1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720, 1440, 2880, 10_080,
    ];
    let axis = scale.axis;
    let step = STEPS
        .into_iter()
        .find(|m| (*m * 60) as f64 * scale.rate >= apart)
        .unwrap_or(10_080)
        * 60;
    let shift = i64::from(zone.local_minus_utc());
    let dated = axis.to - axis.from >= Duration::days(1);
    let day = |at: DateTime<Utc>| at.with_timezone(&zone).format("%-d %b").to_string();
    let words = |at: DateTime<Utc>, new_day: bool| {
        if step >= 86_400 || new_day {
            day(at)
        } else {
            stamp(at, zone, false)
        }
    };
    let breaks = scale.breaks();
    let mut ticks: Vec<Tick> = vec![];
    let mut said = None;
    let mut local = (axis.from.timestamp() + shift + step - 1).div_euclid(step) * step;
    while let Some(at) = DateTime::from_timestamp(local - shift, 0).filter(|at| *at <= axis.to) {
        local += step;
        let x = scale.x(at);
        let folded = axis.breaks.iter().any(|&(a, b)| a < at && at < b);
        let at_break = breaks
            .iter()
            .any(|(a, b, ..)| (x - (a + b) / 2.0).abs() < AT_BREAK);
        let close = ticks.last().is_some_and(|t| x - t.x < apart * 0.6);
        if folded || at_break || close || x > scale.width - AT_END {
            continue;
        }
        let date = day(at);
        let new_day = dated && said.as_ref() != Some(&date);
        said = Some(date);
        ticks.push(Tick {
            x,
            words: words(at, new_day),
        });
    }
    let end = match ends_now {
        true => "now".to_string(),
        false => words(axis.to, dated && said != Some(day(axis.to))),
    };
    ticks.push(Tick {
        x: scale.width,
        words: end,
    });
    ticks
}

/// One part of a bar, after the joining.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub look: Look,
    /// Of the longest wait in it.
    pub reason: Option<WaitingReason>,
    /// The step of the longest piece in it that names one.
    pub step: Option<String>,
}

/// A part narrower than this goes into its neighbour; two waits closer than that are one.
const NARROW: f64 = 7.0;
const WAITS_APART: f64 = 10.0;

fn longer(a: &Segment, b: &Segment) -> bool {
    a.to - a.from > b.to - b.from
}

/// `next` becomes a part of `into`, which keeps its look.
fn take(into: &mut Segment, next: Segment) {
    if next.reason.is_some() && (into.reason.is_none() || longer(&next, into)) {
        into.reason = next.reason;
    }
    if next.step.is_some() && (into.step.is_none() || longer(&next, into)) {
        into.step = next.step;
    }
    into.from = into.from.min(next.from);
    into.to = into.to.max(next.to);
}

/// Neighbours of one look are one part.
fn push(parts: &mut Vec<Segment>, next: Segment) {
    match parts.last_mut() {
        Some(last) if last.look == next.look => take(last, next),
        _ => parts.push(next),
    }
}

/// The agent's time from its first to its last moment, as it can be read on this scale.
pub fn bar(lane: &Lane, scale: &Scale) -> Vec<Segment> {
    let wide = |from, to| scale.x(to) - scale.x(from);
    let there = |p: &switchyard_proto::timeline::Piece| p.kind != PieceKind::Ended;
    let first = lane
        .pieces
        .iter()
        .position(there)
        .unwrap_or(lane.pieces.len());
    let end = lane
        .pieces
        .iter()
        .rposition(there)
        .map_or(first, |at| at + 1);
    let mut parts: Vec<Segment> = Vec::with_capacity(end - first);
    for piece in &lane.pieces[first..end] {
        if let Some(end) = parts.last().map(|p| p.to).filter(|end| *end < piece.from) {
            push(
                &mut parts,
                Segment {
                    from: end,
                    to: piece.from,
                    look: Look::Unrecorded,
                    reason: None,
                    step: None,
                },
            );
        }
        let look = match piece.kind {
            PieceKind::Worked | PieceKind::Mixed => Look::Worked,
            PieceKind::Waited => Look::Waited,
            PieceKind::YourTurn => Look::YourTurn,
            PieceKind::Failed => Look::Failed,
            PieceKind::Limit => Look::Limit,
            PieceKind::Review => Look::Review,
            PieceKind::Ended => Look::Ended,
        };
        push(
            &mut parts,
            Segment {
                from: piece.from,
                to: piece.to,
                look,
                reason: piece.reason,
                step: piece.step.clone(),
            },
        );
    }

    // Waits that stand close are one, with what was between them.
    let mut joined: Vec<Segment> = Vec::with_capacity(parts.len());
    let mut wait: Option<usize> = None;
    for part in parts {
        if part.look == Look::Waited {
            match wait.filter(|&at| wide(joined[at].to, part.from) < WAITS_APART) {
                Some(at) => {
                    for between in joined.split_off(at + 1) {
                        take(&mut joined[at], between);
                    }
                    take(&mut joined[at], part);
                    continue;
                }
                None => wait = Some(joined.len()),
            }
        }
        joined.push(part);
    }

    // Narrow parts that follow each other are looked at together: enough of them stay to be
    // seen, as the look that has the most of the time. Else they go into the longer neighbour,
    // never into a wait, which would then say more than was waited.
    let narrow = |p: &Segment| p.look != Look::Waited && wide(p.from, p.to) < NARROW;
    let open = |p: &&Segment| p.look != Look::Waited;
    let length = |p: &Segment| p.to - p.from;
    let mut bar: Vec<Segment> = Vec::with_capacity(joined.len());
    let mut rest = joined.into_iter().peekable();
    while let Some(part) = rest.next() {
        if !narrow(&part) {
            push(&mut bar, part);
            continue;
        }
        let mut run = vec![part];
        while let Some(more) = rest.next_if(narrow) {
            run.push(more);
        }
        let mut most: Vec<(Look, Duration)> = vec![];
        for p in &run {
            match most.iter_mut().find(|(look, _)| *look == p.look) {
                Some((_, time)) => *time += length(p),
                None => most.push((p.look, length(p))),
            }
        }
        let look = most.iter().max_by_key(|(_, time)| *time).map(|m| m.0);
        let mut run = run.into_iter();
        let Some(mut one) = run.next() else { continue };
        for p in run {
            take(&mut one, p);
        }
        one.look = look.unwrap_or(one.look);
        if wide(one.from, one.to) >= NARROW {
            push(&mut bar, one);
            continue;
        }
        let before = bar.last().filter(open).map(length);
        let after = rest.peek().filter(open).map(length);
        match (before, after) {
            (Some(a), b) if b.is_none_or(|b| a >= b) => {
                if let Some(last) = bar.last_mut() {
                    take(last, one);
                }
            }
            (_, Some(_)) => {
                if let Some(mut next) = rest.next() {
                    take(&mut next, one);
                    push(&mut bar, next);
                }
            }
            _ => bar.push(one),
        }
    }
    bar
}

/// The least a wait is drawn wide, so that it is seen.
const WAIT_DRAWN: f64 = 6.0;

/// The left and right pixel a part is drawn over.
pub fn drawn(part: &Segment, scale: &Scale) -> (f64, f64) {
    let (left, right) = (scale.x(part.from), scale.x(part.to));
    let least = if part.look == Look::Waited {
        WAIT_DRAWN
    } else {
        0.0
    };
    let right = right.max(left + least).min(scale.width().max(right));
    (left.min(right - least).max(0.0), right)
}

/// The part under a pixel; a wait is over what it covers.
pub fn segment_at(bar: &[Segment], scale: &Scale, x: f64) -> Option<usize> {
    let under = |part: &Segment| {
        let (left, right) = drawn(part, scale);
        left <= x && x < right
    };
    let waits = bar.iter().position(|p| p.look == Look::Waited && under(p));
    waits.or_else(|| bar.iter().position(under))
}

/// Most telling first.
fn rank(kind: LaneMarkKind) -> u8 {
    match kind {
        LaneMarkKind::ChecksFailed => 0,
        LaneMarkKind::Question => 1,
        LaneMarkKind::Merged => 2,
        LaneMarkKind::Tag => 3,
        _ => 4,
    }
}

const EVENTS: usize = 4;

/// What is said about one part of a bar: from, to, how long, what, the step and what happened.
pub fn segment_words(lane: &Lane, bar: &[Segment], at: usize, zone: FixedOffset) -> String {
    let Some(part) = bar.get(at) else {
        return String::new();
    };
    let what = match part.look {
        Look::Ended => "ended",
        Look::Unrecorded => "not recorded",
        look => look_word(look).unwrap_or_default(),
    };
    let what = match (part.look, part.reason) {
        (Look::Waited, Some(reason)) => format!("{what}: {}", reason_words(reason)),
        _ => what.to_string(),
    };
    let days =
        part.from.with_timezone(&zone).date_naive() != part.to.with_timezone(&zone).date_naive();
    let seconds = (part.to - part.from).num_seconds().max(0) as u64;
    let mut lines = vec![format!(
        "{} to {} ({}): {what}",
        stamp(part.from, zone, days),
        stamp(part.to, zone, days),
        duration(seconds)
    )];
    if let Some(step) = &part.step {
        lines.push(format!("step: {}", plain(step, 120)));
    }
    let last = at + 1 == bar.len();
    let mut events: Vec<&LaneMark> = lane
        .marks
        .iter()
        .filter(|m| m.kind != LaneMarkKind::Subagent)
        .filter(|m| m.at >= part.from && (m.at < part.to || (last && m.at == part.to)))
        .collect();
    events.sort_by_key(|m| (rank(m.kind), m.at));
    lines.extend(events.into_iter().take(EVENTS).map(mark_words));
    lines.join("\n")
}
