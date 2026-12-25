//! The timeline of all agents: its sentence and rows, its axis, how short pieces are joined into
//! a bar that can be read, and the words about them. It shows recorded times only, in the local
//! zone. No GTK.

use crate::plan::{each, plain, replace_unknown};
use chrono::{DateTime, Datelike, Duration, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::Deserialize;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use switchyard_proto::timeline::{Lane, LaneMarkKind, PieceKind, Timeline};
use switchyard_proto::{AgentKind, WaitingReason};

pub fn supported(capabilities: &[String]) -> bool {
    let wanted = switchyard_proto::CAPABILITY_TIMELINE;
    capabilities.iter().any(|c| c == wanted)
}

/// What a moment is called where the owner is.
pub trait Zone: Copy {
    fn local(self, at: DateTime<Utc>) -> NaiveDateTime;
    /// `None` for a time the clock skipped; the first of one that comes twice.
    fn instant(self, local: NaiveDateTime) -> Option<DateTime<Utc>>;
}

impl<T: TimeZone + Copy> Zone for T {
    fn local(self, at: DateTime<Utc>) -> NaiveDateTime {
        at.with_timezone(&self).naive_local()
    }

    fn instant(self, local: NaiveDateTime) -> Option<DateTime<Utc>> {
        let found = self.from_local_datetime(&local).earliest();
        found.map(|at| at.with_timezone(&Utc))
    }
}

/// A lane's piece or mark: the agent and its moment.
type Of = (String, DateTime<Utc>);

/// When, its kind's word and its text.
type NewerMark = (DateTime<Utc>, String, Option<String>);

/// What a later Core said and this app has no name for: its own words.
#[derive(Debug, Clone, Default)]
struct Newer {
    kinds: HashMap<Of, String>,
    reasons: HashMap<Of, String>,
    marks: HashMap<String, Vec<NewerMark>>,
}

/// The answer of `timeline.get`, as this app reads it.
#[derive(Debug, Clone)]
pub struct Answer {
    data: Timeline,
    /// The beginning that was asked for. A Core that fits may answer a later one.
    pub asked_from: Option<DateTime<Utc>>,
    newer: Newer,
}

impl Deref for Answer {
    type Target = Timeline;

    fn deref(&self) -> &Timeline {
        &self.data
    }
}

impl DerefMut for Answer {
    fn deref_mut(&mut self) -> &mut Timeline {
        &mut self.data
    }
}

fn moment(value: &Value) -> Option<DateTime<Utc>> {
    value.as_str()?.parse().ok()
}

/// The answer of `timeline.get`. A kind, reason or mark of a later Core keeps its word beside
/// what is read here.
pub fn read(mut value: Value) -> Result<Answer, String> {
    let mut newer = Newer::default();
    for lane in each(&mut value, "lanes") {
        if let Some(agent) = lane.get("agent") {
            if AgentKind::deserialize(agent).is_err() {
                lane["agent"] = Value::Null;
            }
        }
        let id = lane["session_id"].as_str().unwrap_or_default().to_string();
        for piece in each(lane, "pieces") {
            let of = || Some((id.clone(), moment(&piece["from"])?));
            let word = piece["kind"].as_str().map(str::to_string);
            if let (Some(word), Some(of)) = (word, of()) {
                if PieceKind::deserialize(&piece["kind"]).is_err() {
                    newer.kinds.insert(of, word);
                }
            }
            let reason = piece["reason"].as_str().map(str::to_string);
            if let (Some(word), Some(of)) = (reason, of()) {
                if WaitingReason::deserialize(&piece["reason"]).is_err() {
                    newer.reasons.insert(of, word);
                    piece["reason"] = Value::Null;
                }
            }
            replace_unknown::<PieceKind>(piece, "kind", "mixed");
        }
        if let Some(marks) = lane.get_mut("marks").and_then(Value::as_array_mut) {
            marks.retain(|mark| {
                let known = LaneMarkKind::deserialize(&mark["kind"]).is_ok();
                if let (false, Some(at), Some(word)) =
                    (known, moment(&mark["at"]), mark["kind"].as_str())
                {
                    let text = mark["text"].as_str().map(str::to_string);
                    let of = newer.marks.entry(id.clone()).or_default();
                    of.push((at, word.to_string(), text));
                }
                known
            });
        }
    }
    // Only its name and its length are shown; the whole answer is not lost for its reason.
    if let Some(reason) = value.pointer_mut("/waited/longest/reason") {
        if WaitingReason::deserialize(&*reason).is_err() {
            *reason = "question".into();
        }
    }
    let data = serde_json::from_value(value)
        .map_err(|e| format!("The timeline could not be read: {e}"))?;
    Ok(Answer {
        data,
        asked_from: None,
        newer,
    })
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

/// "48 min", "5 h 12 min", "76 h".
pub fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    if seconds == 0 {
        "0 min".into()
    } else if minutes == 0 {
        "under 1 min".into()
    } else if minutes < 60 {
        format!("{minutes} min")
    } else {
        match minutes % 60 {
            0 => format!("{} h", minutes / 60),
            rest => format!("{} h {rest} min", minutes / 60),
        }
    }
}

fn reason_words(reason: WaitingReason) -> &'static str {
    match reason {
        WaitingReason::Question => "a question",
        WaitingReason::Terminal => "it asked in its terminal",
        WaitingReason::Interrupted => "interrupted",
    }
}

/// "14:05", with the day when `dated`.
fn stamp(at: DateTime<Utc>, zone: impl Zone, dated: bool) -> String {
    let format = if dated { "%-d %b %H:%M" } else { "%H:%M" };
    zone.local(at).format(format).to_string()
}

fn mark_word(kind: LaneMarkKind) -> &'static str {
    match kind {
        LaneMarkKind::Subagent => "subagent",
        LaneMarkKind::Question => "asked",
        LaneMarkKind::PullOpened => "pull request opened",
        LaneMarkKind::ChecksFailed => "checks failed",
        LaneMarkKind::Merged => "merged",
        LaneMarkKind::Tag => "tag",
        LaneMarkKind::Circles => "went in circles",
        LaneMarkKind::Step => "step finished",
    }
}

/// "Agents waited for you 17 min".
pub fn sentence(timeline: &Timeline) -> String {
    match timeline.waited.seconds {
        0 => "No agent waited for you.".into(),
        seconds => format!("Agents waited for you {}", duration(seconds)),
    }
}

/// Whether the axis covers more than one day, so that a time alone says too little.
pub fn dated(axis: &Axis, zone: impl Zone) -> bool {
    zone.local(axis.from).date() != zone.local(axis.to).date()
}

/// "Longest: 8 min (NAME, 13:10)", under the sentence.
pub fn longest_words(timeline: &Timeline, dated: bool, zone: impl Zone) -> Option<String> {
    let longest = timeline.waited.longest.as_ref()?;
    if timeline.waited.seconds == 0 {
        return None;
    }
    let mut name = timeline
        .lanes
        .iter()
        .find(|l| l.session_id == longest.session_id)
        .map_or_else(|| "Not available".into(), lane_name);
    if let Some((cut, _)) = name.char_indices().nth(40) {
        name.truncate(cut);
        name.push('\u{2026}');
    }
    Some(format!(
        "Longest: {} ({name}, {})",
        duration(longest.seconds),
        stamp(longest.from, zone, dated)
    ))
}

/// The quiet line under the rows: where the record begins, when what was asked for begins before
/// it, Core's notes, and the agents Core left out.
pub fn note(answer: &Answer, zone: impl Zone) -> Option<String> {
    let mut said = vec![];
    let asked = answer.asked_from;
    if let Some(at) = answer
        .states_since
        .filter(|at| asked.is_some_and(|asked| asked < *at))
    {
        said.push(format!(
            "Nothing recorded before {}.",
            stamp(at, zone, true)
        ));
    }
    // What Core says about its own record: without it an old wait looks like rest.
    said.extend(answer.notes.iter().map(|note| plain(note, 500)));
    match answer.more_lanes.unwrap_or(0) {
        0 => {}
        1 => said.push("1 less busy agent is not shown.".into()),
        more => said.push(format!("{more} less busy agents are not shown.")),
    }
    Some(said.join(" ")).filter(|s| !s.is_empty())
}

pub fn lane_name(lane: &Lane) -> String {
    match lane.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => plain(name, 120),
        None => "Not available".into(),
    }
}

/// What a row says under the name. A short one that never waited says when it was.
pub fn row_words(lane: &Lane, short: bool, zone: impl Zone) -> String {
    let first = lane.pieces.iter().find(|p| p.kind != PieceKind::Ended);
    match (lane.waited_seconds, first) {
        (0, Some(first)) if short => stamp(first.from, zone, true),
        (0, _) => "did not wait".into(),
        (seconds, _) => format!("waited for you {}", duration(seconds)),
    }
}

/// A row for a screen reader: its name and its sums.
pub fn row_said(lane: &Lane) -> String {
    let waited = match lane.waited_seconds {
        0 => "did not wait".into(),
        seconds => format!("waited for you {}", duration(seconds)),
    };
    format!(
        "{}: {waited}, worked {}, finished and idle {}",
        lane_name(lane),
        duration(lane.worked_seconds),
        duration(lane.your_turn_seconds)
    )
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
    lanes.sort_by_cached_key(|l| (l.removed, Reverse(active(l))));
    // A Core without `fit` does not say which are short. What a fitting one does not call short
    // is not; and one that was there when the span began ran for longer than is seen of it.
    let (short, shown) = lanes.into_iter().partition(|l| {
        let seen_to_begin = l.pieces.first().is_some_and(|p| p.from > timeline.from);
        l.short || (!timeline.fit && seen_to_begin && l.removed && active(l) < 60)
    });
    Rows { shown, short }
}

/// Nothing of the lane is on an axis that begins at `from`: it has a time to say, and no bar.
pub fn off_axis(lane: &Lane, from: DateTime<Utc>) -> bool {
    lane.pieces
        .iter()
        .all(|p| p.kind == PieceKind::Ended || p.to <= from)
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
    /// A kind of a later Core.
    Unknown,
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
        Look::Unknown | Look::Unrecorded => return None,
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
fn round_before(at: DateTime<Utc>, long: Duration, zone: impl Zone) -> DateTime<Utc> {
    let step = match long.num_hours() {
        0 => 5 * 60,
        1..=11 => 15 * 60,
        12..=71 => 3600,
        _ => 6 * 3600,
    };
    let shift = (zone.local(at) - at.naive_utc()).num_seconds();
    let round = (at.timestamp() + shift).div_euclid(step) * step - shift;
    DateTime::from_timestamp(round, 0).unwrap_or(at)
}

/// From a round time before the first activity of the rows to the end of the span, never before
/// what Core answered. Only Core says where there are breaks.
pub fn axis(timeline: &Timeline, rows: &[&Lane], zone: impl Zone) -> Option<Axis> {
    let first = rows
        .iter()
        .flat_map(|l| l.pieces.iter())
        .filter(|p| p.kind != PieceKind::Ended && p.to > timeline.from)
        .map(|p| p.from)
        .min();
    if rows.is_empty() {
        return None;
    }
    // Rows with nothing on the axis do not move it.
    let first = first.unwrap_or(timeline.from);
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

/// "19 h", "3 d": the length of a break.
pub fn break_label(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let seconds = (to - from).num_seconds().max(0) as f64;
    let rounded = |unit: f64| (seconds / unit).round();
    if seconds < 3600.0 {
        format!("{} min", rounded(60.0))
    } else if seconds < 72.0 * 3600.0 {
        format!("{} h", rounded(3600.0))
    } else {
        format!("{} d", rounded(86_400.0))
    }
}

pub fn break_words(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    format!("Nothing happened for {}", break_label(from, to))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickKind {
    /// A round time, with a line through the rows.
    Time,
    /// The first moment of a stretch between breaks: written from there on.
    Start,
    Break,
    Now,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    /// Where the words are centred; of a `Start` where they begin.
    pub x: f64,
    pub words: String,
    pub kind: TickKind,
}

/// The pixels a letter of the axis is reckoned with, the room between two labels, and the least
/// room between two times.
const LETTER: f64 = 7.0;
const APART: f64 = 12.0;
const STEP_APART: f64 = 90.0;

fn wide(words: &str) -> f64 {
    LETTER * words.chars().count() as f64
}

/// The labels placed so far: their left and right edges.
#[derive(Default)]
struct Placed(Vec<(f64, f64)>);

impl Placed {
    fn free(&self, left: f64, width: f64, gap: f64) -> bool {
        self.0
            .iter()
            .all(|(a, b)| left + width + gap <= *a || left >= b + gap)
    }

    fn put(&mut self, left: f64, width: f64, gap: f64) -> bool {
        let free = self.free(left, width, gap);
        if free {
            self.0.push((left, left + width));
        }
        free
    }
}

/// The labels of the axis, none over another: the length of every break first, then "now", the
/// beginning of each stretch between breaks, and round local times.
pub fn ticks(scale: &Scale, zone: impl Zone, ends_now: bool) -> Vec<Tick> {
    const STEPS: [i64; 14] = [
        60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 21_600, 43_200, 86_400, 172_800, 604_800,
    ];
    let axis = scale.axis;
    let inside = |x: f64, width: f64| (x - width / 2.0).min(scale.width - width).max(0.0);
    let breaks = scale.breaks();
    let mut placed = Placed::default();
    let mut ticks = vec![];
    let tick = |x, words, kind| Tick { x, words, kind };

    let mut bands: Vec<(f64, String)> = vec![];
    for &(left, right, from, to) in &breaks {
        let words = break_label(from, to);
        let width = wide(&words);
        let mut at = inside((left + right) / 2.0, width);
        if let Some((_, end)) = placed.0.last() {
            at = at.max(end + 4.0);
        }
        placed.0.push((at, at + width));
        bands.push((at + width / 2.0, words));
    }
    if ends_now {
        let width = wide("now");
        let at = scale.width - width;
        // The last break's length makes room, if it can.
        if let Some(&(left, right)) = placed.0.last().filter(|(_, b)| b + APART > at) {
            let moved = at - APART - (right - left);
            let others = Placed(placed.0[..placed.0.len() - 1].to_vec());
            if moved >= 0.0 && others.free(moved, right - left, 4.0) {
                *placed.0.last_mut().expect("seen") = (moved, moved + right - left);
                bands.last_mut().expect("seen").0 = moved + (right - left) / 2.0;
            }
        }
        if placed.put(at, width, APART) {
            ticks.push(tick(scale.width, "now".into(), TickKind::Now));
        }
    }
    ticks.extend(bands.into_iter().map(|(x, w)| tick(x, w, TickKind::Break)));

    let several = dated(axis, zone);
    let date = |at| zone.local(at).date();
    // The days a label has said already.
    let mut named = HashSet::new();
    if !breaks.is_empty() {
        let ends = breaks.iter().map(|b| b.3);
        for (nth, start) in std::iter::once(axis.from).chain(ends).enumerate() {
            if axis.breaks.iter().any(|&(a, b)| a <= start && start < b) || start >= axis.to {
                continue;
            }
            let words = stamp(start, zone, several);
            let x = scale.x(start);
            let width = wide(&words);
            // A break's length may be wider than its band: the time moves just past it.
            let beside = nth.checked_sub(1).and_then(|at| placed.0.get(at));
            let beside = beside.map(|l| l.1 + 4.0).filter(|b| *b - x <= 2.0 * APART);
            let left = [Some(x + 4.0), beside]
                .into_iter()
                .flatten()
                .find(|left| left + width <= scale.width && placed.put(*left, width, 4.0));
            if let Some(left) = left {
                named.insert(date(start));
                ticks.push(tick(left - 4.0, words, TickKind::Start));
            }
        }
    }

    let folded: Duration = axis.breaks.iter().map(|(a, b)| *b - *a).sum();
    let days = axis.to - axis.from - folded > Duration::hours(72);
    let step = STEPS
        .into_iter()
        .find(|s| *s as f64 * scale.rate >= STEP_APART && (!days || *s >= 86_400))
        .unwrap_or(604_800);
    let day_word = |at| zone.local(at).format("%-d %b").to_string();
    let (first, last) = (date(axis.from), date(axis.to));
    let mut day = first;
    while day <= last {
        // Julian days, so that every client steps over the same ones.
        let julian = i64::from(day.num_days_from_ce()) + 1_721_425;
        let skipped = step > 86_400 && julian % (step / 86_400) != 0;
        let mut second = 0;
        while !skipped && second < 86_400 {
            let local = day.and_time(NaiveTime::MIN) + Duration::seconds(second);
            second += step;
            let Some(at) = zone.instant(local) else {
                continue;
            };
            let x = scale.x(at);
            if at < axis.from || at > axis.to || breaks.iter().any(|(a, b, ..)| *a < x && x < *b) {
                continue;
            }
            let mut put = |words: String| {
                let width = wide(&words);
                let free = placed.put(inside(x, width), width, APART);
                if free {
                    ticks.push(tick(x, words, TickKind::Time));
                }
                free
            };
            if step >= 86_400 {
                put(day_word(at));
            } else if several && !named.contains(&day) && put(stamp(at, zone, true)) {
                named.insert(day);
            } else if !several || named.contains(&day) || day == first {
                put(stamp(at, zone, false));
            }
        }
        let Some(next) = day.succ_opt() else { break };
        day = next;
    }
    ticks.sort_by(|a, b| a.x.total_cmp(&b.x));
    ticks
}

/// One part of a bar, after the joining.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub look: Look,
    /// Of the longest wait in it, in words.
    pub reason: Option<String>,
    /// The step of the longest piece in it that names one.
    pub step: Option<String>,
    /// A later Core's word for its kind.
    pub word: Option<String>,
    /// How many waits were joined into this one, and how long they were in all.
    pub waits: u32,
    pub waited: Duration,
    /// Where it begins and ends on the scale of the bar: worked out once, for the joining.
    on: (f64, f64),
}

impl Segment {
    fn new(from: DateTime<Utc>, to: DateTime<Utc>, look: Look) -> Segment {
        let wait = look == Look::Waited;
        Segment {
            from,
            to,
            look,
            reason: None,
            step: None,
            word: None,
            waits: u32::from(wait),
            waited: if wait { to - from } else { Duration::zero() },
            on: (0.0, 0.0),
        }
    }
}

/// A part narrower than this goes into its neighbour; two waits closer than that are one.
const NARROW: f64 = 7.0;
const WAITS_APART: f64 = 10.0;

fn longer(a: &Segment, b: &Segment) -> bool {
    a.to - a.from > b.to - b.from
}

/// `next` becomes a part of `into`, which keeps its look.
fn take(into: &mut Segment, next: Segment) {
    if next.look == Look::Waited {
        into.waits += next.waits;
        into.waited += next.waited;
    }
    let longest = longer(&next, into);
    if next.reason.is_some() && (into.reason.is_none() || longest) {
        into.reason = next.reason;
    }
    if next.step.is_some() && (into.step.is_none() || longest) {
        into.step = next.step;
    }
    into.from = into.from.min(next.from);
    into.to = into.to.max(next.to);
    into.on = (into.on.0.min(next.on.0), into.on.1.max(next.on.1));
}

/// Neighbours of one look are one part.
fn push(parts: &mut Vec<Segment>, next: Segment) {
    match parts.last_mut() {
        Some(last) if last.look == next.look && last.word == next.word => {
            take(last, next);
            // Back to back they are one wait that was never left.
            if last.look == Look::Waited {
                last.waits -= 1;
            }
        }
        _ => parts.push(next),
    }
}

/// The agent's time from its first to its last moment, as it can be read on this scale.
pub fn bar(answer: &Answer, lane: &Lane, scale: &Scale) -> Vec<Segment> {
    let wide = |p: &Segment| p.on.1 - p.on.0;
    let mut parts: Vec<Segment> = Vec::with_capacity(lane.pieces.len());
    // An agent that ended does nothing; what lies before the axis has no place on it.
    let there = |p: &&switchyard_proto::timeline::Piece| {
        p.kind != PieceKind::Ended && p.to > scale.axis.from
    };
    // A Core that fits has made the parts: they are only mapped, and the holes added.
    let add = |parts: &mut Vec<Segment>, mut part: Segment| match answer.fit {
        true => parts.push(part),
        false => {
            part.on = (scale.x(part.from), scale.x(part.to));
            push(parts, part);
        }
    };
    for piece in lane.pieces.iter().filter(there) {
        if let Some(end) = parts.last().map(|p| p.to).filter(|end| *end < piece.from) {
            add(&mut parts, Segment::new(end, piece.from, Look::Unrecorded));
        }
        let of = || (lane.session_id.clone(), piece.from);
        let word = match piece.kind {
            PieceKind::Mixed if !answer.newer.kinds.is_empty() => answer.newer.kinds.get(&of()),
            _ => None,
        };
        let look = match piece.kind {
            _ if word.is_some() => Look::Unknown,
            PieceKind::Worked | PieceKind::Mixed => Look::Worked,
            PieceKind::Waited => Look::Waited,
            PieceKind::YourTurn => Look::YourTurn,
            PieceKind::Failed => Look::Failed,
            PieceKind::Limit => Look::Limit,
            PieceKind::Review => Look::Review,
            PieceKind::Ended => Look::Unrecorded,
        };
        let mut part = Segment::new(piece.from, piece.to, look);
        part.word = word.cloned();
        part.step = piece.step.clone();
        if look == Look::Waited {
            part.waits = piece.waits.unwrap_or(1);
            if let Some(seconds) = piece.waited_seconds {
                part.waited = Duration::seconds(seconds as i64);
            }
        }
        part.reason = match piece.reason {
            Some(reason) => Some(reason_words(reason).into()),
            None if answer.newer.reasons.is_empty() => None,
            None => answer.newer.reasons.get(&of()).map(|w| plain(w, 60)),
        };
        add(&mut parts, part);
    }
    if answer.fit {
        return parts;
    }

    // Waits that stand close are one, as long as that one takes in no more other time than was
    // waited in it, or is no wider than every wait is drawn.
    let mut joined: Vec<Segment> = Vec::with_capacity(parts.len());
    // The place of the last wait, and the pixels really waited in it.
    let mut wait: Option<(usize, f64)> = None;
    for part in parts {
        // What went wrong, or was not seen, stays between the waits.
        if matches!(part.look, Look::Failed | Look::Unrecorded) {
            wait = None;
        }
        if part.look == Look::Waited {
            let (left, right) = part.on;
            let own = right - left;
            let fits = wait.filter(|&(at, waited)| {
                if left - joined[at].on.1 >= WAITS_APART {
                    return false;
                }
                let waited = waited + own;
                let all = right - joined[at].on.0;
                all - waited <= waited || all <= WAIT_DRAWN
            });
            if let Some((at, waited)) = fits {
                // One at a time: a bar has thousands of waits, and none of them may allocate.
                while joined.len() > at + 1 {
                    let between = joined.remove(at + 1);
                    take(&mut joined[at], between);
                }
                take(&mut joined[at], part);
                wait = Some((at, waited + own));
                continue;
            }
            wait = Some((joined.len(), own));
        }
        joined.push(part);
    }

    // Narrow parts that follow each other are looked at together: enough of them stay to be
    // seen, as the look that has the most of the time. Else they go into the longer neighbour,
    // never into a wait, which would then say more than was waited.
    let narrow = |p: &Segment| p.look != Look::Waited && wide(p) < NARROW;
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
        if wide(&one) >= NARROW {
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
/// The least a bar is wide.
const LEAST_BAR: f64 = 8.0;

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
    let under = |at: usize| {
        let (left, right) = extent(bar, at, scale);
        left <= x && x < right
    };
    let waits = (0..bar.len()).find(|&i| bar[i].look == Look::Waited && under(i));
    waits.or_else(|| (0..bar.len()).find(|&i| under(i)))
}

/// The left and right pixel a part of a bar is painted over, hit and outlined: inside the width,
/// and the first and last part fill a bar that is drawn wider than its time.
pub fn extent(bar: &[Segment], at: usize, scale: &Scale) -> (f64, f64) {
    let (Some(first), Some(last)) = (bar.first(), bar.last()) else {
        return (0.0, 0.0);
    };
    let start = scale.x(first.from);
    let right = drawn(last, scale)
        .1
        .max(start + LEAST_BAR)
        .min(scale.width());
    let left = start.min(right - LEAST_BAR).max(0.0);
    let (mut a, mut b) = drawn(&bar[at], scale);
    if at == 0 {
        a = left;
    }
    if at + 1 == bar.len() {
        b = right;
    }
    (a.clamp(left, right), b.clamp(left, right))
}

/// The moment a chosen part is kept by: the parts change with the width and the reading.
pub fn middle(part: &Segment) -> DateTime<Utc> {
    part.from + (part.to - part.from) / 2
}

pub fn picked(bar: &[Segment], moment: DateTime<Utc>) -> Option<usize> {
    bar.iter().position(|p| p.from <= moment && moment < p.to)
}

const EVENTS: usize = 4;

/// What the pointer at `x` is told about a row: a break over its whole band, else the piece. The
/// bar of a short agent has moved no break, so its own piece comes first.
pub fn said_at(
    answer: &Answer,
    lane: &Lane,
    bar: &[Segment],
    scale: &Scale,
    x: f64,
    short: bool,
    zone: impl Zone,
) -> Option<String> {
    let band = scale
        .breaks()
        .into_iter()
        .find(|(left, right, ..)| (*left..*right).contains(&x))
        .map(|(.., from, to)| break_words(from, to));
    let dated = dated(scale.axis, zone);
    let piece = || {
        let at = segment_at(bar, scale, x)?;
        words_near(answer, lane, bar.get(at)?, scale.time_at(x), dated, zone)
    };
    match short {
        true => piece().or(band),
        false => band.or_else(piece),
    }
}

/// What is said about one part of a bar: from, to, how long, what, the step and what happened.
/// A hole is said only where Core says it did not record.
pub fn segment_words(
    answer: &Answer,
    lane: &Lane,
    bar: &[Segment],
    at: usize,
    dated: bool,
    zone: impl Zone,
) -> Option<String> {
    let part = bar.get(at)?;
    words_near(answer, lane, part, middle(part), dated, zone)
}

/// `near` is the moment that is looked at: of the holes of one part it names the nearest.
fn words_near(
    answer: &Answer,
    lane: &Lane,
    part: &Segment,
    near: DateTime<Utc>,
    dated: bool,
    zone: impl Zone,
) -> Option<String> {
    let range = |from, to| format!("{} to {}", stamp(from, zone, dated), stamp(to, zone, dated));
    let long =
        |from: DateTime<Utc>, to: DateTime<Utc>| duration((to - from).num_seconds().max(0) as u64);
    let what = match part.look {
        Look::Unrecorded => {
            // An ended agent does nothing there: nothing is said of it.
            let ended = |p: &switchyard_proto::timeline::Piece| {
                p.kind == PieceKind::Ended && p.from <= near && near < p.to
            };
            if lane.pieces.iter().any(ended) {
                return None;
            }
            let gap = answer
                .gaps
                .iter()
                .filter(|g| g.from < part.to && part.from < g.to)
                .min_by_key(|g| (g.from - near).max(near - g.to).max(Duration::zero()))?;
            let said = range(gap.from, gap.to);
            return Some(format!("{said} ({}): not recorded", long(gap.from, gap.to)));
        }
        Look::Unknown => plain(part.word.as_deref().unwrap_or_default(), 60),
        look => look_word(look).unwrap_or_default().into(),
    };
    let what = match &part.reason {
        Some(reason) if part.look == Look::Waited => format!("{what}: {reason}"),
        _ => what,
    };
    // Several waits are one line: they have no one step and no one event.
    if part.waits > 1 {
        return Some(format!(
            "{}: {} waits, {} in all",
            range(part.from, part.to),
            part.waits,
            duration(part.waited.num_seconds().max(0) as u64)
        ));
    }
    let mut lines = vec![format!(
        "{} ({}): {what}",
        range(part.from, part.to),
        long(part.from, part.to)
    )];
    if let Some(step) = &part.step {
        lines.push(format!("Step: {}", plain(step, 120)));
    }
    let known = lane
        .marks
        .iter()
        .filter(|m| m.kind != LaneMarkKind::Subagent)
        .map(|m| (m.at, mark_word(m.kind).to_string(), m.text.as_ref()));
    let newer = answer
        .newer
        .marks
        .get(&lane.session_id)
        .into_iter()
        .flatten();
    let mut events: Vec<_> = known
        .chain(newer.map(|(at, word, text)| (*at, plain(word, 60), text.as_ref())))
        .filter(|e| e.0 >= part.from && e.0 < part.to)
        .collect();
    events.sort_by_key(|e| e.0);
    for (at, word, text) in events.into_iter().take(EVENTS) {
        let said = format!("{} {word}", stamp(at, zone, dated));
        lines.push(match text.filter(|t| !t.is_empty()) {
            Some(text) => format!("{said}: {}", plain(text, 120)),
            None => said,
        });
    }
    Some(lines.join("\n"))
}
