//! The timeline of all agents (`timeline.get`): the pieces and sums of the recorded states, with
//! what `timeline.jsonl`, the plan log and the pull requests tell beside them. Nothing is guessed:
//! what has no recorded end gets none.

use super::*;
use chrono::{DateTime, Duration, DurationRound, Utc};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use switchyard_proto::{
    AtOnce, Lane, LaneMark, LaneMarkKind, LongestWait, Piece, PieceKind, PlanChange, PlanState,
    SessionState, TimeSpan, Timeline, TimelineGet, Waited, WaitingReason, LOCAL_HOST,
};
use switchyard_store::{Recorded, RecordedLane, StateSpan};

const LONGEST_SPAN: Duration = Duration::days(31);
const LANES: usize = 200;
const PIECES: usize = 2000;
const MARKS: usize = 500;
/// What keeps an answer near 1 MB.
const PIECES_IN_ALL: usize = 6000;
const MARKS_IN_ALL: usize = 2500;
const AT_ONCE: usize = 1000;
const TEXT: usize = 120;
/// In a fitted answer an empty time longer than this percentage of the axis is folded.
const FOLDED_PERCENT: i32 = 15;
/// What is narrower goes into what is beside it: it cannot be read by itself.
const PIECE_PIXELS: i32 = 7;
/// Waits closer to each other may be one.
const WAIT_PIXELS: i32 = 10;
/// The least width at which the apps draw a wait.
const LEAST_WAIT_PIXELS: i32 = 6;
/// A removed agent that was there for less has no line of its own in the apps.
const SHORT_SECONDS: i64 = 60;
/// The state of a question is written a moment after the state of its agent.
const MOMENT: Duration = Duration::seconds(5);

type Interval = (DateTime<Utc>, Option<DateTime<Utc>>);

/// A line of `timeline.jsonl`.
#[derive(Deserialize)]
struct Line {
    at: DateTime<Utc>,
    session_id: String,
    kind: String,
    #[serde(default)]
    end: bool,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    wait: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    first: Option<String>,
    #[serde(default)]
    opened_at: Option<DateTime<Utc>>,
}

/// What began, and ended if that was recorded.
struct Span {
    from: DateTime<Utc>,
    to: Option<DateTime<Utc>>,
    text: Option<String>,
    /// Of a question: what is waited for.
    wait: Option<String>,
}

/// A state of a pull request.
struct PullLine {
    at: DateTime<Utc>,
    state: String,
    /// Which one; a line of an earlier version does not say.
    of: Option<(String, u64)>,
    /// Core saw it being opened, then or as GitHub dates it.
    opened: Option<DateTime<Utc>>,
}

/// An open question: from, to, and what it waits for.
type Ask = (DateTime<Utc>, DateTime<Utc>, WaitingReason);
#[derive(Default)]
struct Details {
    subagents: Vec<Span>,
    questions: Vec<Span>,
    circles: Vec<Span>,
    limits: Vec<Span>,
    /// The states of its pull requests, as they came.
    pull: Vec<PullLine>,
    /// The tags and releases that Core saw holding its work.
    seen: Vec<(DateTime<Utc>, String)>,
    /// The steps of its plan that were in progress.
    steps: Vec<(Interval, String)>,
    /// When a step was, or may have been, in progress and nothing says since when.
    unnamed: Vec<Interval>,
    marks: Vec<LaneMark>,
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(TEXT)
        .collect()
}

fn mark(
    kind: LaneMarkKind,
    at: DateTime<Utc>,
    end: Option<DateTime<Utc>>,
    text: Option<&str>,
) -> LaneMark {
    let text = text.map(plain).filter(|t| !t.is_empty());
    LaneMark {
        at,
        end,
        kind,
        text,
        count: None,
    }
}

/// Pairs the beginnings and the ends of `timeline.jsonl`. A gap between the two says that Core
/// did not see the end, so it is not the one that was written later.
fn read_lines(
    text: &str,
    gaps: &[(DateTime<Utc>, DateTime<Utc>)],
    details: &mut HashMap<String, Details>,
) -> Option<DateTime<Utc>> {
    let mut first: Option<DateTime<Utc>> = None;
    let mut open: HashMap<(String, String, String), VecDeque<usize>> = HashMap::new();
    // A broken or cut off line is left out.
    for line in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Line>(l).ok())
    {
        first = Some(first.map_or(line.at, |f| f.min(line.at)));
        let of = details.entry(line.session_id.clone()).or_default();
        match line.kind.as_str() {
            "pull_request" => {
                let opened = line.first.as_deref() == Some("opened");
                of.pull.push(PullLine {
                    at: line.at,
                    state: line.text.unwrap_or_default(),
                    of: line.repo.zip(line.number),
                    opened: opened.then(|| line.opened_at.unwrap_or(line.at)),
                });
                continue;
            }
            "tag" | "release" => {
                of.seen.extend(line.text.map(|name| (line.at, name)));
                continue;
            }
            _ => {}
        }
        let spans = match line.kind.as_str() {
            "subagent" => &mut of.subagents,
            "question" => &mut of.questions,
            "circles" => &mut of.circles,
            "limit" => &mut of.limits,
            _ => continue,
        };
        let name = match line.kind.as_str() {
            "subagent" => line.text.clone().unwrap_or_default(),
            _ => String::new(),
        };
        let question = line.kind == "question";
        let waiting = open.entry((line.session_id, line.kind, name)).or_default();
        if !line.end {
            waiting.push_back(spans.len());
            spans.push(Span {
                from: line.at,
                to: None,
                text: line.text,
                wait: line.wait,
            });
        } else if let Some(began) = waiting.pop_front() {
            let span = &mut spans[began];
            // The answer of a question was seen, also after Core was stopped.
            let unseen = !question && gaps.iter().any(|g| g.0 < line.at && g.1 > span.from);
            span.to = (!unseen).then_some(line.at);
        }
    }
    first
}

/// One mark for each tag: what the plan dates, else when Core saw it.
fn tags(marks: &mut Vec<LaneMark>, seen: &[(DateTime<Utc>, String)]) {
    let mut had = HashSet::new();
    marks.retain(|m| m.kind != LaneMarkKind::Tag || had.insert(m.text.clone()));
    let mut seen: Vec<_> = seen.iter().collect();
    seen.sort();
    for (at, name) in seen {
        let text = Some(plain(name));
        let said = Some(format!("{} seen", plain(name)));
        if !had.contains(&text) && had.insert(said.clone()) {
            marks.push(mark(LaneMarkKind::Tag, *at, None, said.as_deref()));
        }
    }
}

/// The step that Core gives an agent without a plan, for all of its work: it says nothing.
fn whole_work(step: &str) -> bool {
    step == "work" || step.ends_with(":work")
}

/// The steps of the plan log: those that finished are marks, and those that ran are intervals.
fn read_plan(
    log: &[PlanChange],
    running: &HashSet<(String, String)>,
    now: DateTime<Utc>,
    details: &mut HashMap<String, Details>,
) {
    let mut began: BTreeMap<(&str, &str), (DateTime<Utc>, &PlanChange)> = BTreeMap::new();
    // When the log last spoke of each agent.
    let mut spoke: HashMap<&str, DateTime<Utc>> = HashMap::new();
    for change in log {
        let Some(session) = session_of(change) else {
            continue;
        };
        let of = details.entry(session.to_string()).or_default();
        let key = (session, change.step.as_str());
        let before = spoke.insert(session, change.at);
        let step = change.step.as_str();
        // What Core sees by itself is marked from the timeline file.
        let seen = ["pull:", "checks:", "merge:", "release:", "w:", "tag:"]
            .iter()
            .any(|p| step.starts_with(p))
            || ["pull", "checks", "merge", "release", "work", "tag"].contains(&step);
        if let Some((from, running)) = began.remove(&key) {
            if !whole_work(step) {
                let title = plain(&running.title);
                of.steps.push(((from, Some(change.at)), title));
            }
        } else if change.from == Some(PlanState::Running) {
            of.unnamed.push((DateTime::<Utc>::MIN_UTC, Some(change.at)));
        } else if !seen
            && change.to == PlanState::Done
            && matches!(change.from, None | Some(PlanState::Todo))
        {
            // Done, and never said to be in progress: not the time of another.
            let since = before.unwrap_or(DateTime::<Utc>::MIN_UTC);
            of.unnamed.push((since, Some(change.at)));
        }
        if change.to == PlanState::Running {
            began.insert(key, (change.at, change));
        }
        if change.to == PlanState::Done {
            if let Some(tag) = step.strip_prefix("tag:") {
                of.marks
                    .push(mark(LaneMarkKind::Tag, change.at, None, Some(tag)));
            } else if step == "tag" {
                let tag = change.title.strip_prefix("Tag ").unwrap_or(&change.title);
                of.marks
                    .push(mark(LaneMarkKind::Tag, change.at, None, Some(tag)));
            } else if !seen {
                of.marks.push(mark(
                    LaneMarkKind::Step,
                    change.at,
                    None,
                    Some(&change.title),
                ));
            }
        }
    }
    for ((session, step), (from, change)) in began {
        if !whole_work(step) && running.contains(&(session.to_string(), step.to_string())) {
            let of = details.entry(session.to_string()).or_default();
            of.steps.push(((from, Some(now)), plain(&change.title)));
        }
    }
    // What runs and was never said to begin.
    for (session, step) in running {
        let said = log
            .iter()
            .any(|c| c.step == *step && session_of(c) == Some(session));
        if !said {
            let of = details.entry(session.clone()).or_default();
            of.unnamed.push((DateTime::<Utc>::MIN_UTC, Some(now)));
        }
    }
}

/// The agent whose step this is.
fn session_of(change: &PlanChange) -> Option<&str> {
    let goal = change.goal.as_str();
    match (goal.strip_prefix("s:"), goal.strip_prefix("a:")) {
        (Some(rest), _) => rest.split_once(':').map(|(session, _)| session),
        (_, Some(session)) => Some(session),
        // A step of an agent in the owner's goal.
        _ => change.step.split_once(':').map(|(session, _)| session),
    }
}

/// Ends what is still going on, where the agent as it is now says so.
fn close(details: &mut Details, session: &Session, now: DateTime<Utc>) {
    let asks = session.question.is_some()
        || (session.state == SessionState::WaitingOnMe
            && matches!(
                session.waiting_reason,
                Some(WaitingReason::Terminal | WaitingReason::Interrupted)
            ));
    for (spans, going_on) in [
        (&mut details.questions, asks),
        (&mut details.limits, session.limit_stop.is_some()),
        (&mut details.circles, session.circles.is_some()),
    ] {
        if let Some(last) = spans.last_mut().filter(|s| s.to.is_none() && going_on) {
            last.to = Some(now);
        }
    }
}

/// When a pull request was open, and the marks of what became of each.
fn pull_requests(details: &mut Details, until: DateTime<Utc>) -> Vec<Interval> {
    let mut open: BTreeMap<Option<(String, u64)>, DateTime<Utc>> = BTreeMap::new();
    let mut intervals = Vec::new();
    for line in &details.pull {
        // A line without a name is of the one that is named next.
        if line.of.is_some() {
            if let Some(from) = open.remove(&None) {
                open.entry(line.of.clone()).or_insert(from);
            }
        }
        let number = line.of.as_ref().map(|of| of.1);
        let marked = |kind, at, what: &str| {
            let text = number.map(|n| format!("#{n} {what}"));
            mark(kind, at, None, text.as_deref())
        };
        if let Some(at) = line.opened {
            let opened = marked(LaneMarkKind::PullOpened, at, "opened");
            details.marks.push(opened);
        }
        match line.state.as_str() {
            "merged" | "closed" => {
                if let Some(from) = open.remove(&line.of) {
                    intervals.push((from, Some(line.at)));
                }
                if line.state == "merged" {
                    let merged = marked(LaneMarkKind::Merged, line.at, "merged");
                    details.marks.push(merged);
                }
            }
            state => {
                open.entry(line.of.clone()).or_insert(line.at);
                if state == "checks failed" {
                    let failed = marked(LaneMarkKind::ChecksFailed, line.at, "checks failed");
                    details.marks.push(failed);
                }
            }
        }
    }
    intervals.extend(open.into_values().map(|from| (from, Some(until))));
    intervals
}

/// When something was asked of the owner. A line written a moment after the state it belongs
/// to counts from that state.
fn asks(questions: &[Span], spans: &[StateSpan]) -> Vec<Ask> {
    let snapped = |at: DateTime<Utc>| {
        let after = spans.partition_point(|s| s.from <= at);
        let began = after.checked_sub(1).map(|i| spans[i].from);
        began.filter(|began| at - *began <= MOMENT).unwrap_or(at)
    };
    let mut asks: Vec<Ask> = questions
        .iter()
        .filter_map(|q| {
            let from = snapped(q.from);
            // Without an end it lasts no longer than the state it began in.
            let to = match q.to {
                Some(to) => snapped(to),
                None => spans.iter().find(|s| s.from <= from && from < s.to)?.to,
            };
            let reason = match q.wait.as_deref() {
                Some("terminal") => WaitingReason::Terminal,
                Some("interrupted") => WaitingReason::Interrupted,
                Some(_) => WaitingReason::Question,
                None if q.text.is_some() => WaitingReason::Question,
                None => WaitingReason::Terminal,
            };
            Some((from, to, reason))
        })
        .collect();
    asks.sort_by_key(|a| a.0);
    asks
}

fn asked(asks: &[Ask], at: DateTime<Utc>) -> Option<WaitingReason> {
    let after = asks.partition_point(|a| a.0 <= at);
    let last = asks[..after].iter().rev().take(2);
    last.filter(|a| at < a.1).map(|a| a.2).next()
}

fn covers(intervals: &[Interval], at: DateTime<Utc>) -> bool {
    intervals
        .iter()
        .any(|(from, to)| *from <= at && to.is_none_or(|to| at < to))
}

/// The recorded spans cut and coloured.
fn pieces(recorded: &RecordedLane, details: &mut Details, until: DateTime<Utc>) -> Vec<Piece> {
    let open = pull_requests(details, until);
    let asks = asks(&details.questions, &recorded.spans);
    // A limit whose end is not known lasts no longer than the state it began in.
    let limits: Vec<Interval> = details
        .limits
        .iter()
        .map(|l| {
            let state_ends = recorded
                .spans
                .iter()
                .find(|s| s.from <= l.from && l.from < s.to)
                .map(|s| s.to);
            (l.from, l.to.or(state_ends).or(Some(l.from)))
        })
        .collect();
    let mut cuts: Vec<DateTime<Utc>> = open
        .iter()
        .chain(&limits)
        .flat_map(|(from, to)| [Some(*from), *to])
        .flatten()
        .chain(asks.iter().flat_map(|a| [a.0, a.1]))
        .collect();
    cuts.sort();
    cuts.dedup();

    let mut pieces: Vec<Piece> = Vec::new();
    for &StateSpan { from, to, state } in &recorded.spans {
        let first = cuts.partition_point(|c| *c <= from);
        let mut from = from;
        let inside = cuts[first..].iter().copied().take_while(|c| *c < to);
        for end in inside.chain([to]) {
            let reason = asked(&asks, from).filter(|_| state != SessionState::Failed);
            let limited = || covers(&limits, from);
            let kind = match state {
                _ if reason.is_some() => PieceKind::Waited,
                SessionState::Failed => PieceKind::Failed,
                SessionState::Preparing | SessionState::Running => match limited() {
                    true => PieceKind::Limit,
                    false => PieceKind::Worked,
                },
                _ if covers(&open, from) => PieceKind::Review,
                SessionState::WaitingOnMe => match limited() {
                    true => PieceKind::Limit,
                    false => PieceKind::YourTurn,
                },
                SessionState::Review | SessionState::Done => PieceKind::Ended,
            };
            let doing = matches!(
                kind,
                PieceKind::Worked | PieceKind::Waited | PieceKind::YourTurn
            );
            pieces.push(Piece {
                from,
                to: end,
                kind,
                reason,
                step: doing.then(|| step(details, from, end)).flatten(),
                waits: None,
                waited_seconds: None,
            });
            from = end;
        }
    }
    same_merged(pieces)
}

/// Neighbours that say the same are one, but not a joined wait: it took in all that it may.
fn same_merged(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut merged: Vec<Piece> = Vec::new();
    for piece in pieces {
        match merged.last_mut() {
            Some(last)
                if last.to == piece.from
                    && last.waits.or(piece.waits).is_none()
                    && (last.kind, last.reason, &last.step)
                        == (piece.kind, piece.reason, &piece.step) =>
            {
                last.to = piece.to;
            }
            _ => merged.push(piece),
        }
    }
    merged
}

/// The step that was in progress longest in the piece; none where what is not known was there
/// as long.
fn step(details: &Details, from: DateTime<Utc>, to: DateTime<Utc>) -> Option<String> {
    let within = |(a, b): &Interval| {
        let shared = ((*a).max(from), b.unwrap_or(to).min(to));
        (shared.0 < shared.1).then_some(shared)
    };
    let mut titles: BTreeMap<&str, Duration> = BTreeMap::new();
    let mut known = Vec::new();
    for (interval, title) in &details.steps {
        if let Some((a, b)) = within(interval) {
            *titles.entry(title).or_insert_with(Duration::zero) += b - a;
            known.push((a, b));
        }
    }
    let (title, longest) = titles.into_iter().max_by_key(|(_, time)| *time)?;
    let named = covered(known.clone());
    known.extend(details.unnamed.iter().filter_map(within));
    (longest > covered(known) - named).then(|| title.to_string())
}

/// The time that the intervals cover, each moment once.
fn covered(mut intervals: Vec<(DateTime<Utc>, DateTime<Utc>)>) -> Duration {
    intervals.sort();
    let mut covered = Duration::zero();
    let mut end = None;
    for (from, to) in intervals {
        let from = end.map_or(from, |end: DateTime<Utc>| from.max(end));
        covered += (to - from).max(Duration::zero());
        end = Some(end.map_or(to, |end| to.max(end)));
    }
    covered
}

/// A wait and a failure are never drawn as something else.
fn stays(kind: PieceKind) -> bool {
    matches!(kind, PieceKind::Waited | PieceKind::Failed)
}

/// Makes pieces shorter than `resolution` part of what is beside them: several `mixed`, one
/// alone the longer neighbour. A wait or a failure takes nothing in: what has no other
/// neighbour stays as it is.
fn joined(pieces: &[Piece], resolution: Duration) -> Vec<Piece> {
    let short = |p: &Piece| p.to - p.from < resolution && !stays(p.kind);
    let mut runs: Vec<Piece> = Vec::new();
    // Whether the last of `runs` is made of short ones.
    let mut running = false;
    for piece in pieces {
        match runs.last_mut() {
            Some(last) if running && short(piece) && last.to == piece.from => {
                last.to = piece.to;
                last.kind = PieceKind::Mixed;
                last.step = None;
            }
            _ => {
                running = short(piece);
                runs.push(piece.clone());
            }
        }
    }
    let length = |p: &Piece| p.to - p.from;
    let mut out: Vec<Piece> = Vec::new();
    let mut rest = runs.into_iter().peekable();
    while let Some(piece) = rest.next() {
        if !short(&piece) {
            out.push(piece);
            continue;
        }
        let before = out.last().filter(|p| p.to == piece.from && !stays(p.kind));
        let after = rest.peek().filter(|p| p.from == piece.to && !stays(p.kind));
        let earlier = match (before, after) {
            (Some(a), Some(b)) => length(a) >= length(b),
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => {
                out.push(piece);
                continue;
            }
        };
        if earlier {
            if let Some(last) = out.last_mut() {
                last.to = piece.to;
            }
        } else if let Some(mut next) = rest.next() {
            next.from = piece.from;
            out.push(next);
        }
    }
    same_merged(out)
}

/// A wait that may take in the next one.
struct Joining {
    /// Where it is in the lane.
    index: usize,
    count: u32,
    waited: Duration,
    /// What it has taken in that was no wait.
    added: Duration,
}

/// Waits with something else between them are one where `may` says so of the joined one and of
/// what lies between. A failure is never taken in, nor a time that was not recorded.
fn waits_joined(pieces: Vec<Piece>, may: impl Fn(&Joining, Duration) -> bool) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    // The last wait, while what follows it has no break.
    let mut wait: Option<Joining> = None;
    for piece in pieces {
        let broken = out.last().is_some_and(|last| last.to != piece.from);
        if broken || piece.kind == PieceKind::Failed {
            wait = None;
        }
        if piece.kind != PieceKind::Waited {
            out.push(piece);
            continue;
        }
        let length = piece.to - piece.from;
        if let Some(one) = wait.as_mut() {
            let between = piece.from - out[one.index].to;
            let all = Joining {
                index: one.index,
                // The same one goes on where only the step of the plan changed.
                count: one.count
                    + u32::from(
                        between > Duration::zero() || out[one.index].reason != piece.reason,
                    ),
                waited: one.waited + length,
                added: one.added + between,
            };
            if may(&all, between) {
                out.truncate(one.index + 1);
                let first = &mut out[one.index];
                if length > first.to - first.from {
                    first.reason = piece.reason;
                }
                first.to = piece.to;
                first.step = None;
                if all.count > 1 {
                    first.waits = Some(all.count);
                    first.waited_seconds = Some(all.waited.num_seconds() as u64);
                }
                *one = all;
                continue;
            }
        }
        wait = Some(Joining {
            index: out.len(),
            count: 1,
            waited: length,
            added: Duration::zero(),
        });
        out.push(piece);
    }
    out
}

fn rank(kind: LaneMarkKind) -> u8 {
    match kind {
        LaneMarkKind::ChecksFailed => 0,
        LaneMarkKind::Question => 1,
        LaneMarkKind::Merged => 2,
        LaneMarkKind::Tag => 3,
        _ => 4,
    }
}

/// The marks that begin within one `resolution` are one, which says the most important of them.
/// `marks` are in the order of their time.
fn clustered(marks: &[LaneMark], resolution: Duration) -> Vec<LaneMark> {
    let mut out = Vec::new();
    let mut rest = marks;
    while let Some(first) = rest.first() {
        let many = rest
            .partition_point(|m| m.at - first.at < resolution)
            .max(1);
        let (cluster, after) = rest.split_at(many);
        rest = after;
        let Some(main) = cluster.iter().min_by_key(|m| rank(m.kind)) else {
            continue;
        };
        let alike = cluster.iter().filter(|m| m.kind == main.kind);
        let ends: Option<Vec<_>> = alike.map(|m| m.end).collect();
        out.push(LaneMark {
            at: first.at,
            end: ends.and_then(|ends| ends.into_iter().max()),
            count: (many > 1).then_some(many as u32),
            ..main.clone()
        });
    }
    out
}

/// What each lane has at the resolution asked for, or coarser where that is too much in all.
fn fitted<T, U>(
    lanes: &[T],
    mut resolution: Duration,
    (each, in_all): (usize, usize),
    span: Duration,
    draw: impl Fn(&T, Duration) -> Vec<U>,
) -> Vec<Vec<U>> {
    loop {
        let drawn: Vec<Vec<U>> = lanes.iter().map(|l| draw(l, resolution)).collect();
        let fits = drawn.iter().all(|d| d.len() <= each)
            && drawn.iter().map(Vec::len).sum::<usize>() <= in_all;
        if fits || resolution > span {
            return drawn;
        }
        resolution = resolution * 2;
    }
}

/// The pieces of one lane at `resolution`. Waits closer than what was asked for, which is one
/// point of the screen, are one. Only a lane that would still pass its limit joins them further.
fn lane_drawn(pieces: Vec<Piece>, asked: Duration, resolution: Duration) -> Vec<Piece> {
    let mut apart = asked;
    loop {
        let drawn = joined(
            &waits_joined(pieces.clone(), |all, _| all.added < apart),
            resolution,
        );
        if drawn.len() <= PIECES || apart > LONGEST_SPAN {
            return drawn;
        }
        apart = apart * 2;
    }
}

/// The pieces of one lane of a fitted answer: only a wait is kept however short it was, several
/// short ones are what most of them was, and a short time that was not recorded is not told.
fn lane_fitted(pieces: Vec<Piece>, pixel: Duration, coarser: Duration) -> Vec<Piece> {
    let narrow = (pixel * PIECE_PIXELS).max(coarser);
    let mut whole: Vec<Piece> = Vec::new();
    for mut piece in pieces {
        if let Some(last) = whole.last_mut().filter(|l| piece.from - l.to < narrow) {
            match (last.kind, piece.kind) {
                (PieceKind::Waited, PieceKind::Waited) => {}
                (PieceKind::Waited, _) => piece.from = last.to,
                _ => last.to = piece.from,
            }
        }
        whole.push(piece);
    }
    let length = |p: &Piece| p.to - p.from;
    let mut out: Vec<Piece> = Vec::new();
    // Of the short ones that follow each other: from, to, and the last of each kind with how long
    // that kind was in all.
    type Run = (DateTime<Utc>, DateTime<Utc>, Vec<(Piece, Duration)>);
    let mut run: Option<Run> = None;
    let end_run = |run: &mut Option<Run>, out: &mut Vec<Piece>| {
        let Some((from, to, kinds)) = run.take() else {
            return;
        };
        let most = kinds
            .into_iter()
            .max_by_key(|(last, all)| (*all, last.from));
        out.extend(most.map(|(mut most, _)| {
            if (most.from, most.to) != (from, to) {
                most.step = None;
            }
            (most.from, most.to) = (from, to);
            most
        }));
    };
    // A joined wait is never more something else than a wait, unless it needs that to be seen.
    let may = |all: &Joining, between: Duration| {
        between < pixel * WAIT_PIXELS
            && (all.added <= all.waited || all.added + all.waited <= pixel * LEAST_WAIT_PIXELS)
    };
    for piece in waits_joined(whole, may) {
        let short = length(&piece) < narrow && piece.kind != PieceKind::Waited;
        if !short || run.as_ref().is_some_and(|r| r.1 != piece.from) {
            end_run(&mut run, &mut out);
        }
        if !short {
            out.push(piece);
            continue;
        }
        let (_, to, kinds) = run.get_or_insert_with(|| (piece.from, piece.to, Vec::new()));
        *to = piece.to;
        match kinds.iter_mut().find(|(last, _)| last.kind == piece.kind) {
            Some((last, all)) => {
                *all += length(&piece);
                *last = piece;
            }
            None => kinds.push((piece.clone(), length(&piece))),
        }
    }
    end_run(&mut run, &mut out);
    // What is still narrow goes into the longer neighbour, and into a wait only if there is no other.
    let mut drawn: Vec<Piece> = Vec::new();
    let mut rest = out.into_iter().peekable();
    while let Some(piece) = rest.next() {
        if length(&piece) >= narrow || piece.kind == PieceKind::Waited {
            drawn.push(piece);
            continue;
        }
        let open = |p: &&Piece| p.kind != PieceKind::Waited;
        let before = drawn.last().filter(|p| p.to == piece.from).filter(open);
        let after = rest.peek().filter(|p| p.from == piece.to).filter(open);
        match (before.map(length), after.map(length)) {
            (Some(a), b) if b.is_none_or(|b| a >= b) => {
                if let Some(last) = drawn.last_mut() {
                    last.to = piece.to;
                }
            }
            (_, Some(_)) => {
                if let Some(next) = rest.peek_mut() {
                    next.from = piece.from;
                }
            }
            _ => drawn.push(piece),
        }
    }
    same_merged(drawn)
}

/// The round local time before `at`: a quarter of an hour, or more on a longer axis.
fn round_before(at: DateTime<Utc>, axis: Duration) -> DateTime<Utc> {
    let step = match axis.num_hours() {
        0 => 5 * 60,
        1..=11 => 15 * 60,
        12..=71 => 60 * 60,
        _ => 6 * 60 * 60,
    };
    let offset =
        i64::from(chrono::Offset::fix(at.with_timezone(&chrono::Local).offset()).local_minus_utc());
    let round = (at.timestamp() + offset).div_euclid(step) * step - offset;
    DateTime::from_timestamp(round, 0).unwrap_or(at)
}

/// Where a fitted answer begins, and the long times in it in which nothing happened.
fn fitted_axis(
    lanes: &[Undrawn],
    (from, to): (DateTime<Utc>, DateTime<Utc>),
) -> (DateTime<Utc>, Vec<TimeSpan>) {
    // The short ones have no bar, unless there are only such.
    let any = lanes.iter().any(|(lane, ..)| !lane.short);
    let mut busy: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
    for (_, _, pieces, marks) in lanes.iter().filter(|(lane, ..)| !any || !lane.short) {
        // An agent may be finished, failed or in review for days: only that it came to be so
        // happened, not that it still was after a time that was not recorded.
        let mut before = None;
        for piece in pieces {
            match piece.kind {
                PieceKind::Worked | PieceKind::Waited | PieceKind::Limit => {
                    busy.push((piece.from, piece.to));
                }
                kind if before != Some(kind) => busy.push((piece.from, piece.from)),
                _ => {}
            }
            before = Some(piece.kind);
        }
        busy.extend(marks.iter().map(|m| (m.at, m.at)));
    }
    // What only goes on from before the span did not happen in it.
    busy.retain(|b| b.1 > from && b.0 < to);
    busy.sort();
    let Some(first) = busy.first() else {
        return (from, Vec::new());
    };
    let begins = round_before(first.0, to - first.0).max(from);
    let axis = to - begins;
    let mut empty = Vec::new();
    let mut end = first.0;
    for (began, ended) in busy.into_iter().chain([(to, to)]) {
        if (began - end) * 100 > axis * FOLDED_PERCENT {
            empty.push((end, began));
        }
        end = end.max(ended);
    }
    let folded = empty
        .iter()
        .fold(Duration::zero(), |sum, e| sum + (e.1 - e.0));
    // Some of it stays on both sides, so that what is there does not touch the break.
    let margin = (axis - folded) / 50;
    let whole = |at: DateTime<Utc>| at.duration_trunc(Duration::seconds(1)).unwrap_or(at);
    let breaks = empty.into_iter().map(|(a, b)| TimeSpan {
        from: whole(a + margin),
        to: whole(b - margin),
    });
    (begins, breaks.collect())
}

/// How many worked and waited at each change; the most of each slice when there are too many.
fn at_once(pieces: &[Vec<Piece>], resolution: Duration) -> Vec<AtOnce> {
    let mut steps: BTreeMap<DateTime<Utc>, (i64, i64)> = BTreeMap::new();
    for piece in pieces.iter().flatten() {
        let (working, waiting) = match piece.kind {
            PieceKind::Worked => (1, 0),
            PieceKind::Waited => (0, 1),
            _ => continue,
        };
        for (at, sign) in [(piece.from, 1), (piece.to, -1)] {
            let step = steps.entry(at).or_default();
            step.0 += sign * working;
            step.1 += sign * waiting;
        }
    }
    let (mut working, mut waiting) = (0, 0);
    let mut all: Vec<AtOnce> = steps
        .into_iter()
        .map(|(at, step)| {
            working += step.0;
            waiting += step.1;
            AtOnce {
                at,
                working: working as u32,
                waiting: waiting as u32,
            }
        })
        .collect();
    let same = |a: &mut AtOnce, b: &mut AtOnce| (a.working, a.waiting) == (b.working, b.waiting);
    all.dedup_by(|a, b| same(a, b));
    if all.len() <= AT_ONCE {
        return all;
    }
    let slice = resolution.num_seconds().max(1);
    let mut sliced: Vec<AtOnce> = Vec::new();
    for entry in all {
        match sliced.last_mut() {
            Some(last) if (entry.at - last.at).num_seconds() < slice => {
                last.working = last.working.max(entry.working);
                last.waiting = last.waiting.max(entry.waiting);
            }
            _ => sliced.push(entry),
        }
    }
    sliced.dedup_by(|a, b| same(a, b));
    sliced
}

/// The length of the pieces of one kind.
fn seconds(pieces: &[Piece], kind: PieceKind) -> u64 {
    let of = pieces.iter().filter(|p| p.kind == kind);
    let ms: i64 = of.map(|p| (p.to - p.from).num_milliseconds()).sum();
    (ms / 1000).max(0) as u64
}

/// The time asked of the owner, from the pieces of all agents, each with its id.
fn waited(ids: &[&str], pieces: &[Vec<Piece>]) -> Waited {
    let mut all: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
    let mut longest: Option<(Duration, &str, DateTime<Utc>, WaitingReason)> = None;
    let mut added = 0;
    for (id, pieces) in ids.iter().zip(pieces) {
        added += seconds(pieces, PieceKind::Waited);
        // One wait, also where the step of the plan changed in it.
        let mut run: Option<(DateTime<Utc>, DateTime<Utc>, WaitingReason)> = None;
        for piece in pieces {
            let Some(reason) = piece.reason else { continue };
            all.push((piece.from, piece.to));
            let from = match run {
                Some((from, to, same)) if to == piece.from && same == reason => from,
                _ => piece.from,
            };
            run = Some((from, piece.to, reason));
            let length = piece.to - from;
            if longest.is_none_or(|l| length > l.0) {
                longest = Some((length, id, from, reason));
            }
        }
    }
    Waited {
        seconds: covered(all).num_seconds() as u64,
        added_seconds: added,
        longest: longest.map(|(length, session, from, reason)| LongestWait {
            session_id: session.to_string(),
            from,
            seconds: length.num_seconds() as u64,
            reason,
        }),
    }
}

/// A lane with what is still to be drawn into it, and when it began.
type Undrawn = (Lane, DateTime<Utc>, Vec<Piece>, Vec<LaneMark>);

/// Everything that the answer is made of.
struct Input {
    get: TimelineGet,
    now: DateTime<Utc>,
    recorded: Recorded,
    sessions: HashMap<String, Session>,
    lines: String,
    log: Vec<PlanChange>,
    running: HashSet<(String, String)>,
}

fn build(input: Input) -> Timeline {
    let Input {
        get,
        now,
        recorded,
        sessions,
        lines,
        log,
        running,
    } = input;
    let until = get.to.min(now);
    let span = (get.to - get.from).max(Duration::seconds(1));
    let resolution = match get.resolution_seconds {
        Some(seconds) => Duration::seconds(seconds.min(span.num_seconds() as u64) as i64),
        None => span / PIECES as i32,
    }
    .max(Duration::seconds(1));
    let mut details = HashMap::new();
    let first_line = read_lines(&lines, &recorded.gaps, &mut details);
    let first_change = log.first().map(|c| c.at);
    read_plan(&log, &running, now, &mut details);

    let mut lanes: Vec<Undrawn> = Vec::new();
    let mut all_pieces = Vec::new();
    let mut ids = Vec::new();
    for recorded in &recorded.lanes {
        let session = sessions.get(&recorded.id);
        let mut of = details.remove(&recorded.id).unwrap_or_default();
        if let Some(session) = session {
            close(&mut of, session, now);
        }
        let pieces = pieces(recorded, &mut of, until);
        for (kind, spans) in [
            (LaneMarkKind::Subagent, &of.subagents),
            (LaneMarkKind::Question, &of.questions),
            (LaneMarkKind::Circles, &of.circles),
        ] {
            let new = spans
                .iter()
                .map(|s| mark(kind, s.from, s.to, s.text.as_deref()));
            of.marks.extend(new);
        }
        let mut marks = of.marks;
        tags(&mut marks, &of.seen);
        marks.retain(|m| m.at < until && m.end.unwrap_or(m.at) >= get.from);
        // Told beside a piece, not drawn: what the agent itself did, not its many helpers.
        marks.retain(|m| !get.fit || m.kind != LaneMarkKind::Subagent);
        marks.sort_by_key(|m| m.at);
        ids.push(recorded.id.as_str());
        all_pieces.push(pieces.clone());
        // One that only stayed ended all the time has nothing to show.
        let idle = pieces
            .iter()
            .all(|p| matches!(p.kind, PieceKind::Ended | PieceKind::Failed));
        if idle && marks.is_empty() && !recorded.changed {
            continue;
        }
        let began = pieces.first().map(|p| p.from);
        let began = began
            .into_iter()
            .chain(marks.first().map(|m| m.at))
            .min()
            .unwrap_or(until);
        let present = pieces.iter().filter(|p| p.kind != PieceKind::Ended);
        let present = present.fold(Duration::zero(), |sum, p| sum + (p.to - p.from));
        // Of one that was there when the span began only the rest is known here.
        let cut = pieces.first().is_some_and(|p| p.from <= get.from);
        let lane = Lane {
            session_id: recorded.id.clone(),
            name: session
                .map(|s| s.name.clone())
                .or_else(|| recorded.name.clone())
                .map(|n| plain(&n)),
            agent: recorded.agent,
            // The name of the repository: all that is kept of a removed agent.
            project: recorded.repo.clone(),
            host: session
                .map(|s| s.host.clone())
                .filter(|host| host != LOCAL_HOST),
            removed: !recorded.live,
            short: !recorded.live && !cut && present < Duration::seconds(SHORT_SECONDS),
            pieces: Vec::new(),
            marks: Vec::new(),
            worked_seconds: seconds(&pieces, PieceKind::Worked),
            waited_seconds: seconds(&pieces, PieceKind::Waited),
            your_turn_seconds: seconds(&pieces, PieceKind::YourTurn),
        };
        lanes.push((lane, began, pieces, marks));
    }
    // Of all agents, also of those left out below: a break says that nothing happened.
    let (begins, breaks) = match get.fit {
        true => fitted_axis(&lanes, (get.from, until)),
        false => (get.from, Vec::new()),
    };
    let more = lanes.len().saturating_sub(LANES);
    if more > 0 {
        lanes.sort_by(|(a, ..), (b, ..)| {
            let busy = |l: &Lane| l.worked_seconds + l.waited_seconds + l.your_turn_seconds;
            busy(b)
                .cmp(&busy(a))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        lanes.truncate(LANES);
    }
    lanes.sort_by(|(a, began, ..), (b, other, ..)| {
        (&a.project, began, &a.session_id).cmp(&(&b.project, other, &b.session_id))
    });
    // Waits and failures are never joined into something else: what they need is allowed for.
    let stay: usize = lanes
        .iter()
        .map(|(_, _, pieces, _)| pieces.iter().filter(|p| stays(p.kind)).count())
        .sum();
    let in_all = PIECES_IN_ALL.max(2 * stay + lanes.len());
    // A pixel stands for less where less is drawn.
    let folded = breaks
        .iter()
        .fold(begins - get.from, |sum, b| sum + (b.to - b.from));
    let part = (span - folded).num_seconds() as f64 / span.num_seconds() as f64;
    let pixel = Duration::milliseconds((resolution.num_milliseconds() as f64 * part) as i64)
        .max(Duration::seconds(1));
    let drawn = fitted(
        &lanes,
        pixel,
        (PIECES, in_all),
        span,
        |(_, _, pieces, _), coarse| match get.fit {
            true => lane_fitted(pieces.clone(), pixel, coarse),
            false => lane_drawn(pieces.clone(), pixel, coarse),
        },
    );
    let marked = fitted(
        &lanes,
        pixel,
        (MARKS, MARKS_IN_ALL),
        span,
        |(.., marks), resolution| clustered(marks, resolution),
    );
    let lanes: Vec<Lane> = lanes
        .into_iter()
        .zip(drawn.into_iter().zip(marked))
        .map(|((mut lane, ..), (pieces, marks))| {
            lane.pieces = pieces;
            lane.marks = marks;
            lane
        })
        .collect();
    let left_out: u32 = recorded.lanes.iter().map(|l| l.left_out).sum();
    let mut notes = Vec::new();
    // Before the lines were written, nothing says whether an agent asked.
    let written = first_line.unwrap_or(now);
    let waiting = recorded.lanes.iter().flat_map(|l| &l.spans);
    if waiting
        .filter(|s| s.state == SessionState::WaitingOnMe)
        .any(|s| written - s.from > MOMENT)
    {
        // The hour says something where the log began inside what was asked for.
        let inside = first_line.is_some_and(|began| began < get.to);
        let format = if inside {
            "%-d %B %Y, %H:%M"
        } else {
            "%-d %B %Y"
        };
        let date = written.with_timezone(&chrono::Local).format(format);
        notes.push(format!(
            "Before {date} Switchyard did not record whether an agent asked or had finished."
        ));
    }
    let clock = match left_out {
        0 => None,
        1 => Some("1 piece was left out: the clock of this computer was set back.".into()),
        n => Some(format!(
            "{n} pieces were left out: the clock of this computer was set back."
        )),
    };
    notes.extend(clock);
    Timeline {
        from: begins,
        to: get.to,
        states_since: recorded.states_since,
        details_since: first_line.into_iter().chain(first_change).min(),
        gaps: recorded
            .gaps
            .iter()
            .map(|&(from, to)| TimeSpan { from, to })
            .collect(),
        fit: get.fit,
        breaks,
        lanes,
        at_once: at_once(&all_pieces, pixel),
        waited: waited(&ids, &all_pieces),
        more_lanes: (more > 0).then_some(more as u32),
        notes,
    }
}

impl Engine {
    /// Reads and adds up off the async threads: a month of many agents takes a moment.
    pub(super) async fn timeline_get(&self, get: TimelineGet) -> ApiResult {
        if get.from > get.to || get.to - get.from > LONGEST_SPAN {
            return Err(invalid(
                "the span is at most 31 days, and `from` is not after `to`",
            ));
        }
        let engine = self.arc();
        let timeline = tokio::task::spawn_blocking(move || {
            let now = engine.now();
            let recorded = engine
                .store
                .timeline(get.from, get.to, now)
                .map_err(store_err)?;
            let sessions = engine.store.list_sessions().map_err(store_err)?;
            let sessions = sessions
                .into_iter()
                .map(|s| (s.id.clone(), engine.shown(s)))
                .collect();
            let lines = std::fs::read(engine.cfg.data_dir.join("timeline.jsonl"));
            let lines = String::from_utf8_lossy(&lines.unwrap_or_default()).into_owned();
            let (log, running) = engine.plan_history();
            Ok::<_, RpcError>(build(Input {
                get,
                now,
                recorded,
                sessions,
                lines,
                log,
                running,
            }))
        })
        .await
        .map_err(internal)??;
        to_value(&timeline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pieces of any kind and length, one after the other, now and then with a break.
    fn lane(seed: &mut u64) -> Vec<Piece> {
        let mut next = |below: u64| {
            *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (*seed >> 33) % below
        };
        let mut at = DateTime::<Utc>::from_timestamp(0, 0).unwrap();
        let kinds = [
            PieceKind::Worked,
            PieceKind::Waited,
            PieceKind::Failed,
            PieceKind::YourTurn,
            PieceKind::Ended,
        ];
        (0..next(40))
            .map(|_| {
                if next(8) == 0 {
                    at += Duration::seconds(1 + next(500) as i64);
                }
                let from = at;
                let longest = [20, 2000][next(2) as usize];
                at += Duration::seconds(1 + next(longest) as i64);
                let kind = kinds[next(5) as usize];
                Piece {
                    from,
                    to: at,
                    kind,
                    reason: (kind == PieceKind::Waited).then_some(WaitingReason::Question),
                    step: None,
                    waits: None,
                    waited_seconds: None,
                }
            })
            .collect()
    }

    fn time(pieces: &[Piece], kind: PieceKind) -> Duration {
        let of = pieces.iter().filter(|p| p.kind == kind);
        of.fold(Duration::zero(), |sum, p| sum + (p.to - p.from))
    }

    #[test]
    fn drawing_adds_next_to_nothing_to_the_waits_and_hides_no_failure() {
        let mut seed = 7;
        for round in 0..5000 {
            let pieces = lane(&mut seed);
            let resolution = Duration::seconds([1, 30, 600, 4000][round % 4]);
            let drawn = lane_drawn(pieces.clone(), resolution, resolution);
            let waits = drawn.iter().filter(|p| p.kind == PieceKind::Waited);
            let allowed = time(&pieces, PieceKind::Waited) + resolution * waits.count() as i32;
            assert!(
                time(&drawn, PieceKind::Waited) <= allowed,
                "{pieces:?} {drawn:?}"
            );
            assert!(
                time(&drawn, PieceKind::Failed) == time(&pieces, PieceKind::Failed),
                "{pieces:?} {drawn:?}"
            );
            assert!(drawn.windows(2).all(|w| w[0].to <= w[1].from), "{drawn:?}");
        }
    }

    #[test]
    fn a_fitted_lane_keeps_every_wait_and_has_no_narrow_piece_beside_another() {
        let mut seed = 11;
        for round in 0..5000 {
            let pieces = lane(&mut seed);
            let pixel = Duration::seconds([1, 30, 600][round % 3]);
            let drawn = lane_fitted(pieces.clone(), pixel, pixel);
            assert!(drawn.windows(2).all(|w| w[0].to <= w[1].from), "{drawn:?}");
            for wait in pieces.iter().filter(|p| p.kind == PieceKind::Waited) {
                let kept = |d: &Piece| {
                    d.kind == PieceKind::Waited && d.from <= wait.from && wait.to <= d.to
                };
                assert!(drawn.iter().any(kept), "{wait:?} {drawn:?}");
            }
            for wait in drawn.iter().filter(|p| p.kind == PieceKind::Waited) {
                let inside = pieces
                    .iter()
                    .filter(|p| wait.from <= p.from && p.to <= wait.to);
                let inside: Vec<Piece> = inside.cloned().collect();
                let waited = time(&inside, PieceKind::Waited);
                let all = wait.to - wait.from;
                assert!(
                    all - waited <= waited || all <= pixel * LEAST_WAIT_PIXELS,
                    "{wait:?} {pieces:?}"
                );
                assert!(
                    wait.waited_seconds
                        .is_none_or(|s| s as i64 == waited.num_seconds()),
                    "{wait:?} {pieces:?}"
                );
            }
            for pair in drawn.windows(2).filter(|w| w[0].to == w[1].from) {
                let narrow =
                    |p: &Piece| p.kind != PieceKind::Waited && p.to - p.from < pixel * PIECE_PIXELS;
                let waits = pair.iter().any(|p| p.kind == PieceKind::Waited);
                assert!(waits || !pair.iter().any(narrow), "{pieces:?} {drawn:?}");
            }
        }
    }
}
