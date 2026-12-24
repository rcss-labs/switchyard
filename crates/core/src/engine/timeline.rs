//! The timeline of all agents (`timeline.get`): the pieces and sums of the recorded states, with
//! what `timeline.jsonl`, the plan log and the pull requests tell beside them. Nothing is guessed:
//! what has no recorded end gets none.

use super::*;
use chrono::{DateTime, Duration, Utc};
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
const AT_ONCE: usize = 2000;
const TEXT: usize = 120;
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
}

/// What began, and ended if that was recorded.
struct Span {
    from: DateTime<Utc>,
    to: Option<DateTime<Utc>>,
    text: Option<String>,
}

/// The details of one agent.
#[derive(Default)]
struct Details {
    subagents: Vec<Span>,
    questions: Vec<Span>,
    circles: Vec<Span>,
    limits: Vec<Span>,
    /// The states of its pull request, as they came.
    pull: Vec<(DateTime<Utc>, String)>,
    /// The steps of its plan that were in progress.
    steps: Vec<(Interval, String)>,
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
        if line.kind == "pull_request" {
            of.pull.push((line.at, line.text.unwrap_or_default()));
            continue;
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
        let waiting = open.entry((line.session_id, line.kind, name)).or_default();
        if !line.end {
            waiting.push_back(spans.len());
            spans.push(Span {
                from: line.at,
                to: None,
                text: line.text,
            });
        } else if let Some(began) = waiting.pop_front() {
            let span = &mut spans[began];
            let unseen = gaps.iter().any(|g| g.0 < line.at && g.1 > span.from);
            span.to = (!unseen).then_some(line.at);
        }
    }
    first
}

/// The steps of the plan log: those that finished are marks, and those that ran are intervals.
fn read_plan(
    log: &[PlanChange],
    running: &HashSet<(String, String)>,
    now: DateTime<Utc>,
    details: &mut HashMap<String, Details>,
) {
    let mut began: BTreeMap<(&str, &str), (DateTime<Utc>, &PlanChange)> = BTreeMap::new();
    for change in log {
        let Some(session) = session_of(change) else {
            continue;
        };
        let of = details.entry(session.to_string()).or_default();
        let key = (session, change.step.as_str());
        if let Some((from, running)) = began.remove(&key) {
            let title = plain(&running.title);
            of.steps.push(((from, Some(change.at)), title));
        }
        if change.to == PlanState::Running {
            began.insert(key, (change.at, change));
        }
        if change.to == PlanState::Done {
            let step = change.step.as_str();
            // What Core sees by itself is marked from the timeline file.
            let seen = ["pull:", "checks:", "merge:", "release:", "w:"]
                .iter()
                .any(|p| step.starts_with(p))
                || ["pull", "checks", "merge", "release", "work"].contains(&step);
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
        if running.contains(&(session.to_string(), step.to_string())) {
            let of = details.entry(session.to_string()).or_default();
            of.steps.push(((from, Some(now)), plain(&change.title)));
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
            && session.waiting_reason == Some(WaitingReason::Terminal));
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

/// When a pull request was open, and the marks of what became of it.
fn pull_requests(details: &mut Details, until: DateTime<Utc>) -> Vec<Interval> {
    let mut open: Option<DateTime<Utc>> = None;
    let mut intervals = Vec::new();
    for (at, state) in &details.pull {
        match state.as_str() {
            "merged" | "closed" => {
                if let Some(from) = open.take() {
                    intervals.push((from, Some(*at)));
                }
                if state == "merged" {
                    details
                        .marks
                        .push(mark(LaneMarkKind::Merged, *at, None, None));
                }
            }
            _ => {
                if open.is_none() {
                    open = Some(*at);
                    details
                        .marks
                        .push(mark(LaneMarkKind::PullOpened, *at, None, None));
                }
                if state == "checks failed" {
                    details
                        .marks
                        .push(mark(LaneMarkKind::ChecksFailed, *at, None, None));
                }
            }
        }
    }
    intervals.extend(open.map(|from| (from, Some(until))));
    intervals
}

fn covers(intervals: &[Interval], at: DateTime<Utc>) -> bool {
    intervals
        .iter()
        .any(|(from, to)| *from <= at && to.is_none_or(|to| at < to))
}

/// The recorded spans cut and coloured.
fn pieces(recorded: &RecordedLane, details: &mut Details, until: DateTime<Utc>) -> Vec<Piece> {
    let open = pull_requests(details, until);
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
        .collect();
    cuts.sort();
    cuts.dedup();

    let mut pieces: Vec<Piece> = Vec::new();
    for &StateSpan { from, to, state } in &recorded.spans {
        let first = cuts.partition_point(|c| *c <= from);
        let mut from = from;
        let inside = cuts[first..].iter().copied().take_while(|c| *c < to);
        for end in inside.chain([to]) {
            let mut kind = match state {
                SessionState::Preparing | SessionState::Running => PieceKind::Worked,
                SessionState::Failed => PieceKind::Failed,
                _ if covers(&open, from) => PieceKind::Review,
                SessionState::WaitingOnMe => PieceKind::Waited,
                SessionState::Review | SessionState::Done => PieceKind::Ended,
            };
            if matches!(kind, PieceKind::Worked | PieceKind::Waited) && covers(&limits, from) {
                kind = PieceKind::Limit;
            }
            pieces.push(Piece {
                from,
                to: end,
                kind,
                reason: (kind == PieceKind::Waited)
                    .then(|| reason(&details.questions, from, end))
                    .flatten(),
                step: matches!(kind, PieceKind::Worked | PieceKind::Waited)
                    .then(|| step(&details.steps, from, end))
                    .flatten(),
            });
            from = end;
        }
    }
    let mut merged: Vec<Piece> = Vec::new();
    for piece in pieces {
        match merged.last_mut() {
            Some(last)
                if last.to == piece.from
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

/// Why it waited, when a question of that time was recorded.
fn reason(questions: &[Span], from: DateTime<Utc>, to: DateTime<Utc>) -> Option<WaitingReason> {
    let asked = questions
        .iter()
        .find(|q| q.from < to && q.to.map_or(q.from >= from - MOMENT, |end| end > from))?;
    Some(match asked.text {
        Some(_) => WaitingReason::Question,
        None => WaitingReason::Terminal,
    })
}

/// The step that was in progress for the longest part of the piece.
fn step(steps: &[(Interval, String)], from: DateTime<Utc>, to: DateTime<Utc>) -> Option<String> {
    steps
        .iter()
        .map(|((a, b), title)| (b.unwrap_or(to).min(to) - (*a).max(from), title))
        .filter(|(shared, _)| *shared > Duration::zero())
        .max_by_key(|(shared, _)| *shared)
        .map(|(_, title)| title.clone())
}

/// Joins runs of pieces shorter than `resolution` into `mixed`.
fn joined(pieces: &[Piece], resolution: Duration) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut run: Option<(Piece, bool)> = None;
    for piece in pieces {
        let short = piece.to - piece.from < resolution;
        match &mut run {
            Some((first, many)) if short && first.to == piece.from => {
                first.to = piece.to;
                *many = true;
                continue;
            }
            _ => {}
        }
        out.extend(run.take().map(finished));
        match short {
            true => run = Some((piece.clone(), false)),
            false => out.push(piece.clone()),
        }
    }
    out.extend(run.map(finished));
    out
}

fn finished((mut piece, many): (Piece, bool)) -> Piece {
    if many {
        piece.kind = PieceKind::Mixed;
        piece.reason = None;
        piece.step = None;
    }
    piece
}

fn at_most(pieces: Vec<Piece>, mut resolution: Duration) -> Vec<Piece> {
    let mut out = joined(&pieces, resolution);
    // Ten doublings are past any span; what is then too many are gaps.
    for _ in 0..10 {
        if out.len() <= PIECES {
            break;
        }
        resolution = resolution * 2;
        out = joined(&pieces, resolution);
    }
    out.drain(..out.len().saturating_sub(PIECES));
    out
}

/// How many worked and waited at each change; the most of each slice when there are too many.
fn at_once(lanes: &[RecordedLane], resolution: Duration) -> Vec<AtOnce> {
    let mut steps: BTreeMap<DateTime<Utc>, (i64, i64)> = BTreeMap::new();
    for span in lanes.iter().flat_map(|l| &l.spans) {
        let (working, waiting) = match span.state {
            SessionState::Preparing | SessionState::Running => (1, 0),
            SessionState::WaitingOnMe => (0, 1),
            _ => continue,
        };
        for (at, sign) in [(span.from, 1), (span.to, -1)] {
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

/// All waited time, and the longest wait that was not broken off.
fn waited(lanes: &[RecordedLane]) -> Waited {
    let mut longest: Option<(Duration, &str, DateTime<Utc>)> = None;
    for lane in lanes {
        let mut run: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
        for span in lane
            .spans
            .iter()
            .filter(|s| s.state == SessionState::WaitingOnMe)
        {
            let from = match run {
                Some((from, to)) if to == span.from => from,
                _ => span.from,
            };
            run = Some((from, span.to));
            let length = span.to - from;
            if longest.is_none_or(|l| length > l.0) {
                longest = Some((length, &lane.id, from));
            }
        }
    }
    Waited {
        seconds: lanes.iter().map(|l| l.waited_seconds).sum(),
        added_seconds: lanes.iter().map(|l| l.waited_seconds).sum(),
        longest: longest.map(|(length, session, from)| LongestWait {
            session_id: session.to_string(),
            from,
            seconds: length.num_seconds() as u64,
            reason: WaitingReason::Question,
        }),
    }
}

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
    };
    let mut details = HashMap::new();
    let first_line = read_lines(&lines, &recorded.gaps, &mut details);
    let first_change = log.first().map(|c| c.at);
    read_plan(&log, &running, now, &mut details);

    let mut lanes: Vec<(Lane, DateTime<Utc>)> = Vec::new();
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
        marks.retain(|m| m.at < until && m.end.unwrap_or(m.at) >= get.from);
        marks.sort_by_key(|m| m.at);
        marks.drain(..marks.len().saturating_sub(MARKS));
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
        let project = match session {
            Some(s) => s.repo_path.clone(),
            None => recorded.repo.clone(),
        };
        let lane = Lane {
            session_id: recorded.id.clone(),
            name: session
                .map(|s| s.name.clone())
                .or_else(|| recorded.name.clone())
                .map(|n| plain(&n)),
            agent: recorded.agent,
            project,
            host: session
                .map(|s| s.host.clone())
                .filter(|host| host != LOCAL_HOST),
            removed: !recorded.live,
            pieces: at_most(pieces, resolution),
            marks,
            worked_seconds: recorded.worked_seconds,
            waited_seconds: recorded.waited_seconds,
            your_turn_seconds: 0,
        };
        lanes.push((lane, began));
    }
    let more = lanes.len().saturating_sub(LANES);
    if more > 0 {
        lanes.sort_by(|(a, _), (b, _)| {
            let busy = |l: &Lane| l.worked_seconds + l.waited_seconds;
            busy(b)
                .cmp(&busy(a))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        lanes.truncate(LANES);
    }
    lanes.sort_by(|(a, began), (b, other)| {
        (&a.project, began, &a.session_id).cmp(&(&b.project, other, &b.session_id))
    });
    let left_out: u32 = recorded.lanes.iter().map(|l| l.left_out).sum();
    let note = match left_out {
        0 => None,
        1 => Some("1 piece was left out: the clock of this computer was set back.".into()),
        n => Some(format!(
            "{n} pieces were left out: the clock of this computer was set back."
        )),
    };
    Timeline {
        from: get.from,
        to: get.to,
        states_since: recorded.states_since,
        details_since: first_line.into_iter().chain(first_change).min(),
        gaps: recorded
            .gaps
            .iter()
            .map(|&(from, to)| TimeSpan { from, to })
            .collect(),
        lanes: lanes.into_iter().map(|(lane, _)| lane).collect(),
        at_once: at_once(&recorded.lanes, resolution),
        waited: waited(&recorded.lanes),
        more_lanes: (more > 0).then_some(more as u32),
        notes: note.into_iter().collect(),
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
